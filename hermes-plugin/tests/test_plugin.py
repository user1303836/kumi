"""The plugin as Hermes sees it: what register() registers (and that it does nothing else), and its tools through
their handlers against the fixture runtime: status and connect, a change with HISTORY and undo, the library, sounds."""
from __future__ import annotations

import argparse
import io
import json
import os
from pathlib import Path
import re
import tempfile
import threading
import time
from types import SimpleNamespace
import unittest
from unittest import mock

import support

kumi = support.plugin()
runtime = support.module("runtime")
tools = support.module("tools")
policy = support.module("policy")

PROJECT = {"expected_project_key": "live:night-drive", "expected_epoch": "1"}
LOUDER = {"title": "Louder drums", "steps": [{"tool": "set_track_volume", "input": {"track_ref": "t1", "volume_db": -4}}],
          **PROJECT}


def declared(field: str) -> set[str]:
    """A `provides_*` list of plugin.yaml (written in flow style: `[a, b]`)."""
    text = (support.PLUGIN_DIR / "plugin.yaml").read_text(encoding="utf-8")
    found = re.search(rf"^{field}:\s*\[([^\]]*)\]", text, re.MULTILINE | re.DOTALL)
    return {name.strip() for name in found[1].split(",") if name.strip()} if found else set()


class Register(unittest.TestCase):
    def test_it_registers_what_the_manifest_declares_and_does_nothing_else(self):
        ctx = support.Context()
        kumi.register(ctx)  # Context raises on anything but registering and settings
        self.assertEqual(set(ctx.tools), declared("provides_tools"))
        self.assertEqual(set(ctx.hooks), declared("provides_hooks"))
        self.assertEqual(set(ctx.commands), {"kumi"})
        self.assertEqual(set(ctx.cli), {"kumi"})
        self.assertEqual(set(ctx.references), {"kumi"})
        self.assertEqual(set(ctx.skills), {"daw", "sounds", "listening", "generate"})
        self.assertIn("kumi:daw", ctx.prompt["kumi"])

    def test_only_status_setup_and_connect_are_shown_before_kumi_is_set_up(self):
        host, _, data = support.host(self, installed=False)
        shown = tools.installed_check(host)
        self.assertFalse(shown())
        support.install(data)
        self.assertTrue(shown())
        self.assertEqual(tools.ALWAYS_SHOWN, {"kumi_status", "kumi_setup", "kumi_connect"})


class Tools(unittest.TestCase):
    def setUp(self):
        self.host, self.ctx, self.data = support.host(self)

    def received(self, tool: str) -> list[dict]:
        """The runtime's calls of `tool`, the approval hook's previews left out."""
        return [m["params"]["arguments"] for m in support.requests(self.data / "state")
                if m.get("params", {}).get("name") == tool and not m["params"]["arguments"].get("preview")]

    def test_status_before_setup_says_so_and_starts_nothing(self):
        host, _, data = support.host(self, installed=False)
        status = support.call(host, "kumi_status", {}, session_id="s1")
        self.assertEqual((status["setup"]["state"], status["setup"]["runtime"]), ("needs_runtime", {"installed": False}))
        self.assertEqual(status["message"], status["setup"]["message"])
        self.assertIn("github.com/user1303836/kumi", status["message"])
        self.assertEqual((status["connected"], status["daw"], status["runtime"]), (False, "ableton", None))
        self.assertEqual(support.call(host, "kumi_observe", {"scope": "focus"})["error"]["code"], "setup_needed")
        support.install(data)
        status = support.call(host, "kumi_status", {}, session_id="s1")
        self.assertIn("kumi_connect starts it", status["message"])
        self.assertIsNone(host.runtimes.get(data), "status never starts the runtime")
        self.assertEqual(support.call(host, "kumi_observe", {"scope": "focus"})["error"]["code"], "not_connected")

    def test_connect_starts_this_chats_runtime_and_status_then_reads_it(self):
        connected = support.call(self.host, "kumi_connect", {}, session_id="s1", task_id="t1", user_task="connect")
        self.assertEqual(connected["connected"], True)
        self.assertEqual(self.host.runtimes.get(self.data).owner_session, "s1", "the chat that started it")
        self.assertEqual(connected["project"], {"name": "Night Drive", "key": "live:night-drive", "epoch": "1"})
        status = support.call(self.host, "kumi_status", {}, session_id="s2")
        self.assertEqual((status["connected"], status["runtime"]["protocol"]), (True, "kumi-serve/1"))
        host = self.received("connect")[0]["_host"]
        self.assertEqual({key: host[key] for key in ("profile_id", "session_id", "task_id")},
                         {"profile_id": "default", "session_id": "s1", "task_id": "t1"})
        self.assertRegex(host["tool_call_id"], r"^call-\d+$", "the id Hermes gave the hook (CC-5)")
        self.host.on_session_finalize(session_id="s1", platform="cli")
        self.assertIsNone(self.host.runtimes.get(self.data), "the chat that started it ended")

    def test_connect_to_another_daw_than_the_runtimes_is_refused(self):
        support.call(self.host, "kumi_connect", {"daw": "ableton"}, session_id="s1")
        refused = support.call(self.host, "kumi_connect", {"daw": "reaper"}, session_id="s1")
        self.assertEqual(refused["error"]["code"], "other_daw")
        self.assertEqual(support.call(self.host, "kumi_connect", {"daw": "logic"})["error"]["code"], "invalid")

    def test_plugin_knowledge_refuses_writer_actions_fields_and_invalid_bounds_before_a_runtime_starts(self):
        invalid = [
            {"action": "wavetable"}, {"action": "prepare-preset"},
            *({"action": "guide", "device_ref": "d1", key: "private"} for key in ("file", "wavetable", "name")),
            {"action": "catalog", "file": "private"}, {"action": "catalog", "device_ref": "d1"},
            {"action": "guide", "device_ref": "d1", "plugin": "vital"},
            {"action": "guide"}, {"action": "guide", "device_ref": " "},
            {"action": "guide", "device_ref": "d" * 257},
            {"action": "catalog", "plugin": ""}, {"action": "catalog", "query": "q" * 1001},
            *({"action": "catalog", "limit": value} for value in (True, 0, 41, 2.5, "2")),
            *({"action": "catalog", "max_chars": value} for value in (False, 499, 20001, "8000")),
        ]
        for args in invalid:
            with self.subTest(args=args):
                answer = support.call(self.host, "kumi_plugin_knowledge", args, session_id="s1")
                self.assertEqual(answer["error"]["code"], "invalid")
        self.assertIsNone(self.host.runtimes.get(self.data))
        self.assertEqual(support.requests(self.data / "state"), [])

    def test_a_change_its_history_and_its_undo(self):
        support.call(self.host, "kumi_connect", {}, session_id="s1")
        applied = support.call(self.host, "kumi_change", {**LOUDER, "preview": True}, session_id="s1")
        self.assertEqual((applied["state"], applied["undo_available"]), ("applied", True))
        self.assertNotIn("preview", self.received("change")[0], "a preview is the approval hook's, never the model's")
        [row] = support.call(self.host, "kumi_history", {"limit": 5})["items"]
        self.assertEqual((row["id"], row["title"], row["family"]), (applied["history_ids"][0], "Louder drums", "mixer"))
        self.assertLessEqual(set(row), set(tools.HISTORY_FIELDS), "a live answer says C1's fields only too")
        undone = support.call(self.host, "kumi_undo", {"history_id": row["id"]}, session_id="s1")
        self.assertEqual(undone["state"], "undone")
        self.assertEqual(support.call(self.host, "kumi_read", {"action": "data"})["rows"][0]["volume_db"], -6.0)

    def test_without_a_runtime_here_history_is_as_last_published_c1s_fields_and_nothing_undoable(self):
        self.assertEqual(support.call(self.host, "kumi_history", {}),
                         {"items": [], "from": "last_published", "note": "Kumi hasn't run in this profile yet."})
        support.call(self.host, "kumi_connect", {}, session_id="s1")
        applied = support.call(self.host, "kumi_change", LOUDER, session_id="s1")
        elsewhere = tools.Host(self.ctx, runtime.Runtimes(), data_dir=lambda: self.data, pinned=lambda: support.VERSION)
        another = support.call(elsewhere, "kumi_history", {"limit": 5})  # another Hermes process: its own runtimes
        [row] = another["items"]
        self.assertEqual(row["id"], applied["history_ids"][0])
        self.assertLessEqual(set(row), set(tools.HISTORY_FIELDS), "C1's fields only, never CC-5's (12a)")
        self.assertEqual((row["undo_available"], another["stale"]), (False, False), "running elsewhere (12b)")
        self.assertIn("another Hermes process", another["note"])
        self.host.runtimes.stop_all()
        stopped = support.call(self.host, "kumi_history", {"limit": 5})
        self.assertIsNone(self.host.runtimes.get(self.data), "reading HISTORY starts nothing")
        self.assertEqual((stopped["items"][0]["id"], stopped["running"]), (applied["history_ids"][0], False))
        self.assertNotIn("unexpectedly", stopped["note"], "a clean stop isn't a crash")
        self.assertIsInstance(stopped["as_of"], int)

    def test_published_history_shows_whatever_setup_says_and_says_when_it_cant_be_read(self):
        support.call(self.host, "kumi_connect", {}, session_id="s1")
        applied = support.call(self.host, "kumi_change", LOUDER, session_id="s1")
        self.host.runtimes.stop_all()
        repinned = tools.Host(self.ctx, runtime.Runtimes(), data_dir=lambda: self.data, pinned=lambda: "9.9.9")
        self.assertEqual([row["id"] for row in support.call(repinned, "kumi_history", {})["items"]],
                         applied["history_ids"], "a setup that needs redoing doesn't hide HISTORY")
        (self.data / "state" / "history.json").write_text(json.dumps({"schema": 2, "items": []}), encoding="utf-8")
        self.assertEqual(support.call(self.host, "kumi_history", {})["note"], "Kumi's published HISTORY can't be read.")

    def test_history_after_kumi_died_says_its_last_change_may_be_missing(self):
        support.call(self.host, "kumi_connect", {}, session_id="s1")
        support.call(self.host, "kumi_change", LOUDER, session_id="s1")
        self.host.runtimes.stop_all()
        owner = self.data / "state" / "owner.json"  # as a runtime that died leaves it: running, its last beat long ago
        owner.write_text(json.dumps({**json.loads(owner.read_text(encoding="utf-8")), "running": True, "heartbeat": 1,
                                     "at": 1}), encoding="utf-8")
        published = support.call(self.host, "kumi_history", {})
        self.assertTrue(published["stale"])
        self.assertIn("Kumi stopped unexpectedly; its last change may be missing here or unsure.", published["note"])

    def test_a_scheduled_job_reads_published_history_even_with_kumi_running_here(self):
        support.call(self.host, "kumi_connect", {}, session_id="s1")
        support.call(self.host, "kumi_change", LOUDER, session_id="s1")
        asked = len(self.received("history"))
        self.ctx.cron_execution = object()  # Hermes's ctx.current_cron_execution(): a cron run is executing now
        published = support.call(self.host, "kumi_history", {}, session_id="cron-1")
        self.assertEqual((published["from"], len(published["items"])), ("last_published", 1))
        self.assertIn("scheduled job", published["note"])
        self.assertEqual(len(self.received("history")), asked, "the runtime was never asked (12d)")

    def test_while_a_stopped_runtime_settles_status_and_the_hook_say_so(self):
        host, _, data = support.host(self, None, "--slow", "history=3")
        support.call(host, "kumi_connect", {}, session_id="s1")
        live = host.runtimes.get(data)
        caller = threading.Thread(target=lambda: support.call(host, "kumi_history", {}, session_id="s1"))
        caller.start()
        self.addCleanup(live.gone.wait, 15)  # after the call: the runtime settles and exits before its folder goes
        self.addCleanup(caller.join)
        deadline = time.monotonic() + 10
        while live.in_flight != 1 and time.monotonic() < deadline:  # the call is in flight
            time.sleep(0.02)
        host.on_session_finalize("s1")  # the chat ends with its call in flight
        status = support.call(host, "kumi_status", {})
        self.assertEqual((status["running"], status["settling"], status["owner"]["session_id"]), (True, True, "s1"),
                         "the holder the runtime last published")
        decision = policy.pre_tool_call(host, tool_name="kumi_change", args=LOUDER, session_id="s2", tool_call_id="c1")
        self.assertEqual(decision["action"], "block")
        self.assertNotIn("change", [m.get("params", {}).get("name") for m in support.requests(data / "state")],
                         "the hook asked the stopping runtime for nothing")

    def test_a_write_whose_answer_never_came_is_unsure_and_never_sent_again(self):
        host, _, data = support.host(self, None, "--slow", "change=2")
        support.call(host, "kumi_connect", {}, session_id="s1")
        with mock.patch.object(tools, "WRITE_TIMEOUT", 0.3):
            unsure = support.call(host, "kumi_change", LOUDER, session_id="s1")
        self.assertEqual(unsure["state"], "unsure")
        self.assertIn("Don't send it again", unsure["hint"])
        sent = [m for m in support.requests(data / "state") if m.get("params", {}).get("name") == "change"
                and not m["params"]["arguments"].get("preview")]
        self.assertEqual(len(sent), 1)

    def test_the_producers_stop_cancels_its_own_turns_change_in_flight_and_it_is_unsure(self):
        host, _, data = support.host(self, None, "--slow", "change=1", session_key="agent:main:tui:s1")
        support.call(host, "kumi_connect", {}, session_id="s1")
        stopped = host.on_loop_stopped  # what Hermes's agent_loop_stopped hook calls
        stopped(session_key="agent:main:tui:s1", platform="tui", reason="user_stop")
        applied = support.call(host, "kumi_change", LOUDER, session_id="s1")
        self.assertEqual(applied["state"], "applied", "a Stop before the call isn't this call's")

        def sent() -> list:
            return [m["id"] for m in support.requests(data / "state") if m.get("method") == "tools/call"
                    and m["params"]["name"] == "change" and not m["params"]["arguments"].get("preview")]

        before, answers = len(sent()), []
        caller = threading.Thread(target=lambda: answers.append(support.call(host, "kumi_change", LOUDER,
                                                                             session_id="s1")))
        caller.start()
        self.assertTrue(support.eventually(lambda: len(sent()) > before), "the change was sent")
        stopped(session_key="agent:main:tui:another-chat", platform="tui", reason="user_stop")
        stopped(session_key="agent:main:tui:s1", platform="tui", reason="user_stop")
        caller.join(10)
        self.assertEqual((answers[0]["state"], answers[0]["code"]), ("unsure", "interrupted"), answers)
        self.assertIn("Don't send it again", answers[0]["hint"])
        self.assertTrue(support.eventually(lambda: [m["params"]["requestId"] for m in support.requests(data / "state")
                                                    if m.get("method") == "notifications/cancelled"]
                                           == sent()[before:]), "the runtime is told to stop that call, and only it")

    def test_an_approved_folder_is_kept_for_the_next_runtime_and_a_sound_map_needs_no_daw(self):
        """Nothing connected (no DAW open): adding a folder and scanning start Kumi's runtime themselves, and a scan
        asked with none running names the settings' folders, the ones the runtime it starts is given."""
        added = support.call(self.host, "kumi_library", {"action": "add_folder", "folder": support.DRUMS + os.sep})
        self.assertEqual(added["folders"], [support.DRUMS])
        self.assertEqual(self.ctx.settings["library_folders"], [support.DRUMS])
        support.call(self.host, "kumi_library", {"action": "add_folder", "folder": support.DRUMS})
        self.assertEqual(self.ctx.settings["library_folders"], [support.DRUMS], "kept once")
        self.assertIn("isn't a full path", support.call(self.host, "kumi_library", {"action": "add_folder",
                                                                                   "folder": "Drums"})["blocked"])
        self.host.runtimes.stop_all()
        asked = policy.pre_tool_call(self.host, tool_name="kumi_library", args={"action": "scan"}, session_id="s1",
                                     tool_call_id="c-scan")
        self.assertEqual(asked["message"].splitlines()[1], f"• {support.DRUMS}")
        self.assertIn("job_id", support.call(self.host, "kumi_library", {"action": "scan"}, session_id="s1"))
        started = json.loads((self.data / "state" / "fixture-start.json").read_text(encoding="utf-8"))
        at = started["argv"].index("--library-root")
        self.assertEqual(started["argv"][at:at + 2], ["--library-root", support.DRUMS])
        self.assertEqual(self.received("connect"), [], "no DAW was asked for")

    @staticmethod
    def library_calls(data: Path) -> list[tuple[str, str]]:
        """Each add_folder and scan the runtime got, with the host call id it went under."""
        sent = [m["params"]["arguments"] for m in support.requests(data / "state")
                if m.get("params", {}).get("name") == "library"]
        return [(args["action"], args["_host"]["tool_call_id"]) for args in sent if args["action"] in ("add_folder", "scan")]

    def test_a_folder_and_its_first_scan_run_as_one_call(self):
        made = support.call(self.host, "kumi_library", {"action": "add_folder", "folder": support.DRUMS, "scan": True},
                            session_id="s1")
        self.assertIn("job_id", made, "the scan's job, to follow with kumi_job")
        self.assertEqual((made["added"], made["folders"]), (support.DRUMS, [support.DRUMS]))
        self.assertEqual(self.ctx.settings["library_folders"], [support.DRUMS])
        (add, call), (scan, step) = self.library_calls(self.data)
        self.assertEqual((add, scan, step), ("add_folder", "scan", f"{call}:scan"),
                         "each under a host call of its own: the runtime runs one per id, and refuses another")
        self.assertFalse([args for args in self.received("library") if "scan" in args], "`scan` never reaches the runtime")
        # A scan that can't start (the first is still running) still says the folder was kept.
        breaks = str(support.SAMPLES / "Breaks")
        again = support.call(self.host, "kumi_library", {"action": "add_folder", "folder": breaks, "scan": True},
                             session_id="s1")
        self.assertEqual((again["added"], again["error"]["code"]), (breaks, "busy"), again)
        self.assertEqual(self.ctx.settings["library_folders"], [support.DRUMS, breaks])
        for wrong in ({"action": "scan", "scan": True}, {"action": "add_folder", "folder": support.DRUMS, "scan": "yes"}):
            with self.subTest(args=wrong):
                self.assertIn("scan goes only with add_folder", support.call(self.host, "kumi_library", wrong)["blocked"])

    def test_a_scan_reads_a_folder_added_from_the_terminal_and_names_one_it_had_to_leave_out(self):
        host, ctx, data = support.host(self, None, "--real-folders")  # folders taken as `kumi serve` takes them
        ctx.surface = "desktop"  # where an approval shows whole: the terminal's panel is too short for these paths
        place = Path(os.path.realpath(self.enterContext(tempfile.TemporaryDirectory())))
        drums, breaks, gone, alias = place / "Drums", place / "Breaks", place / "Unplugged", place / "Alias"
        drums.mkdir()
        breaks.mkdir()
        try:
            alias.symlink_to(breaks, target_is_directory=True)
        except OSError:
            alias = breaks  # no links here: the folder under its own name
        support.call(host, "kumi_connect", {}, session_id="s1")  # the chat's runtime, started with no folders
        ctx.settings["library_folders"] = [str(drums), str(gone), str(alias)]  # added since, outside the chat

        def asked() -> dict:
            return policy.pre_tool_call(host, tool_name="kumi_library", args={"action": "scan"}, session_id="s1",
                                        tool_call_id="c-scan")

        first = asked()
        lines = first["message"].splitlines()
        self.assertEqual("".join(lines[1:lines.index(policy.AUDIO_ONLY)]), f"• {drums}• {breaks}",
                         "what the scan will read, by its real place, and not the folder that's gone")
        self.assertRegex(first["rule_key"], r"^kumi:folder_read:scan\+[0-9a-f]{16}:s1$")
        made = support.call(host, "kumi_library", {"action": "scan"}, session_id="s1")
        self.assertIn("job_id", made, made)
        self.assertEqual(made["left_out"], [{"folder": str(gone), "reason": tools.NOT_THERE}])
        status = support.call(host, "kumi_library", {"action": "status"}, session_id="s1")
        self.assertEqual(status["folders"], [str(drums), str(breaks)], "the running runtime was handed them, once")
        ids = [ident for _, ident in self.library_calls(data)]
        self.assertEqual((len(ids), len(set(ids))), (3, 3), "two adds and the scan, each a host call of its own")
        # An approval given for the session or for always covers these folders, and never one added since.
        self.assertEqual(asked()["rule_key"], first["rule_key"], "the same folders, now all the runtime's")
        loops = place / "Loops"
        loops.mkdir()
        ctx.settings["library_folders"] = [*ctx.settings["library_folders"], str(loops)]
        self.assertNotEqual(asked()["rule_key"], first["rule_key"], "a folder added since: the scan asks again")

    def test_a_folder_the_runtime_has_as_the_disk_spells_it_is_neither_handed_over_nor_asked_twice(self):
        place = Path(os.path.realpath(self.enterContext(tempfile.TemporaryDirectory())))
        real, alias = place / "Samples", place / "Alias"
        real.mkdir()
        try:
            alias.symlink_to(real, target_is_directory=True)
        except OSError:
            self.skipTest("this system can't make links here")
        # `kumi serve` keeps a folder as the disk spells it; the setting, as the producer wrote it.
        support.call(self.host, "kumi_library", {"action": "add_folder", "folder": str(real)}, session_id="s1")
        self.ctx.settings["library_folders"] = [str(alias)]
        asked = policy.pre_tool_call(self.host, tool_name="kumi_library", args={"action": "scan"}, session_id="s1",
                                     tool_call_id="c-scan")
        lines = asked["message"].splitlines()
        self.assertEqual("".join(lines[1:lines.index(policy.AUDIO_ONLY)]), f"• {alias}", "once, as the setting has it")
        self.assertIn("job_id", support.call(self.host, "kumi_library", {"action": "scan"}, session_id="s1"))
        status = support.call(self.host, "kumi_library", {"action": "status"}, session_id="s1")
        self.assertEqual(status["folders"], [str(real)], "the runtime had it already")

    def test_a_folder_typed_in_another_letter_case_is_neither_handed_over_nor_listed_twice(self):
        snapshots = support.module("snapshots")
        place = Path(os.path.realpath(self.enterContext(tempfile.TemporaryDirectory())))
        real, typed = place / "Drums", place / "DRUMS"
        real.mkdir()
        # `kumi serve` keeps the disk's spelling (`.../Drums`); the setting may hold another letter case (`.../DRUMS`).
        support.call(self.host, "kumi_library", {"action": "add_folder", "folder": str(real)}, session_id="s1")
        self.ctx.settings["library_folders"] = [str(typed)]

        def check() -> None:
            asked = policy.pre_tool_call(self.host, tool_name="kumi_library", args={"action": "scan"}, session_id="s1",
                                         tool_call_id="c-scan")
            lines = asked["message"].splitlines()
            self.assertEqual("".join(lines[1:lines.index(policy.AUDIO_ONLY)]), f"• {typed}",
                             "listed once, never twice under both spellings")
            self.assertEqual(tools.folders_to_hand_over(self.host, [str(real)]), ([], []), "not handed over again")
            self.assertFalse(tools.keep_library_folder(self.host, str(real)), "cannot be added again under disk spelling")
            self.assertEqual(self.ctx.settings["library_folders"], [str(typed)])
            before = len(self.library_calls(self.data))
            self.assertIn("job_id", support.call(self.host, "kumi_library", {"action": "scan"}, session_id="s1"))
            self.assertEqual([action for action, _ in self.library_calls(self.data)[before:]], ["scan"],
                             "no redundant add_folder on scan")

        if typed.is_dir():  # macOS / Windows case-insensitive disk: completely unmocked
            check()
        else:  # Linux case-sensitive disk: simulate macOS's realpath keeping typed case while os.stat returns same inode
            real_resolved, real_stat = snapshots.resolved, snapshots.os.stat
            typed_text, real_text = str(typed), str(real)
            with mock.patch.object(snapshots, "resolved",
                                   side_effect=lambda p, *a, **kw: typed_text if p == typed_text else real_resolved(p, *a, **kw)), \
                    mock.patch.object(snapshots.os, "stat",
                                      side_effect=lambda p, *a, **kw: real_stat(real_text) if p == typed_text else real_stat(p, *a, **kw)):
                check()

    def test_follow_up_library_call_ids_stay_within_the_runtimes_byte_cap_and_key_on_the_folder(self):
        # Unit checks on step_identity: 256 UTF-8 byte boundary, digest fallback, and blank/missing ids.
        for empty in (None, "", "   "):
            self.assertIsNone(tools.step_identity(self.host, {"tool_call_id": empty}, "scan")["tool_call_id"])
        exact = "a" * (tools.HOST_ID_MAX - len(":scan"))
        self.assertEqual(tools.step_identity(self.host, {"tool_call_id": exact}, "scan")["tool_call_id"], f"{exact}:scan")
        over = "a" * (tools.HOST_ID_MAX - len(":scan") + 1)
        hashed = tools.step_identity(self.host, {"tool_call_id": over}, "scan")["tool_call_id"]
        self.assertLessEqual(len(hashed.encode("utf-8")), tools.HOST_ID_MAX)
        self.assertNotEqual(hashed, over)
        self.assertNotEqual(hashed, tools.step_identity(self.host, {"tool_call_id": over}, "add:0123456789abcdef")["tool_call_id"])
        # Multi-byte UTF-8: character count fits 256, but byte length with step exceeds 256.
        multibyte = "é" * 127  # 254 UTF-8 bytes; + ":scan" = 259 UTF-8 bytes
        hashed_utf8 = tools.step_identity(self.host, {"tool_call_id": multibyte}, "scan")["tool_call_id"]
        self.assertLessEqual(len(hashed_utf8.encode("utf-8")), tools.HOST_ID_MAX)
        self.assertNotEqual(hashed_utf8, multibyte)

        # End-to-end against --real-folders (which enforces serve's 256-byte _host cap and outer dedup).
        def call_with_id(host, args: dict, ident: str) -> dict:
            hook = {"session_id": "s1", "task_id": None, "tool_call_id": ident, "turn_id": "u1",
                    "api_request_id": "a1", "middleware_trace": []}
            decision = policy.pre_tool_call(host, tool_name="kumi_library", args=args, **hook)
            self.assertIsNotNone(decision)
            self.assertEqual(decision["action"], "approve", decision)
            policy.post_approval_response(host, tool_call_id=ident, choice="once")
            return support.handle(host, "kumi_library", args, session_id="s1")

        host, ctx, data = support.host(self, None, "--real-folders")
        ctx.surface = "desktop"
        place = Path(os.path.realpath(self.enterContext(tempfile.TemporaryDirectory())))
        drums, breaks, loops = place / "Drums", place / "Breaks", place / "Loops"
        for folder in (drums, breaks, loops):
            folder.mkdir()
        support.call(host, "kumi_connect", {}, session_id="s1")
        ctx.settings["library_folders"] = [str(drums)]
        long_id = "c" * 256
        made = call_with_id(host, {"action": "add_folder", "folder": str(breaks), "scan": True}, long_id)
        self.assertIn("job_id", made, made)
        self.assertNotIn("error", made, made)
        self.assertNotIn("left_out", made, made)
        sent_ids = [ident for _, ident in self.library_calls(data)]
        self.assertEqual((len(sent_ids), len(set(sent_ids))), (3, 3), "add_folder, hand-over add, and scan: all distinct")
        self.assertTrue(all(len(ident.encode("utf-8")) <= tools.HOST_ID_MAX for ident in sent_ids), sent_ids)
        # Cancel the running scan so another scan can start with a multi-byte long id too.
        support.call(host, "kumi_library", {"action": "cancel", "job_id": made["job_id"]}, session_id="s1")
        support.call(host, "kumi_job", {"job_id": made["job_id"]}, session_id="s1")
        ctx.settings["library_folders"] = [*ctx.settings["library_folders"], str(loops)]
        before = len(self.library_calls(data))
        scanned = call_with_id(host, {"action": "scan"}, multibyte)
        self.assertIn("job_id", scanned, scanned)
        self.assertNotIn("left_out", scanned, scanned)
        utf8_ids = [ident for _, ident in self.library_calls(data)[before:]]
        self.assertEqual((len(utf8_ids), len(set(utf8_ids))), (2, 2))
        self.assertTrue(all(len(ident.encode("utf-8")) <= tools.HOST_ID_MAX for ident in utf8_ids), utf8_ids)

        # Replay of the same host call id after the folder list changed must not refuse a new folder as `duplicate`
        # (hand-over steps key on the folder, never its position in the list).
        host2, ctx2, data2 = support.host(self, None, "--real-folders")
        ctx2.surface = "desktop"
        support.call(host2, "kumi_connect", {}, session_id="s1")
        ctx2.settings["library_folders"] = [str(drums)]
        first = call_with_id(host2, {"action": "scan"}, "c-replay")
        self.assertIn("job_id", first, first)
        self.assertNotIn("left_out", first, first)
        ctx2.settings["library_folders"] = [str(loops), str(drums)]  # `loops` is now position 1 in hand-over
        replayed = call_with_id(host2, {"action": "scan"}, "c-replay")
        self.assertIn("job_id", replayed, replayed)
        self.assertNotIn("left_out", replayed, replayed)
        status = support.call(host2, "kumi_library", {"action": "status"}, session_id="s1")
        self.assertEqual(status["folders"], [str(drums), str(loops)], "the new folder was handed over, not refused")

    def test_the_runtime_may_read_finished_media_only_from_hermess_generated_audio_and_kumis_own_designs(self):
        generated = os.path.join(str(support.ROOT), "hermes", "cache", "generated", "audio")
        host, _, data = support.host(self, media_roots=[generated])
        support.call(host, "kumi_connect", {}, session_id="s1")
        started = json.loads((data / "state" / "fixture-start.json").read_text(encoding="utf-8"))["argv"]
        self.assertEqual([started[i + 1] for i, arg in enumerate(started) if arg == "--media-root"],
                         [generated, str(data / "state" / "designs")])

    def test_hermess_generated_audio_folder_is_this_profiles_and_kumi_never_makes_it(self):
        try:
            import hermes_constants  # noqa: F401  (only where Hermes is importable: CI's Hermes job)
        except ImportError:
            self.skipTest("Hermes isn't importable here")
        import tempfile
        home = tempfile.TemporaryDirectory()
        self.addCleanup(home.cleanup)
        host = support.module("tools").Host(support.Context(), None)
        with mock.patch.dict("os.environ", {"HERMES_HOME": home.name}):
            [root] = host.media_roots()
        self.assertEqual(Path(root), Path(home.name) / "cache" / "generated" / "audio")
        self.assertFalse((Path(home.name) / "cache").exists(), "Kumi writes nothing outside its plugin data")

    def test_sounds_reach_the_model_by_id_never_by_path(self):
        support.call(self.host, "kumi_connect", {}, session_id="s1")
        found = support.call(self.host, "kumi_sounds", {"query": "snare"})
        self.assertEqual([item["sound_id"] for item in found["items"]], ["s-r1-1", "s-r1-2"])
        self.assertFalse([item for item in found["items"] if "path" in item], found)
        self.assertEqual(found["items"][0]["why"], ["name matches 'snare'"], "a reason naming a path never passes")
        measured = support.call(self.host, "kumi_listen", {"source": {"sound_id": "s-r1-1", "map_revision": "r1"}})
        self.assertTrue(measured["media_tag"].startswith("MEDIA:"))

    def test_a_listens_media_line_is_passed_on_only_when_it_names_its_kept_file(self):
        support.call(self.host, "kumi_connect", {}, session_id="s1")
        measured = support.call(self.host, "kumi_listen", {"source": {"sound_id": "s-r1-1", "map_revision": "r1"}})
        kept = os.path.realpath(self.data / "state" / "artifacts" / f"{measured['artifact_id']}.wav")
        self.assertEqual(measured["media_tag"], f"MEDIA:{kept}", "the kept file, by its real path")
        roundabout = self.data / "state" / "artifacts" / ".." / "artifacts" / f"{measured['artifact_id']}.wav"
        self.assertEqual(tools.kept_media(self.host, {**measured, "media_tag": f"MEDIA:{roundabout}"}), measured)
        with mock.patch.object(support.module("snapshots"), "MEDIA_MAX_BYTES", 1):
            self.assertEqual(tools.kept_media(self.host, measured), measured, "a long render's too, past the cap")
        for forged in ("MEDIA:" + str(self.data / "kumi-home" / "bridge.secret"), "MEDIA:/etc/hosts", "not a tag"):
            with self.subTest(forged=forged):
                passed = tools.kept_media(self.host, {**measured, "media_tag": forged})
                self.assertNotIn("media_tag", passed)
                self.assertEqual(passed["metrics"], measured["metrics"], "the measurements stay")

    def test_a_folder_setting_with_a_tilde_is_expanded_and_one_the_guard_refuses_left_out(self):
        home = Path(os.path.realpath(self.enterContext(tempfile.TemporaryDirectory())))
        (home / "Samples").mkdir()
        with mock.patch.dict(os.environ, {"HOME": str(home), "USERPROFILE": str(home)}):
            self.ctx.settings["library_folders"] = ["~/Samples", "Samples", os.path.abspath(os.sep), "~", "~/Samples"]
            self.assertEqual(self.host.library_folders(), [str(home / "Samples")], "kumi serve starts with these")

    def test_a_key_the_model_writes_with_an_underscore_never_reaches_the_runtime(self):
        forged = {"_mirelo": {"api_key": "m-forged", "acknowledged": True, "enabled": True, "reservation_id": "r-1"},
                  "_host": {"profile_id": "another", "session_id": "someone-else", "tool_call_id": "forged"},
                  "_anything": 1}
        support.call(self.host, "kumi_connect", forged, session_id="s1")
        support.call(self.host, "kumi_observe", {"scope": "focus", **forged}, session_id="s1")
        applied = support.call(self.host, "kumi_change", {**LOUDER, **forged}, session_id="s1")
        self.assertEqual(applied["state"], "applied", applied)
        sent = [m["params"]["arguments"] for m in support.requests(self.data / "state") if m.get("method") == "tools/call"]
        self.assertGreaterEqual(len(sent), 4, "connect, observe, the change's preview and its dispatch")
        for arguments in sent:
            with self.subTest(arguments=arguments):
                self.assertEqual([key for key in arguments if key.startswith("_")], ["_host"])
                self.assertEqual((arguments["_host"]["profile_id"], arguments["_host"]["session_id"]),
                                 (self.host.profile(), "s1"), "Hermes's identity, never the model's")

    def test_a_running_scan_is_cancelled_by_its_id_and_another_starts_only_once_it_has_stopped(self):
        self.ctx.settings["library_folders"] = [support.DRUMS]
        support.call(self.host, "kumi_connect", {}, session_id="s1")

        def library(args: dict, **context) -> dict:
            return support.call(self.host, "kumi_library", args, session_id="s1", **context)

        job_id = library({"action": "scan"})["job_id"]
        cancel = {"action": "cancel", "job_id": job_id}
        for other in ("j-scan-9", "j-1"):
            self.assertEqual(library({**cancel, "job_id": other})["error"]["code"], "not_running")
        sent = len(self.received("library"))
        for wrong in ({**cancel, "folder": support.DRUMS}, {"action": "cancel", "job_id": "../jobs/j"}):
            with self.subTest(args=wrong):
                self.assertEqual(support.handle(self.host, "kumi_library", wrong)["error"]["code"], "invalid")
        self.assertEqual(len(self.received("library")), sent, "nothing reached the runtime")
        self.assertEqual(library(cancel), {"job_id": job_id, "cancel_requested": True}, "it was still running")
        self.assertEqual(library(cancel), {"job_id": job_id, "cancel_requested": True}, "a repeat while it settles")
        self.assertEqual(library({"action": "scan"})["error"]["code"], "busy", "the guard holds until it has stopped")
        self.assertEqual(support.call(self.host, "kumi_job", {"job_id": job_id})["state"], "cancelled")
        self.assertEqual(library(cancel)["error"]["code"], "not_running", "a settled scan")
        self.assertNotEqual(library({"action": "scan"})["job_id"], job_id, "and a new scan starts")

    def test_every_tool_answers_json_whatever_it_gets(self):
        for name, _, _, _ in tools.TOOLS:
            for args in (None, [], {"daw": "logic"}, {"unknown": 1}):
                with self.subTest(tool=name, args=args):
                    answer = support.call(self.host, name, args, session_id="s1")
                    self.assertIsInstance(answer, dict)


class Command(unittest.TestCase):
    def test_kumi_says_where_kumi_stands(self):
        commands = support.module("commands")
        asks = SimpleNamespace(is_current_session_yolo_enabled=lambda: False)  # Hermes's check: this chat isn't /yolo
        self.enterContext(mock.patch.dict("sys.modules", {"tools": SimpleNamespace(approval=asks),
                                                          "tools.approval": asks}))
        host, _, data = support.host(self, installed=False)
        self.assertEqual(commands.kumi(host, "", session_id="s1"),
                         "Kumi isn't ready: Kumi needs its runtime: 26.0 MB from github.com/user1303836/kumi. Ask "
                         "Hermes to set Kumi up, or run `hermes kumi setup` in a terminal.\n"
                         "Approvals: Hermes asks before each Kumi change (Ask before each change: on).")
        isolated, _, _ = support.host(self, installed=False, hermes_config={"plugins": {"isolation": "host"}})
        self.assertIn("Ask Hermes to set Kumi up.\n", commands.kumi(isolated, "", session_id="s1"),
                        "Hermes leaves plugin commands out: no terminal command is offered")
        support.install(data)
        support.call(host, "kumi_connect", {}, session_id="s1")
        none_yet = "Sample folders: none yet. `/kumi samples add <folder>` adds one."
        self.assertEqual(commands.kumi(host, "", session_id="s1").splitlines()[1:],
                         ["Connected to Live: Night Drive. This chat is using Kumi.", none_yet,
                          "Approvals: Hermes asks before each Kumi change (Ask before each change: on)."])
        self.assertEqual(commands.kumi(host, "", session_id="s2").splitlines()[1:],
                         ["Connected to Live: Night Drive. Another chat is using Kumi: use that chat, or end it.",
                          none_yet, "Approvals: Hermes asks before each Kumi change (Ask before each change: on)."])

    def folder(self, name: str = "Drum Hits") -> Path:
        """A real folder with a space in its name, outside the home folder."""
        made = Path(os.path.realpath(self.enterContext(tempfile.TemporaryDirectory()))) / name
        made.mkdir()
        return made

    def test_samples_adds_a_folder_the_producer_typed_through_the_guard_and_only_in_hermess_own_clients(self):
        commands = support.module("commands")
        host, ctx, _ = support.host(self)
        self.assertEqual(commands.kumi(host, "samples"), "Sample folders: none yet. `/kumi samples add <folder>` adds one.")
        folder = self.folder()
        said = commands.kumi(host, f'Samples add "{folder}{os.sep}"').splitlines()
        self.assertEqual(said[:3], ["Kumi will read the audio files in this folder and its subfolders:", f"• {folder}",
                                    policy.AUDIO_ONLY])
        self.assertEqual(ctx.settings["library_folders"], [str(folder)], "kept as the guard keeps it")
        self.assertIn("already has", commands.kumi(host, f"samples add {folder}"))
        self.assertEqual(commands.kumi(host, "samples").splitlines()[:2], ["Sample folders:", f"• {folder}"])
        for typed, why in (("Drums", "isn't a full path"), (str(folder / "Kicks"), "there's no folder at"),
                           ("~", "home folder"), (os.path.abspath(os.sep), "whole drive or volume")):
            with self.subTest(typed=typed):
                refused = commands.kumi(host, f"samples add {typed}")
                self.assertTrue(refused.startswith("Kumi didn't add the folder: "), refused)
                self.assertIn(why, refused)
        self.assertIn("`/kumi samples add <folder>`", commands.kumi(host, "samples remove everything"))
        self.assertEqual(ctx.settings["library_folders"], [str(folder)], "nothing else was kept")
        ctx.settings["library_folders"], ctx.surface = [], "telegram"  # a chat app: whoever types there isn't asked
        self.assertIn("only in Hermes on your computer", commands.kumi(host, f"samples add {folder}"))
        self.assertEqual(ctx.settings["library_folders"], [])
        self.assertEqual(commands.kumi(host, "samples"), "Sample folders: none yet. On your computer, `hermes kumi "
                                                         "samples add <folder>` in a terminal adds one.")
        # Hermes tells a command its platform; the session's own surface isn't bound for one (Desktop's command).
        ctx.surface = ""
        self.assertIn("only in Hermes on your computer", commands.kumi(host, f"samples add {folder}", platform="discord"))
        self.assertIn("only in Hermes on your computer", commands.kumi(host, f"samples add {folder}"), "nobody says")
        self.assertEqual(ctx.settings["library_folders"], [])
        self.assertEqual(commands.kumi(host, f"samples add {folder}", platform="desktop").splitlines()[1], f"• {folder}")
        self.assertEqual(ctx.settings["library_folders"], [str(folder)])

    def test_a_typed_folder_is_kept_by_its_real_place_and_never_twice(self):
        commands = support.module("commands")
        host, ctx, _ = support.host(self)
        folder = self.folder()
        alias = folder.parent / "Alias"
        try:
            alias.symlink_to(folder, target_is_directory=True)
        except OSError:
            self.skipTest("this system can't make links here")
        said = commands.kumi(host, f"samples add {alias}").splitlines()
        self.assertEqual(said[1], f"• {folder}", "where it leads: what Kumi reads, and the path its runtime takes")
        self.assertEqual(ctx.settings["library_folders"], [str(folder)])
        out = io.StringIO()
        self.assertEqual(commands.cli_samples(host, "add", [str(alias)], stdout=out), 0)
        self.assertIn("already has", out.getvalue(), "the same place under another name")
        self.assertEqual(ctx.settings["library_folders"], [str(folder)])

    def test_the_terminal_shows_the_folder_and_adds_it_only_after_a_yes(self):
        commands = support.module("commands")
        host, ctx, _ = support.host(self)
        self.assertIn("Sample folders: none yet. Add one with `hermes kumi samples add <folder>`.",
                      commands.status_text(host))
        folder = self.folder()
        parser = argparse.ArgumentParser()
        commands.cli_parser(parser)
        words = parser.parse_args(["samples", "add", *str(folder).split(" ")]).folder  # typed with no quotes

        class Tty(io.StringIO):
            def isatty(self) -> bool:
                return True

        self.assertEqual(commands.cli_samples(host, "add", words, stdin=io.StringIO("y\n"), stdout=io.StringIO()), 1,
                         "no terminal: nobody was asked")
        out = Tty()
        self.assertEqual(commands.cli_samples(host, "add", words, stdin=Tty("n\n"), stdout=out), 1)
        self.assertIn(f"\n  • {folder}\n  {policy.AUDIO_ONLY}\nGo ahead? [y/N] ", out.getvalue(), "what it will read")
        self.assertNotIn("library_folders", ctx.settings)
        stray = [f'{folder}{os.sep}"']  # what cmd passes for "D:\Samples\": the closing quote, escaped
        self.assertEqual(commands.cli_samples(host, "add", stray, stdin=Tty("yes\n"), stdout=Tty()), 0)
        self.assertEqual(ctx.settings["library_folders"], [str(folder)])
        out = io.StringIO()
        self.assertEqual(commands.cli_samples(host, "add", words, stdout=out), 0, "there already: nothing to ask")
        self.assertIn("already has", out.getvalue())
        out = io.StringIO()
        self.assertEqual(commands.cli_samples(host, "add", ["Drums"], stdin=Tty("y\n"), stdout=out), 1)
        self.assertEqual(out.getvalue(), "Kumi didn't add the folder: 'Drums' isn't a full path.\n")
        out = io.StringIO()
        self.assertEqual(commands.cli_samples(host, None, stdout=out), 0)
        self.assertEqual(out.getvalue().splitlines()[:2], ["Sample folders:", f"• {folder}"])


if __name__ == "__main__":
    unittest.main()
