"""snapshots.py: what the UI and the FOCUS hook make of Kumi's state files (contract C3)."""

from __future__ import annotations

import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent


def _load(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


snapshots = _load("kumi_test_snapshots", HERE.parent / "snapshots.py")
fixtures = _load("kumi_test_ui_fixtures", HERE / "ui_fixtures.py")

NOW = 1_762_300_000_000


class StateTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        root = Path(self.tmp.name)
        self.data = root / "plugin-data" / "kumi"
        self.library = root / "samples"
        self.state = fixtures.write_state(self.data, self.library, audio="some", now_ms=NOW)

    def tearDown(self) -> None:
        self.tmp.cleanup()


class Liveness(StateTest):
    def test_a_fresh_heartbeat_is_connected_and_lists_each_snapshots_revision(self) -> None:
        status = snapshots.status(self.state, now_ms=NOW + 2_000)
        self.assertTrue(status["connected"])
        self.assertFalse(status["stale"])
        self.assertEqual(status["revisions"], {"status": 12, "focus": 88, "history": 9, "map": "r7", "palette": 0})
        self.assertEqual(status["project"]["name"], "Night Drive")
        self.assertEqual(status["owner"]["session_id"], fixtures.OWNER["session_id"])
        self.assertNotIn("schema", status)

    def test_a_heartbeat_older_than_ten_seconds_is_stale_and_nothing_can_be_undone(self) -> None:
        later = NOW + (snapshots.STALE_AFTER_S + 1) * 1000
        status = snapshots.status(self.state, now_ms=later)
        self.assertEqual((status["connected"], status["stale"]), (False, True))
        focus = snapshots.focus(self.state, now_ms=later)
        # What was last in focus stays readable, marked stale.
        self.assertEqual((focus["connected"], focus["stale"]), (False, True))
        self.assertEqual(focus["focus"]["track"]["name"], "Drums")
        history = snapshots.history(self.state, now_ms=later)
        self.assertEqual(len(history["items"]), 4)
        self.assertTrue(all(item["undo_available"] is False for item in history["items"]))
        # While fresh, the runtime's own word stands.
        fresh = snapshots.history(self.state, now_ms=NOW)
        self.assertEqual([item["undo_available"] for item in fresh["items"]], [True, True, False, False])

    def test_a_heartbeat_from_the_future_is_stale_too(self) -> None:
        self.assertTrue(snapshots.owner(self.state, now_ms=NOW - 60_000)["stale"])

    def test_a_heartbeat_or_number_the_runtime_cant_have_written_reads_as_stale_never_as_a_crash(self) -> None:
        path = self.state / "owner.json"
        last = path.read_text(encoding="utf-8")
        for bad in ("NaN", "Infinity", "-Infinity", "1e400", "1" + "0" * 400, str(2**64), "1e300"):
            with self.subTest(bad=bad[:12]):
                path.write_text(last.replace(f'"heartbeat": {NOW}', f'"heartbeat": {bad}'), encoding="utf-8")
                status = snapshots.status(self.state, now_ms=NOW)
                self.assertEqual((status["connected"], status["stale"], status["age_ms"]), (False, True, None))

    def test_nesting_deeper_than_a_snapshot_ever_is_reads_as_a_missing_file_even_when_it_parses(self) -> None:
        focus = self.state / "focus.json"
        for depth in (70, 900, 100_000):
            with self.subTest(depth=depth):
                focus.write_text('{"schema": 1, "focus": ' + "[" * depth + "]" * depth + "}", encoding="utf-8")
                self.assertIsNone(snapshots.read(self.state, "focus"))
                self.assertEqual(snapshots.focus(self.state, now_ms=NOW)["connected"], False)

    def test_a_runtime_that_says_it_stopped_is_stale_at_once(self) -> None:
        path = self.state / "owner.json"
        last = json.loads(path.read_text(encoding="utf-8"))
        path.write_text(json.dumps({**last, "running": False}), encoding="utf-8")
        status = snapshots.status(self.state, now_ms=NOW + 1_000)
        self.assertEqual((status["connected"], status["stale"], status["running"]), (False, True, False))
        self.assertTrue(all(item["undo_available"] is False for item in snapshots.history(self.state, now_ms=NOW + 1_000)["items"]))
        # A silence isn't a stop: a quiet heartbeat leaves `running` as the runtime last said it.
        path.write_text(json.dumps(last), encoding="utf-8")
        quiet = snapshots.status(self.state, now_ms=NOW + 60_000)
        self.assertEqual((quiet["stale"], quiet["running"]), (True, True))
        # An older runtime that doesn't say: neither running nor stopped, judged by its heartbeat alone.
        path.write_text(json.dumps({key: value for key, value in last.items() if key != "running"}), encoding="utf-8")
        unsaid = snapshots.status(self.state, now_ms=NOW + 1_000)
        self.assertEqual((unsaid["connected"], unsaid["stale"], unsaid["running"]), (True, False, None))

    def test_no_state_folder_reads_as_disconnected_never_as_an_error(self) -> None:
        empty = Path(self.tmp.name) / "nothing" / "state"
        status = snapshots.status(empty, now_ms=NOW)
        self.assertEqual((status["connected"], status["stale"]), (False, True))
        self.assertEqual(status["revisions"], {"status": None, "focus": None, "history": None, "map": None,
                                               "palette": 0})
        self.assertEqual(snapshots.history(empty, now_ms=NOW)["items"], [])
        self.assertFalse(snapshots.focus(empty, now_ms=NOW)["connected"])
        self.assertIsNone(snapshots.map_revision(empty))

    def test_without_owner_json_a_snapshot_keeps_its_own_owner_and_reads_stale(self) -> None:
        (self.state / "owner.json").unlink()
        status = snapshots.status(self.state, now_ms=NOW)
        # The runtime's chat is still where requests go; nothing is live without a heartbeat.
        self.assertEqual(status["owner"]["session_id"], fixtures.OWNER["session_id"])
        self.assertEqual((status["connected"], status["stale"]), (False, True))


class Files(StateTest):
    def test_a_file_of_another_schema_or_not_json_reads_as_missing(self) -> None:
        (self.state / "focus.json").write_text(json.dumps({"schema": 2, "seq": 1}), encoding="utf-8")
        self.assertIsNone(snapshots.read(self.state, "focus"))
        (self.state / "history.json").write_text("{not json", encoding="utf-8")
        self.assertIsNone(snapshots.read(self.state, "history"))
        self.assertEqual(snapshots.history(self.state, now_ms=NOW)["items"], [])

    def test_history_is_cut_to_the_limit_asked_within_two_hundred(self) -> None:
        self.assertEqual(len(snapshots.history(self.state, limit=2, now_ms=NOW)["items"]), 2)
        self.assertEqual(snapshots.history(self.state, limit=2, now_ms=NOW)["items"][0]["label"], "c14")
        self.assertEqual(len(snapshots.history(self.state, limit=0, now_ms=NOW)["items"]), 1)
        self.assertEqual(len(snapshots.history(self.state, limit="many", now_ms=NOW)["items"]), 4)

    def test_map_revisions_and_job_ids_never_name_a_file_outside_their_folder(self) -> None:
        (self.state.parent / "secret.json").write_text(json.dumps({"schema": 1, "seq": 1}), encoding="utf-8")
        self.assertIsNone(snapshots.map_revision(self.state, "../../secret"))
        self.assertIsNone(snapshots.map_revision(self.state, ".."))
        self.assertIsNone(snapshots.job(self.state, "../owner"))
        self.assertEqual(snapshots.job(self.state, "j-scan-1")["state"], "running")
        (self.state / "map" / "current").write_text("../owner\n", encoding="utf-8")
        self.assertIsNone(snapshots.map_current(self.state))

    def test_a_sound_is_found_only_on_the_current_map_revision(self) -> None:
        current = snapshots.map_revision(self.state)
        self.assertEqual(current["revision"], "r7")
        self.assertEqual(len(current["points"]), sum(group[4] for group in fixtures.GROUPS))
        sound = snapshots.sound(self.state, "s-r7-0091")
        self.assertEqual((sound["class"], sound["revision"], sound["sound_id"]), ("snare", "r7", "s-r7-0091"))
        self.assertIsNone(snapshots.sound(self.state, "s-r6-0091"))


class MapReads(StateTest):
    def setUp(self) -> None:
        super().setUp()
        snapshots._clear_map_cache()
        self.path = self.state / "map" / "r7.json"
        self.whole = json.loads(self.path.read_text(encoding="utf-8"))

    def _class(self) -> str | None:
        current = snapshots.map_revision(self.state)
        return None if current is None else current["sounds"]["s-r7-0091"]["class"]

    def _write_revision(self, name: str, body: dict | str) -> Path:
        target = self.state / "map" / f"{name}.json"
        text = body if isinstance(body, str) else json.dumps(body)
        temp = target.with_name(f"{name}.json.tmp")
        temp.write_text(text, encoding="utf-8")
        os.replace(temp, target)
        return target

    def test_a_map_revision_read_again_is_not_parsed_again(self) -> None:
        with mock.patch.object(snapshots, "_load", wraps=snapshots._load) as load:
            first = snapshots.map_revision(self.state)
            # Other snapshots are read every time, and don't take the map's place.
            snapshots.read(self.state, "status")
            snapshots.read(self.state, "status")
            again = snapshots.map_revision(self.state)
            sound = snapshots.sound(self.state, "s-r7-0091")
        self.assertIs(again, first)
        self.assertEqual(sound["class"], "snare")
        parsed = [call.args[0].name for call in load.call_args_list]
        self.assertEqual(parsed.count("r7.json"), 1, "a big library's map takes seconds to parse")
        self.assertEqual(parsed.count("status.json"), 2)

    def test_requests_that_arrive_together_share_one_parse(self) -> None:
        load = snapshots._load

        def slow(path: Path):
            time.sleep(0.05)  # long enough for every thread to be waiting while the first one parses
            return load(path)

        with mock.patch.object(snapshots, "_load", side_effect=slow) as parse:
            threads = [threading.Thread(target=snapshots.map_revision, args=(self.state,)) for _ in range(8)]
            for thread in threads:
                thread.start()
            for thread in threads:
                thread.join()
        self.assertEqual(parse.call_count, 1, "a page's first requests would each hold a map of their own")

    def test_a_replaced_map_file_is_read_anew_and_one_cut_short_or_too_big_is_never_kept(self) -> None:
        self.assertEqual(self._class(), "snare")
        # Replaced by atomic rename, as the runtime writes: the new file is what's read.
        self.whole["sounds"]["s-r7-0091"]["class"] = "clap"
        replacement = self.path.with_name("r7.json.tmp")
        replacement.write_text(json.dumps(self.whole), encoding="utf-8")
        os.replace(replacement, self.path)
        self.assertEqual(self._class(), "clap")
        # Cut short, it reads as missing, and once whole again it's read: nothing half-written was kept.
        text = json.dumps(self.whole)
        self.path.write_text(text[: len(text) // 2], encoding="utf-8")
        self.assertIsNone(self._class())
        self.whole["sounds"]["s-r7-0091"]["class"] = "snare"
        self.path.write_text(json.dumps(self.whole), encoding="utf-8")
        self.assertEqual(self._class(), "snare")
        # Over the cap, it reads as missing too, and isn't kept.
        self.whole["sounds"]["s-r7-0091"]["class"] = "kick"
        self.path.write_text(json.dumps(self.whole), encoding="utf-8")
        with mock.patch.object(snapshots, "SNAPSHOT_MAX_BYTES", 64):
            self.assertIsNone(self._class())
        self.assertEqual(self._class(), "kick")

    def test_two_loaded_copies_of_snapshots_share_one_map_cache_and_lock(self) -> None:
        other = _load("kumi_test_snapshots_copy", HERE.parent / "snapshots.py")
        self.addCleanup(sys.modules.pop, "kumi_test_snapshots_copy", None)
        self.assertIsNot(other, snapshots)
        self.assertIs(other._MAP_CACHE, snapshots._MAP_CACHE)
        first = snapshots.map_revision(self.state)
        with mock.patch.object(other, "_load", wraps=other._load) as other_load:
            second = other.map_revision(self.state)
        self.assertIs(second, first)
        self.assertEqual(other_load.call_count, 0, "dashboard and tools share one parsed map")
        # Concurrent cold-cache reads across both copies share the same lock and parse once.
        snapshots._clear_map_cache()
        entered = threading.Event()
        release = threading.Event()
        real_lock = snapshots._MAP_CACHE.lock
        waiting = 0
        waiting_lock = threading.Lock()
        all_waiting = threading.Event()

        class CountingLock:
            def __enter__(self_lock):
                nonlocal waiting
                if entered.is_set():
                    with waiting_lock:
                        waiting += 1
                        if waiting == 7:
                            all_waiting.set()
                real_lock.acquire()

            def __exit__(self_lock, *exc):
                real_lock.release()

        parses: list[str] = []
        results: list[dict | None] = []
        results_lock = threading.Lock()

        def gated_load(real_fn, tag: str):
            def call(path: Path):
                parses.append(tag)
                entered.set()
                self.assertTrue(release.wait(5), "test timed out waiting to release first parse")
                return real_fn(path)
            return call

        def run(mod) -> None:
            got = mod.map_revision(self.state)
            with results_lock:
                results.append(got)

        snapshots._MAP_CACHE.lock = CountingLock()
        try:
            with mock.patch.object(snapshots, "_load", side_effect=gated_load(snapshots._load, "a")), \
                    mock.patch.object(other, "_load", side_effect=gated_load(other._load, "b")):
                threads = [threading.Thread(target=run, args=(snapshots if i % 2 == 0 else other,)) for i in range(8)]
                threads[0].start()
                self.assertTrue(entered.wait(5))
                for thread in threads[1:]:
                    thread.start()
                self.assertTrue(all_waiting.wait(5))
                release.set()
                for thread in threads:
                    thread.join(5)
                    self.assertFalse(thread.is_alive())
        finally:
            release.set()
            snapshots._MAP_CACHE.lock = real_lock
        self.assertEqual(len(parses), 1, parses)
        self.assertEqual(len(results), 8)
        self.assertTrue(all(item is results[0] for item in results))

    def test_uncached_map_read_reuses_resident_map_but_never_pins_a_cold_one(self) -> None:
        cold = snapshots.map_revision(self.state, cache=False)
        self.assertEqual(cold["revision"], "r7")
        self.assertIsNone(snapshots._MAP_CACHE.parsed, "one-off reads like doctor must not keep a map resident")
        warm = snapshots.map_revision(self.state)
        self.assertIsNotNone(snapshots._MAP_CACHE.parsed)
        with mock.patch.object(snapshots, "_load", wraps=snapshots._load) as load:
            reused = snapshots.map_revision(self.state, cache=False)
        self.assertIs(reused, warm)
        self.assertEqual(load.call_count, 0)
        self.assertIsNotNone(snapshots._MAP_CACHE.parsed)

    def test_kept_map_is_dropped_before_next_parse_and_cleared_on_failure_or_prune(self) -> None:
        first = snapshots.map_revision(self.state)
        self.assertEqual(first["revision"], "r7")
        self.assertIsNotNone(snapshots._MAP_CACHE.parsed)
        # Asking for a nonexistent old revision does not evict a valid resident map.
        self.assertIsNone(snapshots.map_revision(self.state, "r999"))
        self.assertIsNotNone(snapshots._MAP_CACHE.parsed)
        # Switching to a new revision drops the old kept map BEFORE parsing the new one (never two maps resident).
        r8 = {**self.whole, "revision": "r8"}
        r8_path = self._write_revision("r8", r8)
        (self.state / "map" / "current").write_text("r8\n", encoding="utf-8")
        seen_during_parse: list[object] = []
        real_load = snapshots._load

        def spy_load(path: Path):
            seen_during_parse.append(snapshots._MAP_CACHE.parsed)
            return real_load(path)

        with mock.patch.object(snapshots, "_load", side_effect=spy_load):
            loaded = snapshots.map_revision(self.state)
        self.assertEqual(loaded["revision"], "r8")
        self.assertEqual(seen_during_parse, [None], "old map must be dropped before parsing the next revision")
        # A new revision over the cap clears the old kept map rather than leaving it resident.
        self._write_revision("r9", {**self.whole, "revision": "r9"})
        (self.state / "map" / "current").write_text("r9\n", encoding="utf-8")
        with mock.patch.object(snapshots, "SNAPSHOT_MAX_BYTES", 64):
            self.assertIsNone(snapshots.map_revision(self.state))
        self.assertIsNone(snapshots._MAP_CACHE.parsed)
        # A truncated (unparseable) new revision clears the old kept map.
        (self.state / "map" / "current").write_text("r8\n", encoding="utf-8")
        self.assertEqual(snapshots.map_revision(self.state)["revision"], "r8")
        self.assertIsNotNone(snapshots._MAP_CACHE.parsed)
        raw = json.dumps(r8)
        self._write_revision("r10", raw[: len(raw) // 2])
        (self.state / "map" / "current").write_text("r10\n", encoding="utf-8")
        self.assertIsNone(snapshots.map_revision(self.state))
        self.assertIsNone(snapshots._MAP_CACHE.parsed)
        # A wrong-schema new revision clears the old kept map.
        (self.state / "map" / "current").write_text("r8\n", encoding="utf-8")
        self.assertEqual(snapshots.map_revision(self.state)["revision"], "r8")
        self._write_revision("r11", {**self.whole, "schema": 2, "revision": "r11"})
        (self.state / "map" / "current").write_text("r11\n", encoding="utf-8")
        self.assertIsNone(snapshots.map_revision(self.state))
        self.assertIsNone(snapshots._MAP_CACHE.parsed)
        # A pruned revision file clears the kept map when read or when map/current disappears.
        (self.state / "map" / "current").write_text("r8\n", encoding="utf-8")
        self.assertEqual(snapshots.map_revision(self.state)["revision"], "r8")
        r8_path.unlink()
        self.assertIsNone(snapshots.map_revision(self.state))
        self.assertIsNone(snapshots._MAP_CACHE.parsed)
        (self.state / "map" / "current").write_text("r7\n", encoding="utf-8")
        self.assertEqual(snapshots.map_revision(self.state)["revision"], "r7")
        self.path.unlink()
        (self.state / "map" / "current").unlink()
        self.assertIsNone(snapshots.map_revision(self.state))
        self.assertIsNone(snapshots._MAP_CACHE.parsed)

    def test_identity_taken_inside_lock_avoids_wasted_parse_when_file_changes_while_waiting(self) -> None:
        # Reader B reaches the cache lock before the file is replaced; reader A parses the replacement first.
        # Because identity is taken inside the lock, B sees the new identity and reuses A's parse instead of
        # re-parsing with a stale pre-lock identity.
        real_lock = snapshots._MAP_CACHE.lock
        b_tid: list[int] = []
        b_at_lock = threading.Event()
        let_b_acquire = threading.Event()
        b_result: list[dict | None] = []

        class GatedLock:
            def __enter__(self_lock):
                if b_tid and threading.get_ident() == b_tid[0]:
                    b_at_lock.set()
                    self.assertTrue(let_b_acquire.wait(5), "timed out waiting to release reader B")
                real_lock.acquire()

            def __exit__(self_lock, *exc):
                real_lock.release()

        def reader_b() -> None:
            b_tid.append(threading.get_ident())
            b_result.append(snapshots.map_revision(self.state))

        snapshots._MAP_CACHE.lock = GatedLock()
        try:
            with mock.patch.object(snapshots, "_load", wraps=snapshots._load) as load:
                thread = threading.Thread(target=reader_b)
                thread.start()
                self.assertTrue(b_at_lock.wait(5))
                updated = json.loads(json.dumps(self.whole))
                updated["sounds"]["s-r7-0091"]["class"] = "clap"
                self._write_revision("r7", updated)
                a_result = snapshots.map_revision(self.state)
                let_b_acquire.set()
                thread.join(5)
                self.assertFalse(thread.is_alive())
        finally:
            let_b_acquire.set()
            snapshots._MAP_CACHE.lock = real_lock
        self.assertEqual(load.call_count, 1, "waiting reader must share the replacement's parse")
        self.assertIs(b_result[0], a_result)
        self.assertEqual(b_result[0]["sounds"]["s-r7-0091"]["class"], "clap")

    def test_a_map_whose_file_changed_during_parse_is_never_cached_even_if_identity_repeats(self) -> None:
        # Defence in depth (#1291): if the file is replaced mid-parse, the parsed result is returned to this caller
        # but never cached — even if a later stat reports the exact pre-parse identity again.
        first_id = snapshots._identity(self.path)
        self.assertIsNotNone(first_id)
        real_load = snapshots._load
        calls = 0

        def replace_on_first_parse(path: Path):
            nonlocal calls
            calls += 1
            data = real_load(path)
            if calls == 1:
                updated = json.loads(json.dumps(self.whole))
                updated["sounds"]["s-r7-0091"]["class"] = "clap"
                self._write_revision("r7", updated)
            return data

        with mock.patch.object(snapshots, "_load", side_effect=replace_on_first_parse):
            first = snapshots.map_revision(self.state)
            self.assertEqual(first["sounds"]["s-r7-0091"]["class"], "snare")
            self.assertIsNone(snapshots._MAP_CACHE.parsed, "post-parse identity changed: nothing cached")
            # Even if a later stat returned the pre-parse identity again, a second read must parse fresh.
            with mock.patch.object(snapshots, "_identity", return_value=first_id):
                second = snapshots.map_revision(self.state)
        self.assertEqual(calls, 2)
        self.assertEqual(second["sounds"]["s-r7-0091"]["class"], "clap")


class Media(StateTest):
    def _add_artifact(self, artifact_id: str, path: Path) -> None:
        artifacts = json.loads((self.state / "artifacts.json").read_text(encoding="utf-8"))
        artifacts["artifacts"][artifact_id] = {"path": str(path), "kind": "audio"}
        (self.state / "artifacts.json").write_text(json.dumps(artifacts), encoding="utf-8")

    def test_an_artifact_in_the_state_folders_artifacts_is_served_with_its_size_and_type(self) -> None:
        found = snapshots.media(self.state, "a-7f32")
        self.assertEqual((found["kind"], found["mime"]), ("audio", "audio/wav"))
        self.assertEqual(found["bytes"], os.path.getsize(found["path"]))
        info, data = snapshots.read_media(self.state, "a-7f32")
        self.assertEqual((info["bytes"], data[:4]), (len(data), b"RIFF"))

    def test_a_map_sound_is_served_only_from_an_approved_sample_folder(self) -> None:
        self.assertIsNone(snapshots.media(self.state, "s-r7-0091"))
        found = snapshots.media(self.state, "s-r7-0091", [str(self.library)])
        self.assertTrue(found["path"].endswith(".wav"))
        # A sound with no file on disk isn't served.
        self.assertIsNone(snapshots.media(self.state, "s-r7-0001", [str(self.library)]))

    def test_nothing_else_in_the_plugin_data_is_served_kumis_home_and_the_runtime_included(self) -> None:
        for place in ("kumi-home/bridge/token.json", "runtime/1.24.70/kumi", "setup/receipt.json", "state/status.json"):
            target = self.data / place
            target.parent.mkdir(parents=True, exist_ok=True)
            if not target.exists():
                target.write_bytes(b"secret")
            self._add_artifact(f"a-{target.name}", target)
            self.assertIsNone(snapshots.media(self.state, f"a-{target.name}", [str(self.library)]), place)
        # A map sound whose file sits in the plugin data, not an approved folder, isn't served either.
        current = json.loads((self.state / "map" / "r7.json").read_text(encoding="utf-8"))
        current["sounds"]["s-r7-0091"]["path"] = str(self.data / "kumi-home" / "bridge" / "token.json")
        (self.state / "map" / "r7.json").write_text(json.dumps(current), encoding="utf-8")
        self.assertIsNone(snapshots.media(self.state, "s-r7-0091", [str(self.library)]))

    def test_a_path_outside_every_approved_root_is_refused_even_through_a_symlink(self) -> None:
        outside = Path(self.tmp.name) / "elsewhere"
        outside.mkdir()
        (outside / "private.wav").write_bytes(b"RIFF")
        self._add_artifact("a-out", outside / "private.wav")
        link = self.state / "artifacts" / "link.wav"
        link.symlink_to(outside / "private.wav")
        self._add_artifact("a-link", link)
        self.assertIsNone(snapshots.media(self.state, "a-out", [str(self.library)]))
        self.assertIsNone(snapshots.media(self.state, "a-link", [str(self.library)]))
        self.assertIsNone(snapshots.read_media(self.state, "a-link", [str(self.library)]))
        self.assertIsNone(snapshots.media(self.state, "nothing-like-it"))

    def test_a_file_swapped_for_a_link_after_the_check_is_not_followed(self) -> None:
        outside = Path(self.tmp.name) / "elsewhere.wav"
        outside.write_bytes(b"RIFF-private")
        try:
            (Path(self.tmp.name) / "probe-link").symlink_to(outside)
        except (OSError, NotImplementedError):
            self.skipTest("this account can't make symlinks here")
        target = self.state / "artifacts" / "a-7f32-dusty.wav"
        real_media = snapshots.media

        def swapped(*args, **kwargs):
            found = real_media(*args, **kwargs)
            target.unlink()
            target.symlink_to(outside)
            return found

        snapshots.media = swapped
        try:
            self.assertIsNone(snapshots.read_media(self.state, "a-7f32"))
        finally:
            snapshots.media = real_media

    def test_a_file_replaced_by_another_between_the_check_and_the_open_is_not_served(self) -> None:
        # Where O_NOFOLLOW doesn't exist (Windows), the open file's identity must still be the one checked (#1000).
        other = Path(self.tmp.name) / "other.wav"
        other.write_bytes(b"RIFF-other")
        target = self.state / "artifacts" / "a-7f32-dusty.wav"
        real_open = snapshots.os.open

        def replacing_open(path, *args, **kwargs):
            os.replace(other, target)
            return real_open(path, *args, **kwargs)

        snapshots.os.open = replacing_open
        try:
            self.assertIsNone(snapshots.read_media(self.state, "a-7f32"))
        finally:
            snapshots.os.open = real_open

    def test_a_file_over_fifty_mib_is_not_served(self) -> None:
        big = self.state / "artifacts" / "big.wav"
        with big.open("wb") as file:
            file.truncate(snapshots.MEDIA_MAX_BYTES + 1)
        self._add_artifact("a-big", big)
        self.assertIsNone(snapshots.media(self.state, "a-big"))

    def test_windows_paths_compare_in_the_plain_drive_form_and_network_or_device_paths_are_refused(self) -> None:
        # Kumi's native snapshots use the verbatim drive form; a producer's folder is usually plain (W5 review L-S6).
        local = snapshots.local
        self.assertEqual(local(r"\\?\C:\Samples\Snare.wav", windows=True), r"C:\Samples\Snare.wav")
        self.assertEqual(local("//?/d:/Samples/Snare.wav", windows=True), "d:/Samples/Snare.wav")
        self.assertEqual(local(r"C:\Samples\Snare.wav", windows=True), r"C:\Samples\Snare.wav")
        for refused in (r"\\server\share\Snare.wav", "//server/share/Snare.wav", r"\\?\UNC\server\share\Snare.wav",
                        r"\\.\PhysicalDrive0", r"\\?\GLOBALROOT\Device\HarddiskVolume1\Snare.wav", "C:Snare.wav",
                        r"\Samples\Snare.wav",
                        # Names Windows reads as something else: a device, a dropped trailing dot or space, a stream.
                        r"C:\Samples\NUL", r"C:\Samples\com1.wav", r"C:\Samples\CON .wav", r"C:\Samples\Snare.wav.",
                        "C:\\Samples\\Snare.wav ", r"C:\Samples\Snare.wav:hidden", r"C:\Samples.\Snare.wav"):
            self.assertIsNone(local(refused, windows=True), refused)
        self.assertEqual(local(r"C:\Samples\Console Snare.wav", windows=True), r"C:\Samples\Console Snare.wav")
        self.assertEqual(local("/Users/me/Samples/Snare.wav", windows=False), "/Users/me/Samples/Snare.wav")
        for network in ("/net/server/Samples", "/Network/Servers/x", "//net/server", "/NET/server", "/tmp/../net/s"):
            self.assertIsNone(local(network, windows=False), network)  # the automounter's: a lookup mounts a share
        self.assertEqual(local("/Users/me/net/Snare.wav", windows=False), "/Users/me/net/Snare.wav")
        for firmlinked in ("/System/Volumes/Data/Network/Servers/x", "/System/Volumes/Data/net/server"):
            self.assertIsNone(local(firmlinked, windows=False), firmlinked)  # macOS: the same roots again
        for home in ("/home/someone/Samples", "/System/Volumes/Data/home/someone"):
            self.assertIsNone(local(home, windows=False, darwin=True), home)  # macOS's automounter serves /home
            self.assertEqual(local(home, windows=False, darwin=False), home, "elsewhere /home is a plain folder")

    def test_a_link_to_a_network_share_is_never_followed_nor_looked_up_and_a_local_one_is(self) -> None:
        # A link inside an approved folder, or a folder that is one, can lead to a share: its target is read without
        # following it and checked first, so nothing on another machine is ever looked up (rgzm, #1001).
        root = Path(os.path.realpath(self.tmp.name))
        share = r"\\server\share\Samples" if os.name == "nt" else "/net/server/Samples"
        (root / "real.wav").write_bytes(b"RIFF")
        try:
            (root / "Drums").symlink_to(share, target_is_directory=True)
            (root / "kick.wav").symlink_to(os.path.join(share, "kick.wav"))
            (root / "here.wav").symlink_to(root / "real.wav")
            (root / "loop-a.wav").symlink_to(root / "loop-b.wav")
            (root / "loop-b.wav").symlink_to(root / "loop-a.wav")
            climbing = [root / "climb.wav"] if os.name != "nt" else []  # relative, up to the root, then into /net
            for link in climbing:
                link.symlink_to("../" * len(root.parts) + "net/server/Samples/kick.wav")
        except OSError:
            self.skipTest("this system can't make links here")
        looked: list[str] = []
        real = {name: getattr(os, name) for name in ("stat", "lstat", "readlink")}

        def recording(name):
            def call(path, *args, **kwargs):
                looked.append(os.fspath(path))
                return real[name](path, *args, **kwargs)
            return call

        with mock.patch.multiple(os, **{name: recording(name) for name in real}):
            for path in (root / "Drums" / "kick.wav", root / "kick.wav", root / "loop-a.wav", *climbing):
                with self.subTest(path=str(path)):
                    self.assertIsNone(snapshots.resolved(str(path)))
            self.assertEqual(snapshots.resolved(str(root / "here.wav")), str(root / "real.wav"), "a local link is")
        self.assertFalse([path for path in looked if snapshots.local(path) is None or "server" in path], looked)

    def test_a_resolved_path_is_checked_again_so_a_link_to_a_share_is_refused_and_a_long_path_compares_plainly(self) -> None:
        # realpath's answer goes through the same check: a link inside an approved folder, or a folder that is one, can
        # lead to a network share, and a long path can come back in the verbatim form (rgzm, #999).
        real_realpath = snapshots.os.path.realpath
        try:
            snapshots.os.path.realpath = lambda path, *args, **kwargs: r"\\server\share\Snare.wav"
            self.assertIsNone(snapshots.resolved(r"C:\Samples\link.wav", windows=True))
            snapshots.os.path.realpath = lambda path, *args, **kwargs: "\\\\?\\C:\\" + "Long\\" * 60 + "Snare.wav"
            self.assertEqual(snapshots.resolved(r"C:\Samples\link.wav", windows=True), "C:\\" + "Long\\" * 60 + "Snare.wav")
        finally:
            snapshots.os.path.realpath = real_realpath

    @unittest.skipUnless(os.name == "nt", "Windows path forms")
    def test_on_windows_a_sound_named_verbatim_is_served_from_a_plain_folder_and_a_network_path_is_never_resolved(self) -> None:
        current_file = self.state / "map" / "r7.json"
        current = json.loads(current_file.read_text(encoding="utf-8"))
        plain = os.path.realpath(current["sounds"]["s-r7-0091"]["path"])
        current["sounds"]["s-r7-0091"]["path"] = "\\\\?\\" + plain
        current_file.write_text(json.dumps(current), encoding="utf-8")
        self.assertEqual(snapshots.media(self.state, "s-r7-0091", [str(self.library)])["path"].lower(), plain.lower())
        current["sounds"]["s-r7-0091"]["path"] = r"\\attacker\share\Snare.wav"
        current_file.write_text(json.dumps(current), encoding="utf-8")
        resolved = []
        real_realpath = snapshots.os.path.realpath
        snapshots.os.path.realpath = lambda path, *args, **kwargs: (resolved.append(str(path)), real_realpath(path, *args, **kwargs))[1]
        try:
            self.assertIsNone(snapshots.media(self.state, "s-r7-0091", [str(self.library)]))
        finally:
            snapshots.os.path.realpath = real_realpath
        self.assertFalse([path for path in resolved if "attacker" in path], resolved)

    @unittest.skipUnless(os.name == "nt", "Windows path forms")
    def test_on_windows_a_typed_folder_keeps_its_drive_and_loses_a_trailing_backslash_or_cmds_stray_quote(self) -> None:
        folder = str(self.library)  # C:\…\samples
        real = os.path.realpath(folder)  # as the disk spells it: a short name (RUNNER~1) written out
        for typed in (folder + "\\", folder.replace("\\", "/"), f'"{folder}\\"', folder + '\\"', folder.lower()):
            with self.subTest(typed=typed):
                kept, refusal = snapshots.typed_library_folder(typed)
                self.assertIsNone(refusal)
                self.assertEqual(kept.lower(), real.lower())
                self.assertFalse(kept.endswith("\\"))
        for typed in (folder[:3], "\\Samples", folder[:2] + "Samples"):  # a drive; a root with no drive; drive-relative
            with self.subTest(typed=typed):
                self.assertIsNone(snapshots.typed_library_folder(typed)[0])

    def test_same_place_identifies_existing_folders_by_inode_and_falls_back_safely(self) -> None:
        root = Path(os.path.realpath(self.tmp.name))
        drums, breaks = root / "Drums", root / "Breaks"
        drums.mkdir()
        breaks.mkdir()
        self.assertTrue(snapshots.same_place(str(drums)).startswith("inode:"))
        self.assertNotEqual(snapshots.same_place(str(drums)), snapshots.same_place(str(breaks)))
        try:
            alias = root / "Alias"
            alias.symlink_to(drums, target_is_directory=True)
        except OSError:
            alias = None
        if alias is not None:
            self.assertEqual(snapshots.same_place(str(alias)), snapshots.same_place(str(drums)))
            self.assertTrue(snapshots.has_folder([str(drums)], str(alias)))
        # Case-insensitive disk (macOS, Windows): another letter case of the same folder shares its (st_dev, st_ino).
        upper = root / "DRUMS"
        if upper.is_dir():
            self.assertEqual(snapshots.same_place(str(upper)), snapshots.same_place(str(drums)))
            self.assertTrue(snapshots.has_folder([str(upper)], str(drums)))
            self.assertEqual(snapshots.library_folders([str(upper), str(drums)]), [str(upper)])
        # On a case-sensitive disk too (Linux CI): resolved keeping typed case while os.stat sees the same inode.
        real_resolved, real_stat = snapshots.resolved, snapshots.os.stat
        upper_text, drums_text = str(upper), str(drums)
        with mock.patch.object(snapshots, "resolved",
                               side_effect=lambda path, *a, **kw: upper_text if path == upper_text else real_resolved(path, *a, **kw)), \
                mock.patch.object(snapshots.os, "stat",
                                  side_effect=lambda path, *a, **kw: real_stat(drums_text) if path == upper_text else real_stat(path, *a, **kw)):
            self.assertEqual(snapshots.same_place(upper_text), snapshots.same_place(drums_text))
            self.assertTrue(snapshots.has_folder([upper_text], drums_text))
        # Missing folders fall back to path form, distinct from each other and from inode ids.
        gone_a, gone_b = str(root / "GoneA"), str(root / "GoneB")
        self.assertTrue(snapshots.same_place(gone_a).startswith("path:"))
        self.assertNotEqual(snapshots.same_place(gone_a), snapshots.same_place(gone_b))
        # A filesystem reporting st_ino == 0 (or st_dev == 0) falls back to path form rather than colliding.
        zero = os.stat_result((0o040755, 0, 1, 1, 0, 0, 0, 0, 0, 0))
        with mock.patch.object(snapshots.os, "stat", return_value=zero):
            self.assertTrue(snapshots.same_place(str(drums)).startswith("path:"))
            self.assertNotEqual(snapshots.same_place(str(drums)), snapshots.same_place(str(breaks)))
        # Network paths (and links to them) are refused before os.stat is ever called.
        share = r"\\server\share\Samples" if os.name == "nt" else "/net/server/Samples"
        try:
            net_link = root / "NetLink"
            net_link.symlink_to(share, target_is_directory=True)
        except OSError:
            net_link = None
        stat_calls: list[str] = []
        with mock.patch.object(snapshots.os, "stat", side_effect=lambda p, *a, **kw: stat_calls.append(str(p))):
            self.assertTrue(snapshots.same_place(share).startswith("path:"))
            if net_link is not None:
                self.assertTrue(snapshots.same_place(str(net_link)).startswith("path:"))
        self.assertEqual(stat_calls, [])


class PublicViews(StateTest):
    def test_the_map_and_a_sound_as_clients_see_them_carry_no_file_path(self) -> None:
        self.assertIn("path", snapshots.sound(self.state, "s-r7-0091"))
        public = snapshots.public_map(self.state)
        self.assertEqual(public["revision"], "r7")
        self.assertNotIn("schema", public)
        self.assertTrue(public["sounds"])
        self.assertFalse(any("path" in sound for sound in public["sounds"].values()))
        self.assertNotIn(str(self.library), json.dumps(public))
        sound = snapshots.public_sound(self.state, "s-r7-0091")
        self.assertEqual((sound["class"], sound["revision"]), ("snare", "r7"))
        self.assertNotIn("path", sound)
        self.assertIsNone(snapshots.public_sound(self.state, "s-r6-0091"))
        self.assertIsNone(snapshots.public_map(self.state, "r6"))


class Imports(StateTest):
    def test_the_module_loads_and_reads_state_with_the_standard_library_alone(self) -> None:
        # `-S` leaves out every site-packages folder (FastAPI, Hermes's own packages) and `-I` the environment: what's
        # left is the standard library, as when Hermes's validate probe imports the plugin with only Hermes around it.
        code = (
            "import importlib.util, sys; from pathlib import Path; "
            f"spec = importlib.util.spec_from_file_location('snapshots', {str(HERE.parent / 'snapshots.py')!r}); "
            "module = importlib.util.module_from_spec(spec); spec.loader.exec_module(module); "
            "print(module.focus(Path(sys.argv[1]))['focus']['track']['name'], 'plugins' in sys.modules)"
        )
        done = subprocess.run([sys.executable, "-I", "-S", "-B", "-c", code, str(self.state)], capture_output=True, text=True, timeout=60)
        self.assertEqual((done.returncode, done.stdout.strip()), (0, "Drums False"), done.stderr)


if __name__ == "__main__":
    unittest.main()
