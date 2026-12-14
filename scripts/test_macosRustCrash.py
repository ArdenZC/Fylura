import json
from pathlib import Path
import tempfile
import unittest

from macosRustCrash import find_report


class CrashEvidenceTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.deps = self.root / "target/debug/deps"
        binary = "fylura_tauri-0123456789abcdef"
        self.path = self.root / (binary + "-2026.ips")
        self.report = {
            "procPath": str(self.deps / binary),
            "exception": {"signal": "SIGBUS", "codes": "0x2, 0x1234"},
            "faultingThread": 1,
            "threads": [
                {"name": "unrelated"},
                {"id": 42, "name": "worker", "threadState": {"far": {"value": 4660}, "x": "private"},
                 "frames": [{"imageIndex": 0, "imageOffset": 10, "symbol": "sqlite3_step"}]},
            ],
            "usedImages": [{"name": "libsqlite3", "path": "private"}],
        }

    def collect(self):
        self.path.write_text('{"incident_id":"private"}\n' + json.dumps(self.report))
        return find_report([self.root], self.deps, 0)

    def test_faulting_thread_and_modules_without_paths_or_registers(self):
        result = self.collect()
        self.assertEqual(result["exception"]["codes"], "0x2, 0x1234")
        self.assertEqual(result["faultAddress"], 4660)
        self.assertEqual(result["thread"], {"id": 42, "name": "worker"})
        self.assertEqual(result["frames"][0]["symbol"], "sqlite3_step")
        self.assertEqual(result["images"], [{"name": "libsqlite3"}])
        self.assertNotIn("private", json.dumps(result))
        self.assertNotIn(str(self.root), json.dumps(result))

    def test_unrelated_stale_and_incomplete_reports(self):
        self.collect()
        self.assertIsNone(find_report([self.root], self.deps, self.path.stat().st_mtime + 1))
        self.assertIsNone(find_report([self.root], self.root, 0))
        self.report["procPath"] = str(self.deps / "another-app")
        self.assertIsNone(self.collect())
        self.path.write_text('{"partial":')
        self.assertIsNone(find_report([self.root], self.deps, 0))

    def test_redacted_home_still_requires_matching_checkout(self):
        self.report["procPath"] = "/Users/USER/work/target/debug/deps/fylura_tauri-0123456789abcdef"
        self.deps = Path.home() / "work/target/debug/deps"
        self.assertIsNotNone(self.collect())
        self.deps = Path.home() / "other/target/debug/deps"
        self.assertIsNone(self.collect())

    def test_missing_thread_does_not_select_main(self):
        del self.report["faultingThread"]
        self.assertEqual(self.collect()["frames"], [])
        self.report["threads"][1]["triggered"] = True
        self.assertEqual(self.collect()["thread"]["id"], 42)


if __name__ == "__main__":
    unittest.main()
