"""Record and summarize repeated release benchmarks without editing PERF.md."""

import argparse
import platform
import re
import statistics
import subprocess
from datetime import datetime
from pathlib import Path

from check import ROOT, TOOLCHAIN

TIMING = re.compile(r"^(.+?)\s+(\d+\.\d+) us/frame\s+\((\d+) frames\b", re.MULTILINE)
CACHE = re.compile(r"^(.+? cache):?\s+hits=(\d+) misses=(\d+)", re.MULTILINE)
EXAMPLES = ("bench", "bench_large")


def metrics(output: str) -> dict[str, float]:
    values = {
        f"{name} ({frames} frames, us/frame)": float(elapsed)
        for name, elapsed, frames in TIMING.findall(output)
    }
    if not values:
        raise ValueError("benchmark output contains no timings")
    for name, hits, misses in CACHE.findall(output):
        hit_count, miss_count = int(hits), int(misses)
        values[f"{name} hit rate (%)"] = 100 * hit_count / max(1, hit_count + miss_count)
    return values


def summarize(outputs: list[str]) -> str:
    runs = [metrics(output) for output in outputs]
    if any(run.keys() != runs[0].keys() for run in runs):
        raise ValueError("benchmark runs have different metrics or frame counts")
    report = []
    for name in runs[0]:
        values = [run[name] for run in runs]
        report.append(
            f"{name}: {min(values):.2f}–{max(values):.2f} (median {statistics.median(values):.2f})"
        )
    return "\n".join(report)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runs", nargs="?", default=5, type=int)
    parser.add_argument("example", nargs="?", default="all", choices=(*EXAMPLES, "all"))
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("runs must be positive")

    timestamp = datetime.now().astimezone()
    directory = ROOT / "target" / "perf-runs" / timestamp.strftime("%Y%m%d-%H%M%S-%f")
    directory.mkdir(parents=True)
    print(f"Raw results: {directory}", flush=True)
    rustc = subprocess.check_output(["rustc", *TOOLCHAIN, "--version"], cwd=ROOT, text=True).strip()
    metadata = (
        f"Date: {timestamp.isoformat()}\nToolchain: {rustc}\n"
        f"OS: {platform.platform()}\nCPU: {platform.processor()}\n"
        f"Profile: release\nRuns per example: {args.runs}\n"
    )
    (directory / "machine.txt").write_text(metadata, encoding="utf-8")

    for example in EXAMPLES if args.example == "all" else (args.example,):
        command = ["cargo", *TOOLCHAIN]
        options = ["--locked", "--release", "--example", example]
        subprocess.run([*command, "build", *options], cwd=ROOT, check=True)
        outputs = []
        for run in range(1, args.runs + 1):
            output = subprocess.check_output([*command, "run", "--quiet", *options], cwd=ROOT, text=True)
            (directory / f"{example}-{run}.txt").write_text(output, encoding="utf-8")
            outputs.append(output)
        summary = summarize(outputs)
        print(f"{example} ({args.runs} runs)\n{summary}")
        (directory / f"{example}-summary.txt").write_text(summary + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
