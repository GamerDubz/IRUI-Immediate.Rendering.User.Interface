"""Build once per feature profile, rotate benchmark processes, and record raw samples."""

import argparse
import csv
import json
import math
import os
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from datetime import datetime
from pathlib import Path

from check import ROOT, TOOLCHAIN

EXAMPLES = ("bench", "bench_large", "bench_reactive", "bench_table", "bench_workloads", "bench_document")
PROFILES = {
    "bitmap": ["--no-default-features"],
    "shaped": ["--no-default-features", "--features", "shaped-text,grapheme,rope"],
    "taffy": ["--no-default-features", "--features", "shaped-text,grapheme,rope,taffy-layout"],
    "default": [],
}
STATS = ("mean_us", "p50_us", "p95_us", "p99_us", "max_us")


def timings(output):
    seen = set()
    for line in output.splitlines():
        if line.startswith("bench\t"):
            _, workload, count, *stats = line.split("\t")
            count, stats = int(count), list(map(float, stats))
            if (workload in seen or count < 1 or len(stats) != len(STATS)
                    or not all(math.isfinite(value) and value >= 0 for value in stats)):
                raise ValueError(f"Invalid benchmark record: {line}")
            seen.add(workload)
            yield {"workload": workload, "samples": count, **dict(zip(STATS, stats))}
    if not seen:
        raise ValueError("Benchmark output contains no timing records")


def build(cargo, profiles, examples, target, directory):
    binaries = {}
    env = {**os.environ, "CARGO_PROFILE_RELEASE_STRIP": "symbols"}
    for profile in profiles:
        cmd = [*cargo, "build", "--locked", "--release", "--message-format=json-render-diagnostics",
               *(["--target", target] if target else []), *PROFILES[profile]]
        for example in examples:
            cmd.extend(("--example", example))
        output = subprocess.check_output(cmd, cwd=ROOT, env=env, text=True)
        for line in output.splitlines():
            message = json.loads(line)
            if message.get("reason") == "compiler-message" and message["message"].get("rendered"):
                print(message["message"]["rendered"], file=sys.stderr, end="")
            if (message.get("reason") != "compiler-artifact" or not message.get("executable")
                    or "example" not in message["target"]["kind"]):
                continue
            example = message["target"]["name"]
            executable = Path(message["executable"])
            binary = directory / f"{profile}-{example}{executable.suffix}"
            shutil.copy2(executable, binary)
            binaries[profile, example] = binary
    if set(binaries) != {(profile, example) for profile in profiles for example in examples}:
        raise RuntimeError("Cargo did not produce all selected benchmark executables")
    return binaries


def peak_windows(process, timeout):
    import ctypes
    from ctypes import wintypes

    class Counters(ctypes.Structure):
        _fields_ = [("size", wintypes.DWORD), ("faults", wintypes.DWORD)] + [
            (name, ctypes.c_size_t) for name in
            ("peak", "working_set", "quota_peak_paged", "quota_paged", "quota_peak_non_paged",
             "quota_non_paged", "pagefile", "peak_pagefile")
        ]

    query = ctypes.WinDLL("psapi", use_last_error=True).GetProcessMemoryInfo
    query.argtypes = [wintypes.HANDLE, ctypes.POINTER(Counters), wintypes.DWORD]
    query.restype = wintypes.BOOL
    counters = Counters()
    counters.size = ctypes.sizeof(counters)
    peak = 0
    deadline = time.monotonic() + timeout
    while True:
        if query(int(process._handle), ctypes.byref(counters), counters.size):
            peak = max(peak, counters.peak)
        try:
            process.wait(timeout=min(0.01, max(0.0, deadline - time.monotonic())))
            return peak or None
        except subprocess.TimeoutExpired:
            if time.monotonic() >= deadline:
                raise


def peak_unix(process, timeout):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        pid, status, usage = os.wait4(process.pid, os.WNOHANG)
        if pid:
            process.returncode = os.waitstatus_to_exitcode(status)
            return usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)
        time.sleep(0.01)
    raise subprocess.TimeoutExpired(process.args, timeout)


def run(binary, log, timeout, long_churn):
    cmd = [binary, *(["--long-churn"] if long_churn else [])]
    with log.open("wb") as stream:
        with subprocess.Popen(cmd, cwd=ROOT, stdout=stream, stderr=subprocess.STDOUT) as process:
            try:
                peak = (peak_windows if os.name == "nt" else peak_unix)(process, timeout)
            except BaseException:
                process.kill()
                process.wait()
                raise
            if process.returncode:
                raise RuntimeError(f"{binary.name} exited with {process.returncode}. See {log}")
    return peak


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runs", nargs="?", default=5, type=int)
    parser.add_argument("example", nargs="?", default="all", choices=(*EXAMPLES, "all"))
    parser.add_argument("--profile", action="append", choices=PROFILES, help="Repeat to compare profiles.")
    parser.add_argument("--toolchain", default=TOOLCHAIN[0].removeprefix("+"))
    parser.add_argument("--target")
    parser.add_argument("--timeout", type=float, default=180, help="Seconds allowed for each process.")
    parser.add_argument("--long-churn", action="store_true", help="Use the 10,000-frame churn case in bench_workloads.")
    args = parser.parse_args()
    if args.runs < 1 or not math.isfinite(args.timeout) or args.timeout <= 0:
        parser.error("runs and timeout must be positive")
    if args.long_churn and args.example not in ("all", "bench_workloads"):
        parser.error("--long-churn requires bench_workloads")

    profiles = tuple(dict.fromkeys(args.profile or ("bitmap", "shaped", "taffy")))
    examples = EXAMPLES if args.example == "all" else (args.example,)
    timestamp = datetime.now().astimezone()
    directory = ROOT / "target" / "perf-runs" / timestamp.strftime("%Y%m%d-%H%M%S-%f")
    directory.mkdir(parents=True)
    print(f"Raw results: {directory}", flush=True)
    toolchain = f"+{args.toolchain}"
    metadata = {"timestamp": timestamp.isoformat(), "os": platform.platform(), "processor": platform.processor(),
                "rustc": subprocess.check_output(["rustc", toolchain, "-Vv"], cwd=ROOT, text=True).strip(),
                "target": args.target, "features": {p: PROFILES[p] for p in profiles},
                "release_strip": "symbols", "runs": args.runs, "long_churn": args.long_churn}
    (directory / "machine.json").write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")
    groups = {}
    with tempfile.TemporaryDirectory(dir=directory) as binaries_dir:
        binaries = build(["cargo", toolchain], profiles, examples, args.target, Path(binaries_dir))
        fixtures = [(profile, example) for profile in profiles for example in examples]
        with (directory / "trials.csv").open("w", newline="", encoding="utf-8") as stream:
            columns = ["trial", "profile", "example", "workload", "samples", *STATS, "peak_rss_bytes", "binary_bytes"]
            writer = csv.DictWriter(stream, columns)
            writer.writeheader()
            for trial in range(args.runs):
                shift = trial % len(fixtures)
                for profile, example in fixtures[shift:] + fixtures[:shift]:
                    binary = binaries[profile, example]
                    log = directory / f"{trial + 1}-{profile}-{example}.txt"
                    peak = run(binary, log, args.timeout, args.long_churn and example == "bench_workloads")
                    for result in timings(log.read_text(encoding="utf-8", errors="replace")):
                        writer.writerow({**result, "trial": trial + 1, "profile": profile, "example": example,
                                         "peak_rss_bytes": peak, "binary_bytes": binary.stat().st_size})
                        groups.setdefault((profile, example, result["workload"], result["samples"]), []).append(result)
                    stream.flush()
                    print(f"{trial + 1}/{args.runs}: {profile} / {example}", flush=True)
    lines = [f"{profile} / {example} / {workload} ({count} samples): "
             + ", ".join(f"{stat} {statistics.median(row[stat] for row in rows):.3f}" for stat in STATS)
             for (profile, example, workload, count), rows in groups.items() if len(rows) == args.runs]
    if len(lines) != len(groups):
        raise RuntimeError("Benchmark workloads or sample counts changed between trials")
    (directory / "summary.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
