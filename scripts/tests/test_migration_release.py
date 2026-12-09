"""Legacy-updater and built-artifact migration probes in isolated temporary homes."""
import hashlib
import functools
import http.server
import threading
import importlib.util
import json
import os
from contextlib import contextmanager
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tarfile
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location("migration_release", Path(__file__).parents[1] / "build-migration-release.py")
release = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(release)

# Exact installer launchers from the last JavaScript release (08f6807, Kumi 1.7.5).
LEGACY_WINDOWS_LAUNCHER = '''@echo off
rem Kumi's launcher, written by its installer: Kumi runs on its own Node, whatever Node this computer has.
setlocal
for %%I in ("%~dp0..") do set "KUMI_HOME=%%~fI"
set "KUMI_INSTALLED=1"
"%KUMI_HOME%\\node\\node.exe" "%KUMI_HOME%\\app\\apps\\kumi\\bin\\kumi.mjs" %*'''
LEGACY_UNIX_LAUNCHER = '''#!/bin/sh
# Kumi's launcher, written by its installer: Kumi runs on its own Node, whatever Node this computer has.
KUMI_HOME="${KUMI_HOME:-$(cd "$(dirname "$0")/.." && pwd)}"
export KUMI_HOME KUMI_INSTALLED=1
exec "$KUMI_HOME/node/bin/node" "$KUMI_HOME/app/apps/kumi/bin/kumi.mjs" "$@"
'''

class MigrationRelease(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory(prefix="kumi-migration-test-")
        self.root = Path(self.directory.name)
        arch = {"arm64": "aarch64", "aarch64": "aarch64", "AMD64": "x86_64", "x86_64": "x86_64"}[platform.machine()]
        system = {"Darwin": "apple-darwin", "Linux": "unknown-linux-gnu", "Windows": "pc-windows-msvc"}[platform.system()]
        self.target = f"{arch}-{system}"
        self.node = subprocess.check_output(["node", "-p", "process.versions.node"], text=True, encoding="utf-8").strip()
        stage = self.root / "stage"
        stage.mkdir()
        self.binary = "kumi.exe" if os.name == "nt" else "kumi"
        source = self.root / "fixture.rs"
        source.write_text('fn main() { let args: Vec<_> = std::env::args().skip(1).collect(); if args == ["--version"] {println!("Kumi 99.0.0")} else {println!("native fixture: {}{}", args.join("|"), if std::env::var("KUMI_BRIDGE_AFTER").as_deref() == Ok("1") {" (after an update)"} else {""});} }', encoding="utf-8")
        subprocess.run(["rustc", str(source), "-C", "debuginfo=0", "-o", str(stage / self.binary)], check=True)
        (stage / "package.json").write_text(json.dumps({"version":"99.0.0", "bridge":"1.0.73", "runtime":"rust-native"}), encoding="utf-8")
        bundle = f"kumi-{self.target}.tar.gz"
        digest = release.native.archive(stage, self.root / bundle, "", 0)
        self.manifest = self.root / "kumi-release.json"
        self.manifest.write_text(json.dumps({"kumi":"99.0.0", "bridge":"1.0.73", "runtime":"rust-native", "target":self.target, "bundle":bundle, "sha256":digest}), encoding="utf-8")
        self.out = self.root / "release"
        self.index = release.build([self.manifest], self.out, self.node)

    def tearDown(self):
        self.directory.cleanup()

    def unpack(self, folder):
        folder.mkdir(parents=True)
        with tarfile.open(self.out / "kumi.tar.gz") as archive:
            archive.extractall(folder, filter="data")
        return folder / "apps/kumi/bin/kumi.mjs"

    def shim(self, entry, *args, releases, cwd=None, home=None):
        return subprocess.run(["node", str(entry), *args], capture_output=True, text=True, encoding="utf-8", cwd=cwd,
                              env=dict(os.environ, KUMI_RELEASES=releases, **({"KUMI_HOME": str(home)} if home else {})))

    def test_index_and_archive_are_bound_and_old_probe_materializes_native_once(self):
        self.assertEqual(release.native.digest(self.out / "kumi.tar.gz"), self.index["sha256"])
        self.assertEqual(self.index["node"], self.node)
        self.assertEqual(json.loads((self.out / f"kumi-release-{self.target}.json").read_text(encoding="utf-8")), self.index["targets"][self.target])
        app = self.root / "app.new"
        entry = self.unpack(app)
        with self.release_server(self.out) as base:
            first = self.shim(entry, "--version", releases=base)
            self.assertEqual(first.returncode, 0, first.stderr)
            self.assertEqual(first.stdout, "Kumi 99.0.0\n")
            self.assertTrue((app / self.binary).is_file())
            self.assertEqual(sorted(path.name for path in app.iterdir() if path.name.startswith(".native")), [])
            # Materialized once: a second launch neither downloads nor needs the server.
            again = self.shim(entry, "argument with spaces", "--model=example", releases="http://127.0.0.1:9")
        self.assertEqual(again.stdout, "native fixture: argument with spaces|--model=example\n")
        self.assertEqual(again.returncode, 0, again.stderr)

    def test_only_an_old_updaters_own_bridge_step_is_marked_as_an_update(self):
        # Every installed updater from 1.6.1 to 1.7.5 ends with exactly `kumi bridge`, run from Kumi's folder.
        home = self.root / "home"
        entry = self.unpack(home / "app")
        with self.release_server(self.out) as base:
            self.assertEqual(self.shim(entry, "--version", releases=base).returncode, 0)
        offline = "http://127.0.0.1:9"
        # KUMI_HOME spelled unlike the folder's real path, as /var is /private/var on macOS.
        step = self.shim(entry, "bridge", releases=offline, cwd=home, home=home / "app" / "..")
        self.assertEqual(step.stdout, "native fixture: bridge (after an update)\n", step.stderr)
        # A kumi bridge the producer runs through the old launcher, from elsewhere or with more to it, isn't.
        for args, cwd in ((("bridge",), self.root), (("bridge", "--yes"), home)):
            own = self.shim(entry, *args, releases=offline, cwd=cwd, home=home)
            self.assertEqual(own.stdout, f"native fixture: {'|'.join(args)}\n", own.stderr)

    def test_compatibility_bundle_carries_where_targets_are_not_the_targets(self):
        # Old updaters read kumi.tar.gz whole into memory under a fixed timeout: it stays small.
        with tarfile.open(self.out / "kumi.tar.gz") as archive:
            names = archive.getnames()
            targets = json.load(archive.extractfile("native-targets.json"))
        self.assertFalse([name for name in names if name.endswith(".tar.gz") or name.startswith("native/")], names)
        self.assertEqual(targets["releases"], "https://github.com/user1303836/kumi/releases/download/v99.0.0")
        self.assertEqual(targets["targets"], self.index["targets"])
        self.assertLess((self.out / "kumi.tar.gz").stat().st_size, 64 * 1024)
        mirrored = release.build([self.manifest], self.root / "mirror", self.node, release_base="https://mirror.example/kumi/")
        with tarfile.open(self.root / "mirror" / "kumi.tar.gz") as archive:
            self.assertEqual(json.load(archive.extractfile("native-targets.json"))["releases"], "https://mirror.example/kumi")
        self.assertEqual(mirrored["targets"], self.index["targets"])

    def test_checksum_failure_keeps_unstaged_app_and_aggregator_rejects_tampered_input(self):
        app = self.root / "app.new"
        entry = self.unpack(app)
        served = self.root / "served"
        shutil.copytree(self.out, served)
        (served / self.index["targets"][self.target]["bundle"]).write_bytes(b"tampered")
        with self.release_server(served) as base:
            result = self.shim(entry, "--version", releases=base)
        self.assertEqual(result.returncode, 1)
        self.assertIn("checksum", result.stderr)
        self.assertFalse((app / self.binary).exists())
        original = json.loads(self.manifest.read_text(encoding="utf-8"))
        (self.manifest.parent / original["bundle"]).write_bytes(b"tampered")
        with self.assertRaisesRegex(ValueError, "checksum"):
            release.build([self.manifest], self.out, self.node)

    def test_unreachable_archive_keeps_unstaged_app_and_says_so(self):
        app = self.root / "app.new"
        entry = self.unpack(app)
        empty = self.root / "empty"
        empty.mkdir()
        with self.release_server(empty) as base:
            missing = self.shim(entry, "--version", releases=base)
        self.assertEqual(missing.returncode, 1)
        self.assertIn("Could not download the native Kumi (HTTP 404)", missing.stderr)
        offline = self.shim(entry, "--version", releases="http://127.0.0.1:9")
        self.assertEqual(offline.returncode, 1)
        self.assertIn("Could not download the native Kumi", offline.stderr)
        self.assertFalse((app / self.binary).exists())
        self.assertEqual(sorted(path.name for path in app.iterdir() if path.name.startswith(".native")), [])

    @unittest.skipIf(os.name == "nt", "Unix installer; Windows PowerShell runs in the installer workflow")
    def test_fresh_unix_installer_uses_native_target_without_node_and_preserves_repair_rollback(self):
        class Quiet(http.server.SimpleHTTPRequestHandler):
            def log_message(self, *args):
                pass
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=str(self.out)))
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            home = self.root / "fresh home"
            env = dict(os.environ, KUMI_HOME=str(home), KUMI_RELEASES=f"http://127.0.0.1:{server.server_port}",
                       KUMI_NO_MODIFY_PATH="1", PATH="/usr/bin:/bin:/usr/sbin:/sbin")
            for iteration in range(2):
                run = subprocess.run(["sh", str(release.native.ROOT / "install.sh")], env=env, capture_output=True, text=True, encoding="utf-8")
                self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
                self.assertFalse((home / "node").exists())
                result = subprocess.run([str(home / "bin/kumi"), "--version"], env=env, capture_output=True, text=True, encoding="utf-8")
                self.assertEqual(result.stdout, "Kumi 99.0.0\n")
                self.assertEqual(result.returncode, 0, result.stderr)
            self.assertTrue((home / "app.previous" / self.binary).is_file())
        finally:
            server.shutdown()
            server.server_close()
            thread.join()

    @unittest.skipIf(os.name == "nt", "Unix installer; Windows PowerShell runs in the installer workflow")
    def test_an_installer_run_from_a_terminal_starts_kumi_and_leaves_no_download_behind(self):
        import pty
        class Quiet(http.server.SimpleHTTPRequestHandler):
            def log_message(self, *args):
                pass
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=str(self.out)))
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            home = self.root / "terminal home"
            env = {key: value for key, value in os.environ.items() if key not in {"CI", "KUMI_NO_LAUNCH"}}
            env.update(KUMI_HOME=str(home), KUMI_RELEASES=f"http://127.0.0.1:{server.server_port}", KUMI_NO_MODIFY_PATH="1",
                       PATH="/usr/bin:/bin:/usr/sbin:/sbin")
            # A terminal of its own, so the script takes the path that starts Kumi with `exec`, as from a shell.
            # Open the slave inside the new session leader so the kernel makes it /dev/tty without pty.fork().
            master, slave = pty.openpty()
            try:
                tty_name = os.ttyname(slave)
                process = subprocess.Popen(
                    ["/bin/sh", "-c", 'exec <"$1"; exec /bin/sh "$2"', "sh", tty_name, str(release.native.ROOT / "install.sh")],
                    stdin=slave, stdout=slave, stderr=slave, env=env, start_new_session=True,
                )
            except BaseException:
                os.close(master)
                raise
            finally:
                os.close(slave)
            output = b""
            try:
                while True:
                    try:
                        chunk = os.read(master, 4096)
                    except OSError:
                        break
                    if not chunk:
                        break
                    output += chunk
            finally:
                os.close(master)
            returncode = process.wait(timeout=120)
            text = output.decode("utf-8", "replace")
            self.assertEqual(returncode, 0, text)
            self.assertIn("native fixture:", text, "Kumi started from the installer")
            self.assertEqual(sorted(path.name for path in home.iterdir() if path.name.startswith(".install.")), [], text)
        finally:
            server.shutdown()
            server.server_close()
            thread.join()

    def test_npm_command_with_cargo_builds_this_checkout_and_forwards_arguments(self):
        tools = self.root / "tools"
        tools.mkdir()
        fixture = self.root / "cargo.rs"
        fixture.write_text('''use std::{env,fs::OpenOptions,io::Write}; fn main() { let args: Vec<_> = env::args().skip(1).collect(); let mut file = OpenOptions::new().create(true).append(true).open(env::var("KUMI_SHIM_LOG").unwrap()).unwrap(); writeln!(file,"{}",args.join("|" )).unwrap(); if args.first().map(String::as_str)==Some("run") { println!("checkout native fixture"); assert!(env::var("KUMI_INSTALLED").is_err()); } }''', encoding="utf-8")
        cargo = tools / ("cargo.exe" if os.name == "nt" else "cargo")
        subprocess.run(["rustc", str(fixture), "-C", "debuginfo=0", "-o", str(cargo)], check=True)
        log = self.root / "cargo.log"
        env = dict(os.environ, PATH=str(tools) + os.pathsep + os.environ["PATH"], KUMI_SHIM_LOG=str(log), KUMI_INSTALLED="1")
        result = subprocess.run(["node", str(release.native.ROOT / "scripts/native-kumi.mjs"), "--model", "a model with spaces"], env=env, cwd=self.root, capture_output=True, text=True, encoding="utf-8")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("checkout native fixture", result.stdout)
        self.assertEqual(log.read_text(encoding="utf-8").splitlines(), ["--version", "build|--quiet|--release|--locked|--workspace|--bins", "run|--quiet|--release|--locked|-p|kumi|--|--model|a model with spaces"])

    def test_npm_handoff_failure_does_not_log_private_environment_values(self):
        checkout = self.root / "launcher checkout"
        (checkout / "scripts").mkdir(parents=True)
        shutil.copyfile(release.native.ROOT / "scripts/native-kumi.mjs", checkout / "scripts/native-kumi.mjs")
        (checkout / "package.json").write_text('{"version":"99.0.0"}')
        (checkout / "install.sh").write_text("exit 0\n")
        tools = self.root / "launcher tools"
        tools.mkdir()
        system = self.root / "launcher-system-private-marker"
        if os.name == "nt":
            helper = system / "System32/WindowsPowerShell/v1.0/powershell.exe"
            helper.parent.mkdir(parents=True)
            shutil.copyfile(self.root / "stage" / self.binary, helper)
        else:
            helper = tools / "sh"
            helper.symlink_to(shutil.which("sh"))
        env = dict(os.environ, PATH=str(tools), KUMI_TEST_SYSTEM_ROOT=str(system),
                   KUMI_HOME=str(self.root / "launcher-home-private-marker"),
                   KUMI_VERSION="launcher-version-private-marker")
        for missing_helper in (False, True):
            if missing_helper:
                helper.unlink()
            # Let Node initialize with Windows' real SystemRoot before injecting the test helper path.
            wrapper = "import { pathToFileURL } from 'node:url'; process.env.SystemRoot = process.env.KUMI_TEST_SYSTEM_ROOT; await import(pathToFileURL(process.argv[1]).href);"
            result = subprocess.run([shutil.which("node"), "--input-type=module", "-e", wrapper,
                                     str(checkout / "scripts/native-kumi.mjs"), "--setup"],
                                    env=env, capture_output=True, text=True, encoding="utf-8")
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn("Kumi", result.stderr)
            for marker in ("launcher-system-private-marker", "launcher-home-private-marker", "launcher-version-private-marker"):
                self.assertNotIn(marker, result.stdout + result.stderr)

    @unittest.skipIf(os.name == "nt", "PowerShell acquisition is exercised by installer CI")
    def test_npm_only_handoff_installs_native_without_rust_or_moving_credentials(self):
        class Quiet(http.server.SimpleHTTPRequestHandler):
            def log_message(self, *args):
                pass
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=str(self.out)))
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            home = self.root / "npm-only home"
            home.mkdir()
            (home / "auth.json").write_text('{"version":1,"credentials":{"fixture":"unchanged"}}', encoding="utf-8")
            env = dict(os.environ, KUMI_HOME=str(home), KUMI_RELEASES=f"http://127.0.0.1:{server.server_port}",
                       KUMI_NO_MODIFY_PATH="1", PATH="/usr/bin:/bin:/usr/sbin:/sbin")
            result = subprocess.run([shutil.which("node"), str(release.native.ROOT / "scripts/native-kumi.mjs"), "--setup"], env=env, capture_output=True, text=True, encoding="utf-8")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("switching this npm installation to the native release", result.stdout)
            self.assertEqual((home / "auth.json").read_text(encoding="utf-8"), '{"version":1,"credentials":{"fixture":"unchanged"}}')
            result = subprocess.run([shutil.which("node"), str(release.native.ROOT / "scripts/native-kumi.mjs"), "argument with spaces"], env=env, capture_output=True, text=True, encoding="utf-8")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout, "native fixture: argument with spaces\n")
        finally:
            server.shutdown()
            server.server_close()
            thread.join()

    def production_environment(self, home, scripts):
        env = dict(os.environ)
        for key in list(env):
            if key.startswith(("KUMI_", "ABLETON_MCP_")) or key in ("AI_GATEWAY_API_KEY", "OPENAI_API_KEY", "ANTHROPIC_API_KEY", "OPENCODE_API_KEY", "LM_API_TOKEN"):
                env.pop(key)
        env.update(KUMI_HOME=str(home), KUMI_INSTALLED="1", KUMI_NO_UPDATE_CHECK="1", KUMI_UI="plain",
                   KUMI_REMOTE_SCRIPTS_DIR=str(scripts), KUMI_LIVE_EXTENSIONS_DIR=str(home / "Live Extensions"),
                   KUMI_BRIDGE_WAIT_SECONDS="0")
        if platform.system() == "Darwin":
            # The fixture owns isolated ports/assets; do not make local tests depend on the user's Live.
            # Only its process-list observation is injected. The native lifecycle still validates the receipt.
            tools = home / "test-tools"
            tools.mkdir(parents=True, exist_ok=True)
            pgrep = tools / "pgrep"
            pgrep.write_text('#!/bin/sh\n[ "$#" = 2 ] && [ "$1" = -x ] && [ "$2" = Live ] || exit 2\nexit 1\n', encoding="utf-8")
            pgrep.chmod(0o755)
            env["PATH"] = str(tools) + os.pathsep + env["PATH"]
        return env

    def existing_data(self, home):
        project = str(home / "Existing Set.als")
        project_id = hashlib.sha256(project.encode()).hexdigest()[:32]
        markers = {
            "settings.json": json.dumps({"model":"anthropic/claude-sonnet-5-5", "effort":"high", "panelTab":"history",
                                         "libraryFolders":[], "updateCheck":False, "voice":{"language":"ja","send":True}}),
            "auth.json": json.dumps({"version":1,"credentials":{"anthropic":{"type":"api-key","key":"sk-ant-existing-fixture-private-0000"}}}),
            "input-history": '"/status"\n"/quit"\n',
            "memory.json": '{"version":1,"notes":[{"id":"p1","text":"Keep the kick dry","at":1700000000000}]}',
            "library/sounds.jsonl": json.dumps({"kumiLibrary":"sounds","version":1,"generation":"existing","created":1700000000000}) + "\n" + json.dumps({"path":str(home / "Existing Kick.wav"),"size":4096,"mtime":1700000000000,"seconds":0.5,"kind":"one-shot","class":"kick"}) + "\n",
            f"projects/{project_id}/last-seen.json": json.dumps({"version":1,"path":project,"name":"Existing Set","savedAt":1700000000000,"artifactId":"saved-artifact","pages":[{"tempo":120,"tracks":[]}]}),
            f"projects/{project_id}/current": "saved001",
            f"projects/{project_id}/conversations/saved001.json": json.dumps({"savedAt":1700000000000,"first":"Keep the kick dry","turns":1,"checkpoint":{"version":1,"origin":"anthropic/claude-sonnet-5-5","messages":[{"role":"user","content":"Keep the kick dry"},{"role":"assistant","content":"I'll keep it dry."}]}}),
        }
        for name, text in markers.items():
            file = home / name
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(text, encoding="utf-8")
        (home / "auth.json").chmod(0o600)
        return {name:(home / name).read_bytes() for name in markers}

    def check_existing_data(self, home, markers):
        for name, contents in markers.items():
            self.assertEqual((home / name).read_bytes(), contents, name)

    def launch_result(self, command, env, *args, input=None):
        return subprocess.run([str(command), *args], env=env, input=input, capture_output=True, text=True, encoding="utf-8", timeout=90)

    def launched(self, command, env, *args, input=None):
        result = self.launch_result(command, env, *args, input=input)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return result.stdout

    def rollback_to_native(self, command, env, manifest, old):
        """The unchanged old rollback command returns to the retained native generation. A release whose bridge
        is newer than 1.7.5's then asks whether Live is closed before updating it: unanswered here, it says the
        bridge waits for that, leaving it to native startup (as the update does). The rollback succeeded."""
        result = self.launch_result(command, env, "update", "--rollback")
        said = result.stdout + result.stderr
        self.assertEqual(result.returncode, 0, said)
        if manifest["bridge"] != old["packageVersion"]:
            # Nobody to answer the question: it's said all the same, then the one way to connect Live.
            self.assertIn("Is Live closed, with your work saved? (no terminal to answer in)\n", said)
            self.assertIn("The bridge wasn't updated yet. Run ", said)
            self.assertIn("it puts the bridge in Live and can restart Live for you", said)
            self.assertNotIn("Nothing was changed", said)
        self.assertIn(f"Kumi is back to {manifest['kumi']}", said)

    @contextmanager
    def release_server(self, artifacts):
        class Quiet(http.server.SimpleHTTPRequestHandler):
            def log_message(self, *args):
                pass
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=str(artifacts)))
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}"
        finally:
            server.shutdown()
            server.server_close()
            thread.join()

    def check_windows_launcher(self, launcher, expected):
        if os.name == "nt":
            self.assertEqual(launcher.read_bytes(), expected)

    @staticmethod
    def native_windows_launcher():
        # The first native start replaces the legacy .cmd with the installer's template; cmd, still
        # running the old one, resumes in its padding and exits (the launches below check its output).
        script = (release.native.ROOT / "install.ps1").read_text(encoding="utf-8").replace("\r\n", "\n")
        template = script.split("$launcher = @'\n", 1)[1].split("\n'@", 1)[0]
        return (template.replace("\n", "\r\n") + "\r\n").encode("ascii")

    def legacy_app(self):
        if not os.environ.get("KUMI_LEGACY_APP"):
            self.skipTest("set KUMI_LEGACY_APP to an unpacked Kumi 1.7.5 (python3 scripts/fetch-legacy-release.py prints one)")
        return Path(os.environ["KUMI_LEGACY_APP"])

    def legacy_installation(self, home, windows_crlf=False):
        legacy_app = self.legacy_app()
        home.mkdir()
        markers = self.existing_data(home)
        old_entry = home / "app/apps/kumi/bin/kumi.mjs"
        old_entry.parent.mkdir(parents=True)
        # The published 1.7.5 Node entry and CLI execute; a wrapper resolves their dependencies there.
        shutil.copyfile(legacy_app / "apps/kumi/bin/kumi.mjs", old_entry)
        old_cli = home / "app/apps/kumi/dist/src/cli.js"
        old_cli.parent.mkdir(parents=True)
        old_cli.write_text("await import(" + json.dumps((legacy_app / "apps/kumi/dist/src/cli.js").as_uri()) + ");\n", encoding="utf-8")
        (home / "app/package.json").write_text('{"version":"1.7.5","type":"module"}', encoding="utf-8")
        original_entry = old_entry.read_bytes()
        node = home / "node" / ("node.exe" if os.name == "nt" else "bin/node")
        node.parent.mkdir(parents=True)
        source_node = Path(shutil.which("node")).resolve()
        shutil.copy2(source_node, node)
        # Homebrew Node uses a relative libnode; official installer Node is self-contained.
        if platform.system() == "Darwin":
            for library in (source_node.parent.parent / "lib").glob("libnode.*.dylib"):
                target = home / "node/lib" / library.name
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(library, target)
        launcher = home / "bin" / ("kumi.cmd" if os.name == "nt" else "kumi")
        launcher.parent.mkdir()
        if os.name == "nt":
            # Downloaded PowerShell scripts retain LF internally; Set-Content adds a CRLF.
            # The second migration gate also exercises an all-CRLF checkout of the old script.
            contents = LEGACY_WINDOWS_LAUNCHER.replace("\n", "\r\n") if windows_crlf else LEGACY_WINDOWS_LAUNCHER
            launcher.write_bytes((contents + "\r\n").encode("ascii"))
        else:
            launcher.write_text(LEGACY_UNIX_LAUNCHER, encoding="utf-8")
            launcher.chmod(0o755)
        legacy_root = home / "legacy bridge"
        legacy_root.mkdir()
        installed = subprocess.run(["node", str(release.native.ROOT / "daws/ableton/ableton-mcp-server/tests/support/legacy_install.mjs"),
                                    json.dumps({"root":str(legacy_root),"version":"1.0.74","custom":False,"clean":True,"bundle":str(legacy_app)})],
                                   cwd=release.native.ROOT, capture_output=True, text=True, encoding="utf-8", timeout=60)
        self.assertEqual(installed.returncode, 0, installed.stderr)
        old = json.loads(installed.stdout)["receipt"]
        env = self.production_environment(home, Path(old["remoteScriptsDirectory"]))
        self.assertEqual(self.launched(launcher, env, "--version"), "Kumi 1.7.5\n")
        return markers, old, original_entry, env

    @unittest.skipUnless(os.environ.get("KUMI_NATIVE_RELEASES"), "built release interoperability runs in installer CI")
    def test_actual_built_bundle_launches_and_reads_existing_data(self):
        artifacts = Path(os.environ["KUMI_NATIVE_RELEASES"])
        manifest = json.loads((artifacts / "kumi-release.json").read_text(encoding="utf-8"))
        target = manifest["targets"][self.target]
        home = self.root / "native existing data"
        app = home / "app"
        app.mkdir(parents=True)
        archive = artifacts / target["bundle"]
        self.assertEqual(release.native.digest(archive), target["sha256"])
        with tarfile.open(archive) as bundle:
            bundle.extractall(app, filter="data")
        # As the installers and `kumi update` do: Live's bridge package is unpacked from the lifecycle's tarball beside it.
        prepared = json.loads((app / "bridge/prepared.json").read_text(encoding="utf-8"))
        with tarfile.open(app / "bridge" / prepared["artifact"]) as bridge:
            bridge.extractall(app / "bridge", filter="data")
        markers = self.existing_data(home)
        env = self.production_environment(home, home / "Remote Scripts")
        output = self.launched(app / self.binary, env, "--version")
        self.assertIn(manifest["kumi"], output)
        launcher = home / "bin" / ("kumi.cmd" if os.name == "nt" else "kumi")
        self.assertTrue(launcher.exists(), "the active native app repairs the existing installer's launcher")
        self.assertIn("kumi bridge", self.launched(launcher, env, "--help"))
        self.assertIn("anthropic/claude-sonnet-5-5", self.launched(launcher, env, "model"))
        status = self.launched(launcher, env, "auth")
        self.assertIn("anthropic     API key saved in Kumi", status)
        self.assertNotIn("sk-ant-existing", status)
        self.assertFalse((home / "node").exists(), "native commands must work without a bundled Node runtime")
        self.check_existing_data(home, markers)
        if platform.system() == "Darwin":
            source = release.native.ROOT / "daws/ableton/kumi-daw-ableton/src/hands/KumiHands.swift"
            helper = app / "packages/runtime/hands" / ("kumi-hands-" + release.native.digest(source)[:12])
            self.assertTrue(helper.is_file(), "the signed helper retains its legacy installed path")
            subprocess.run(["codesign", "--verify", "--strict", str(helper)], check=True, capture_output=True)
            self.assertEqual(set(subprocess.check_output(["lipo", "-archs", str(helper)], text=True, encoding="utf-8").split()), {"arm64", "x86_64"})
            replies = [json.loads(line) for line in self.launched(helper, env, input=
                '{"id":1,"op":"version"}\n{"id":2,"op":"trusted","prompt":false}\n').splitlines()]
            self.assertEqual([(reply["id"], reply["ok"]) for reply in replies], [(1, True), (2, True)])
            # The helper answers with its source's version, which goes up with each change to it.
            self.assertEqual(replies[0]["version"], int(re.search(r"^let version = (\d+)$", source.read_text(encoding="utf-8"), re.M)[1]))
            self.assertIsInstance(replies[1]["trusted"], bool)  # No prompt or Live operation; permission continuity needs a real terminal.
        suffix = ".exe" if os.name == "nt" else ""
        bridge = app / "bridge" / "package"
        self.assertIn(manifest["bridge"], self.launched(bridge / ("ableton-mcp-server" + suffix), env, "--version"))
        self.assertFalse((app / ("ableton-mcp-server" + suffix)).exists(), "the bridge ships once, in its package")
        requests = [
            {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"release-probe","version":"1"}}},
            {"jsonrpc":"2.0","method":"notifications/initialized"},
            {"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"live_status","arguments":{}}},
        ]
        replies = [json.loads(line) for line in self.launched(bridge / ("ableton-mcp-server" + suffix), env,
                         input="".join(json.dumps(request) + "\n" for request in requests)).splitlines()]
        self.assertEqual(len(replies), 2)
        self.assertEqual(next(reply for reply in replies if reply["id"] == 1)["result"]["serverInfo"]["version"], manifest["bridge"])
        status = json.loads(next(reply for reply in replies if reply["id"] == 2)["result"]["content"][0]["text"])
        self.assertFalse(status["connected"])
        self.assertEqual(status["adapter"], "unavailable")
        self.assertNotEqual(status.get("provenance"), "real-live")
        reply = json.loads(self.launched(bridge / ("ableton-mcp-analysis-worker" + suffix), env,
                              input=json.dumps({"mode":"analyze","source":{"pcmBase64":"AAAAPwAAAL8AAAA/AAAAvw==","sampleRate":48000}})))
        self.assertTrue(reply["ok"])
        self.assertEqual(reply["result"]["sampleCount"], 4)
        self.assertEqual(reply["result"]["peak"], 0.5)

    @unittest.skipUnless(os.environ.get("KUMI_NATIVE_RELEASES"), "built release interoperability runs in installer CI")
    def test_actual_built_bundle_migrates_the_bridge_and_restores_legacy_launch(self):
        # Exercise bridge/launcher handoff independently of the separate newer-app updater gate.
        artifacts = Path(os.environ["KUMI_NATIVE_RELEASES"])
        manifest = json.loads((artifacts / "kumi-release.json").read_text(encoding="utf-8"))
        home = self.root / "bridge transition home"
        markers, old, original_entry, env = self.legacy_installation(home)
        launcher = home / "bin" / ("kumi.cmd" if os.name == "nt" else "kumi")
        original_launcher = launcher.read_bytes()
        config, secret = Path(old["configPath"]), Path(old["secretPath"])
        config_before, secret_before = config.read_bytes(), secret.read_bytes()
        registry_path = Path(old["remoteScriptDirectory"]) / "ableton-live-v1.operations.json"
        registry_before = registry_path.read_bytes()
        expected_registry = (release.native.ROOT / "daws/ableton/protocol/ableton-live-v1.operations.json").read_bytes()
        canonical = json.dumps(json.loads(expected_registry), ensure_ascii=False, sort_keys=True, separators=(",", ":"))
        expected_hash = hashlib.sha256(canonical.encode()).hexdigest()
        self.assertNotEqual(old["registryHash"], expected_hash, "this installer transition must cross the registry change")
        receipt = Path(old["stateDirectory"]) / "install-receipt.json"
        (home / "app").rename(home / "app.previous")
        (home / "app").mkdir()
        archive = artifacts / manifest["targets"][self.target]["bundle"]
        self.assertEqual(release.native.digest(archive), manifest["targets"][self.target]["sha256"])
        with tarfile.open(archive) as bundle:
            bundle.extractall(home / "app", filter="data")
        # First native launch must return through the still-active old shell/.cmd, including errors.
        rejected = self.launch_result(launcher, env, "--unknown")
        self.assertEqual(rejected.returncode, 1, rejected.stdout + rejected.stderr)
        self.assertEqual(rejected.stdout, "")
        self.assertEqual(rejected.stderr, "Kumi: No option called --unknown; kumi --help lists the commands.\n")
        self.check_windows_launcher(launcher, self.native_windows_launcher())
        self.assertEqual(config.read_bytes(), config_before)
        self.assertEqual(self.launched(launcher, env, "--version"), f"Kumi {manifest['kumi']}\n")
        # No new flags or sign-in: the existing bridge reference leads to its original receipt. The handoff
        # installs this release's bridge, which is 1.7.5's own version until a release bumps it.
        opened = self.launched(launcher, env, input="/quit\n")
        current = json.loads(receipt.read_text(encoding="utf-8"))
        self.assertEqual(current["packageVersion"], manifest["bridge"])
        self.assertEqual(current["registryHash"], expected_hash)
        self.assertEqual(json.loads(registry_path.read_bytes()), json.loads(expected_registry))
        self.assertEqual(current["config"]["bridge"], old["config"]["bridge"])
        self.assertEqual(current["config"]["server"]["args"], ["--config", str(config)], opened)
        self.assertEqual(secret.read_bytes(), secret_before)
        self.check_existing_data(home, markers)
        self.check_windows_launcher(launcher, self.native_windows_launcher())
        self.launched(launcher, env, "update", "--rollback")
        self.assertEqual((home / "app/apps/kumi/bin/kumi.mjs").read_bytes(), original_entry)
        self.assertEqual(json.loads(receipt.read_text(encoding="utf-8"))["registryHash"], old["registryHash"])
        self.assertEqual(registry_path.read_bytes(), registry_before, "rollback must restore the exact prior registry")
        self.assertEqual(config.read_bytes(), config_before)
        self.assertEqual(secret.read_bytes(), secret_before)
        self.assertEqual(self.launched(launcher, env, "--version"), "Kumi 1.7.5\n")
        self.assertIn("anthropic     API key saved in Kumi", self.launched(launcher, env, "auth"))
        self.check_existing_data(home, markers)
        self.check_windows_launcher(launcher, self.native_windows_launcher())
        self.rollback_to_native(launcher, env, manifest, old)
        self.assertIn(manifest["kumi"], self.launched(launcher, env, "--version"))
        self.launched(launcher, env, input="/quit\n")
        reinstated = json.loads(receipt.read_text(encoding="utf-8"))
        self.assertEqual(reinstated["config"]["server"]["args"], ["--config", str(config)])
        self.assertEqual(reinstated["registryHash"], expected_hash)
        self.assertEqual(json.loads(registry_path.read_bytes()), json.loads(expected_registry))
        self.assertEqual(secret.read_bytes(), secret_before)
        self.check_existing_data(home, markers)
        self.check_windows_launcher(launcher, self.native_windows_launcher())

    @unittest.skipUnless(os.environ.get("KUMI_NATIVE_RELEASES"), "built release interoperability runs in installer CI")
    def test_actual_built_release_with_authoritative_old_updater(self):
        artifacts = Path(os.environ["KUMI_NATIVE_RELEASES"])
        manifest = json.loads((artifacts / "kumi-release.json").read_text(encoding="utf-8"))
        # A current 1.7.5 updater ignores a same-version application release. Keep this gate strict.
        self.assertGreater(tuple(map(int, manifest["kumi"].split("-")[0].split("."))), (1, 7, 5),
                           "the native transition must publish a newer application version than legacy 1.7.5")
        home = self.root / "production home"
        markers, old, original_entry, env = self.legacy_installation(home, windows_crlf=True)
        old_entry = home / "app/apps/kumi/bin/kumi.mjs"
        launcher = home / "bin" / ("kumi.cmd" if os.name == "nt" else "kumi")
        original_launcher = launcher.read_bytes()
        config, secret = Path(old["configPath"]), Path(old["secretPath"])
        receipt = Path(old["stateDirectory"]) / "install-receipt.json"
        config_before, secret_before = config.read_bytes(), secret.read_bytes()
        # The producer's installed command performs the real HTTP updater and application swap.
        # Direct Node imports or a native --version preflight would bypass the active .cmd hazard.
        with self.release_server(artifacts) as base:
            result = self.launch_result(launcher, dict(env, KUMI_RELEASES=base), "update")
        updated = result.stdout + result.stderr
        self.assertEqual(result.returncode, 0, updated)
        if manifest["bridge"] != old["packageVersion"]:
            # A newer bridge waits for the producer to say Live is closed. Unanswered here, the update says so
            # and leaves it to native startup, the same handoff a same-version bridge gets.
            self.assertIn("Is Live closed, with your work saved? (no terminal to answer in)\n", updated)
            self.assertIn("The bridge wasn't updated yet. Run ", updated)
            self.assertIn("it puts the bridge in Live and can restart Live for you", updated)
            self.assertNotIn("Nothing was changed", updated)
        self.assertIn(f"Kumi is now {manifest['kumi']}", updated)
        self.assertTrue((home / "app" / self.binary).is_file())
        self.assertEqual(config.read_bytes(), config_before, "the old version-only updater leaves the bridge for native startup")
        # A newer bridge has the native binary run the bridge step during the update, and its first start writes
        # the installer's launcher; with the same bridge, the first launch below does.
        self.check_windows_launcher(launcher, original_launcher if manifest["bridge"] == old["packageVersion"] else self.native_windows_launcher())
        self.assertEqual(self.launched(launcher, env, "--version"), f"Kumi {manifest['kumi']}\n")
        self.check_windows_launcher(launcher, self.native_windows_launcher())
        self.assertIn("anthropic/claude-sonnet-5-5", self.launched(launcher, env, "model"))
        self.assertIn("anthropic     API key saved in Kumi", self.launched(launcher, env, "auth"))
        self.check_existing_data(home, markers)
        # Opening as usual performs the receipt-bound bridge handoff before the conversation starts.
        self.launched(launcher, env, "--bridge-config", str(config), input="/quit\n")
        current = json.loads(receipt.read_text(encoding="utf-8"))
        self.assertEqual(current["packageVersion"], manifest["bridge"])
        self.assertEqual(current["config"]["bridge"], old["config"]["bridge"])
        self.assertEqual(current["config"]["server"]["args"], ["--config", str(config)])
        self.assertEqual(secret.read_bytes(), secret_before)
        self.check_existing_data(home, markers)
        self.check_windows_launcher(launcher, self.native_windows_launcher())
        # Native rollback restores both the app and the exact legacy bridge configuration.
        self.launched(launcher, env, "update", "--rollback")
        self.assertEqual(old_entry.read_bytes(), original_entry)
        self.assertEqual(config.read_bytes(), config_before)
        self.assertEqual(secret.read_bytes(), secret_before)
        self.assertEqual(self.launched(launcher, env, "--version"), "Kumi 1.7.5\n")
        self.assertIn("anthropic/claude-sonnet-5-5", self.launched(launcher, env, "model"))
        self.assertIn("anthropic     API key saved in Kumi", self.launched(launcher, env, "auth"))
        self.check_existing_data(home, markers)
        self.check_windows_launcher(launcher, self.native_windows_launcher())
        # The unchanged old rollback command can return to the retained native generation.
        self.rollback_to_native(launcher, env, manifest, old)
        self.assertIn(manifest["kumi"], self.launched(launcher, env, "--version"))
        self.assertTrue((home / "app" / self.binary).is_file())
        self.launched(launcher, env, "--bridge-config", str(config), input="/quit\n")
        self.assertEqual(json.loads(receipt.read_text(encoding="utf-8"))["config"]["server"]["args"], ["--config", str(config)])
        self.assertEqual(secret.read_bytes(), secret_before)
        self.check_existing_data(home, markers)
        self.check_windows_launcher(launcher, self.native_windows_launcher())

    def test_published_updater_swaps_after_native_probe_and_retains_user_data(self):
        reference = self.legacy_app() / "apps/kumi/dist/src/install.js"
        home = self.root / "home"
        entry = home / "app/apps/kumi/bin/kumi.mjs"
        entry.parent.mkdir(parents=True)
        entry.write_text("console.log('legacy Kumi')", encoding="utf-8")
        (home / "app/package.json").write_text('{"version":"1.7.5"}', encoding="utf-8")
        markers = ["settings.json", "auth.json", "history.json", "library/catalog.json", "conversations/session.json", "memory/producer.json"]
        for name in markers:
            file = home / name
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(f"unchanged {name}", encoding="utf-8")
        test = self.root / "old-updater.mjs"
        test.write_text('''import {readFileSync} from 'node:fs';
import {pathToFileURL} from 'node:url';
const {updateInstalled, rollbackInstalled} = await import(pathToFileURL(process.argv[2]));
const manifest = JSON.parse(readFileSync(process.argv[3] + '/kumi-release.json'));
const env = {KUMI_HOME:process.argv[4], KUMI_RELEASES:process.env.KUMI_RELEASES, KUMI_REMOTE_SCRIPTS_DIR:process.argv[4]+'/absent'};
const io = {env, out:process.stdout, fetcher: async url => new Response(url.endsWith('.json') ? JSON.stringify(manifest) : readFileSync(process.argv[3] + '/' + manifest.bundle))};
if (await updateInstalled(io) !== 0) throw new Error('old update failed');
if (await rollbackInstalled(io) !== 0) throw new Error('old rollback failed');
if (await rollbackInstalled(io) !== 0) throw new Error('old return-to-native failed');
''', encoding="utf-8")
        # The probe the old updater runs (the new app's adapter) downloads its platform's archive from
        # KUMI_RELEASES, which it inherits from this process, as an installed updater's probe does.
        with self.release_server(self.out) as base:
            completed = subprocess.run(["node", str(test), str(reference), str(self.out), str(home)], capture_output=True, text=True, encoding="utf-8",
                                       env=dict(os.environ, KUMI_RELEASES=base))
        self.assertEqual(completed.returncode, 0, completed.stdout + completed.stderr)
        self.assertIn("Kumi is now 99.0.0", completed.stdout)
        self.assertTrue((home / "app" / self.binary).exists())
        self.assertEqual((home / "app.previous/apps/kumi/bin/kumi.mjs").read_text(encoding="utf-8"), "console.log('legacy Kumi')")
        for name in markers:
            self.assertEqual((home / name).read_text(encoding="utf-8"), f"unchanged {name}")

if __name__ == '__main__':
    unittest.main()
