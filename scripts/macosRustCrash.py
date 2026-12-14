"""Collect a bounded projection of Apple's .ips for this checkout's Rust lib tests.

Read only after normal cargo test failure. Do not export raw crash reports,
register dumps, process arguments, environment blocks or mapped file paths.
"""
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import time


def fields(record, names):
    return {key: record[key] for key in names if isinstance(record.get(key), (int, str))}


def project(report, deps):
    executable = Path(report.get("procPath", ""))
    # Apple can replace the home directory with /Users/USER in .ips paths.
    if executable.is_relative_to("/Users/USER"):
        executable = Path.home() / executable.relative_to("/Users/USER")
    if (not re.fullmatch(r"fylura_tauri-[0-9a-f]{16}", executable.name)
            or executable.parent.resolve() != deps.resolve()):
        return None
    exception = report.get("exception", {})
    images = report.get("usedImages", [])
    threads = report.get("threads", [])
    index = report.get("faultingThread")
    if index is None:
        index = next((i for i, thread in enumerate(threads) if thread.get("triggered")), None)
    thread = threads[index] if isinstance(index, int) and 0 <= index < len(threads) else {}
    # Preserve image indexes and offsets for offline symbolication. Missing
    # thread/stack is explicitly incomplete, never inferred from test order.
    frames = thread.get("frames", [])
    return {
        "executable": executable.name,
        **fields(report, ["captureTime", "pid", "cpuType"]),
        "exception": fields(exception, ["type", "signal", "codes", "subtype"]),
        "faultingThread": index,
        "faultAddress": thread.get("threadState", {}).get("far", {}).get("value"),
        "thread": fields(thread, ["id", "name"]),
        "frames": [fields(frame, ["imageIndex", "imageOffset", "symbol", "symbolLocation"])
                   for frame in frames[:256]],
        "frameCount": len(frames),
        "images": [fields(image, ["name", "uuid", "base", "size", "arch"])
                   for image in images[:1024]],
        "imageCount": len(images),
    }


def find_report(roots, deps, started):
    for root in roots:
        for path in root.glob("fylura_tauri-*.ips"):
            try:
                if path.is_symlink() or not path.is_file() or path.stat().st_mtime < started:
                    continue
                with path.open("rb") as stream:
                    raw = stream.read(16 * 1024 * 1024 + 1)
                if len(raw) > 16 * 1024 * 1024:
                    continue
                # Apple's metadata header and payload are separate JSON objects.
                document = raw.decode("utf-8")
                header, end = json.JSONDecoder().raw_decode(document)
                body = document[end:].strip()
                result = project(json.loads(body) if body else header, deps)
                if result:
                    return result
            except (OSError, ValueError, TypeError, AttributeError, RecursionError):
                # ReportCrash may still be writing the document.
                continue
    return None


if __name__ == "__main__":
    started = int(sys.argv[1])
    roots = [home / "Library/Logs/DiagnosticReports" for home in (Path.home(), Path("/"))]
    deps = Path("src-tauri/target/debug/deps")
    # Wait for asynchronous OS reporting only. Never repeat a test.
    for attempt in range(11):
        crash = find_report(roots, deps, started)
        if crash or attempt == 10:
            break
        time.sleep(1)
    json.dump({
        "status": "report-found" if crash else "no-matching-report",
        "checkout": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
        "rust": subprocess.check_output(["rustc", "-vV"], text=True).strip(),
        "macOS": platform.mac_ver()[0],
        "arch": platform.machine(),
        "cpus": os.cpu_count(),
        "testThreads": os.environ.get("RUST_TEST_THREADS", "libtest default"),
        "features": ["desktop-runtime", "native-qa"],
        "stepStartedEpoch": started,
        "crash": crash,
    }, sys.stdout, indent=2)
