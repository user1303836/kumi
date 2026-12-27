"""Run the plugin's unittest modules in separate processes. Each module keeps its fixtures together."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import os
import subprocess
import sys
import tempfile

TESTS = Path("hermes-plugin/tests")


def run(module: Path) -> int:
    with tempfile.TemporaryDirectory() as folder:
        result = subprocess.run(
            [sys.executable, "-m", "unittest", "discover", "-s", str(TESTS), "-p", module.name],
            env={**os.environ, "TMPDIR": folder, "TMP": folder, "TEMP": folder},
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    print(f"--- {module.name} ---\n{result.stdout.decode('utf-8', 'replace')}", flush=True)
    return result.returncode


if __name__ == "__main__":
    # Keep discovery's package semantics if the flat suite ever adds a subpackage.
    if any(TESTS.glob("*/__init__.py")):
        sys.exit(subprocess.call([sys.executable, "-m", "unittest", "discover", "-s", str(TESTS), "-p", "test_*.py"]))
    # Start the larger suites first so the last worker has little left when the others finish.
    modules = sorted(TESTS.glob("test_*.py"), key=lambda file: file.stat().st_size, reverse=True)
    if not modules:
        sys.exit("No Hermes tests found")
    with ThreadPoolExecutor(max_workers=4) as workers:
        results = list(workers.map(run, modules))
    sys.exit(int(any(results)))
