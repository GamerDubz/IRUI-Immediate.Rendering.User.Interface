"""Tests for the check runner; no Rust toolchain or hardware required."""

import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

import check


class CheckReportTests(unittest.TestCase):
    def invoke(self, argv, runner):
        with patch.object(sys, "argv", ["check.py", *argv]), redirect_stdout(io.StringIO()):
            with patch.object(check.subprocess, "run", side_effect=runner) as run:
                check.main()
                return run.call_args_list

    def test_success_and_default_run_the_same_commands(self):
        def success(argv, **_):
            return subprocess.CompletedProcess(argv, 0)

        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "report.json"
            normal = self.invoke(["--separate-gpu-job"], success)
            with patch.dict(os.environ, {"IRUI_REQUIRE_GPU": ""}):
                reported = self.invoke(["--separate-gpu-job", "--json-report", str(path)], success)
            self.assertEqual(reported, normal)
            report = json.loads(path.read_text(encoding="utf-8"))
            self.assertEqual(report["schema_version"], 1)
            self.assertTrue(report["separate_gpu_job"])
            self.assertTrue(report["gpu_required"])
            self.assertTrue(any("--exclude" in call.args[0] for call in reported))
            self.assertEqual(
                report["checks"],
                [{"argv": list(call.args[0]), "status": "passed", "exit_code": 0}
                 for call in reported],
            )

    def test_failure_reports_remaining_checks_without_running_them(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "fail.json"
            with patch.dict(os.environ, clear=True):
                with self.assertRaises(SystemExit) as failure:
                    self.invoke(["--json-report", str(path)],
                                [subprocess.CompletedProcess([], 0),
                                 subprocess.CompletedProcess([], 42)])
            self.assertEqual(failure.exception.code, 42)
            report = json.loads(path.read_text(encoding="utf-8"))
            self.assertFalse(report["gpu_required"])
            checks = report["checks"]
            self.assertGreater(len(checks), 2)
            self.assertEqual(checks[0]["status"], "passed")
            self.assertEqual(checks[1]["status"], "failed")
            self.assertEqual(checks[1]["exit_code"], 42)
            self.assertTrue(all(c["status"] == "not_run" and c["exit_code"] is None
                                for c in checks[2:]))

    def test_interrupt_writes_report_and_leaves_later_checks_unrun(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "interrupted.json"
            with self.assertRaises(KeyboardInterrupt):
                self.invoke(["--json-report", str(path)],
                            [subprocess.CompletedProcess([], 0), KeyboardInterrupt()])
            checks = json.loads(path.read_text(encoding="utf-8"))["checks"]
            self.assertEqual((checks[0]["status"], checks[0]["exit_code"]), ("passed", 0))
            self.assertEqual((checks[1]["status"], checks[1]["exit_code"]), ("interrupted", None))
            self.assertTrue(all(c["status"] == "not_run" for c in checks[2:]))

    def test_spawn_error_and_existing_file(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "fail.json"
            with self.assertRaises(FileNotFoundError):
                self.invoke(["--json-report", str(path)], FileNotFoundError("missing tool"))
            original = path.read_text(encoding="utf-8")
            checks = json.loads(original)["checks"]
            self.assertEqual((checks[0]["status"], checks[0]["exit_code"]), ("failed", None))
            self.assertEqual(checks[0]["error"], "missing tool")
            with self.assertRaises(FileExistsError):
                self.invoke(["--json-report", str(path)], AssertionError("check ran"))
            self.assertEqual(path.read_text(encoding="utf-8"), original)
