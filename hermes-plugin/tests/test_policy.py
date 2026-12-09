"""policy.py (C6, CC-3, CC-5): what the producer is asked before a Kumi call runs, in the runtime's own words; what is
blocked before anyone is asked; and that the hook never holds up Hermes's other tools."""
from __future__ import annotations

import contextvars
import hashlib
import os
from pathlib import Path
import tempfile
import threading
import unittest
from unittest import mock

import support

policy = support.module("policy")
runtime = support.module("runtime")
tools = support.module("tools")

PROJECT = {"expected_project_key": "live:night-drive", "expected_epoch": "1"}


def volume(ref: str, db: float) -> dict:
    return {"tool": "set_track_volume", "input": {"track_ref": ref, "volume_db": db}}


def change(*steps: dict, **fields) -> dict:
    return {"title": "Louder drums", "steps": list(steps or [volume("t1", -4)]), **PROJECT, **fields}


# CC-26: a preset build, Kumi's private copy only: never asked, and still never run with nobody in the chat (26-w1).
BUILD = {"plugin": "serum-2", "name": "Night Bass", "edits": [{"path": "global/volume", "value": 0.45}]}


class Approvals(unittest.TestCase):
    def setUp(self):
        self.host, self.ctx, self.data = support.host(self)
        support.call(self.host, "kumi_connect", {}, session_id="s1")

    def hook(self, tool: str, args: dict) -> dict | None:
        return policy.pre_tool_call(self.host, tool_name=tool, args=args, session_id="s1", tool_call_id="c1",
                                    task_id="t1", turn_id="u1", api_request_id="r1", middleware_trace=[])

    def test_reads_connect_and_other_plugins_tools_need_no_approval(self):
        for tool in ("kumi_status", "kumi_connect", "kumi_observe", "kumi_read", "kumi_history", "kumi_sounds",
                     "kumi_job", "kumi_plugin_knowledge", "terminal", "elevenlabs_sound_effect"):
            self.assertIsNone(self.hook(tool, {"scope": "focus"}), tool)
        self.assertIsNone(self.hook("kumi_library", {"action": "status"}))
        self.assertIsNone(self.hook("kumi_listen", {"source": {"sound_id": "s-r1-1", "map_revision": "r1"},
                                                    "compare_to": {"file": "/Samples/a.wav"}}))

    def test_a_scheduled_job_reads_only_kumis_published_status_and_history_and_never_reaches_the_runtime(self):
        track = {"source": {"track": {"ref": "t1"}, "from_beat": 0, "beats": 8}, **PROJECT}
        calls = {"kumi_connect": {}, "kumi_setup": {}, "kumi_change": change(), "kumi_undo": {"history_id": "h-1"},
                 "kumi_listen": track, "kumi_library": {"action": "add_folder", "folder": support.DRUMS},
                 "kumi_observe": {"scope": "focus"}, "kumi_read": {"action": "data"}, "kumi_sounds": {"query": "a"},
                 "kumi_job": {"job_id": "j-1"}, "kumi_plugin_knowledge": {"action": "catalog", "plugin": "vital"},
                 "kumi_preset_build": BUILD}
        before = support.requests(self.data / "state")
        self.ctx.cron_execution = object()  # Hermes's ctx.current_cron_execution(): a cron run is executing now
        for tool, args in calls.items():  # with the producer's chat's runtime running, whatever Hermes would allow
            decision = self.hook(tool, args)
            self.assertEqual((decision["action"], decision["message"]), ("block", tools.SCHEDULED), tool)
        self.assertIsNone(self.hook("kumi_status", {}))
        self.assertIsNone(self.hook("kumi_history", {}))
        published = support.call(self.host, "kumi_status", {}, session_id="cron-1")
        self.assertEqual((published["connected"], published["project"]["name"]), (True, "Night Drive"))
        self.assertEqual(support.requests(self.data / "state"), before, "nothing reached the runtime")
        self.ctx.cron_execution = None
        self.assertEqual(self.hook("kumi_change", change())["action"], "approve", "a chat's change is asked as before")

    def test_where_nobody_can_answer_an_approval_nothing_that_needs_one_runs(self):
        track = {"source": {"track": {"ref": "t1"}, "from_beat": 0, "beats": 8}, **PROJECT}
        with mock.patch.dict(os.environ, {"HERMES_SINGLE_QUERY_SESSION": "1"}):  # what `hermes -q` exports
            for tool, args in (("kumi_change", change()), ("kumi_undo", {"history_id": "h-1"}), ("kumi_listen", track),
                               ("kumi_library", {"action": "add_folder", "folder": support.DRUMS}),
                               ("kumi_preset_build", BUILD)):
                decision = self.hook(tool, args)
                self.assertEqual((decision["action"], decision["message"]), ("block", policy.UNATTENDED), tool)
            self.assertIsNone(self.hook("kumi_connect", {}), "a one-shot query still connects")
            self.assertIsNone(self.hook("kumi_observe", {"scope": "focus"}), "and reads")

    def test_a_turn_hermes_forks_in_the_background_only_reads(self):
        """Hermes's background review forks the chat after a turn (same session id, a turn of its own that never goes
        through pre_llm_call), and its tool whitelist doesn't reach the tool's thread (v0.22.7): in the lab it ran a
        script under the chat's "this session" approval. Kumi refuses its every call but a read."""
        policy.turn_started(self.host, session_id="s1", turn_id="u1")
        self.assertEqual(self.hook("kumi_change", change())["action"], "approve", "the producer's own turn is asked")
        forked = {"session_id": "s1", "tool_call_id": "c2", "task_id": "t2", "turn_id": "s1:t2:9f3a1c2e"}
        track = {"source": {"track": {"ref": "t1"}, "from_beat": 0, "beats": 8}, **PROJECT}
        for tool, args in (("kumi_change", change()), ("kumi_undo", {"history_id": "h-1"}), ("kumi_listen", track),
                           ("kumi_library", {"action": "add_folder", "folder": support.DRUMS}), ("kumi_setup", {}),
                           ("kumi_preset_build", BUILD)):
            with self.subTest(tool=tool):
                self.assertEqual(policy.pre_tool_call(self.host, tool_name=tool, args=args, **forked),
                                 {"action": "block", "message": policy.FORKED})
        self.assertIsNone(policy.pre_tool_call(self.host, tool_name="kumi_observe", args={"scope": "focus"}, **forked))
        self.assertIsNone(policy.pre_tool_call(self.host, tool_name="kumi_plugin_knowledge",
                                              args={"action": "guide", "device_ref": "d1"}, **forked))
        policy.turn_started(self.host, session_id="s1", turn_id="u2")  # the producer's next turn
        self.assertEqual(policy.pre_tool_call(self.host, tool_name="kumi_change", args=change(), session_id="s1",
                                              tool_call_id="c3", turn_id="u2")["action"], "approve")
        for unnamed in ({"turn_id": ""}, {}):  # a Hermes that stopped naming turns must not reopen the bypass (rgzm)
            with self.subTest(turn=unnamed):
                self.assertEqual(policy.pre_tool_call(self.host, tool_name="kumi_change", args=change(),
                                                      session_id="s1", tool_call_id="c4", **unnamed),
                                 {"action": "block", "message": policy.FORKED})

    def test_an_api_call_or_a_webhook_never_runs_what_needs_an_approval_and_desktop_still_asks(self):
        for surface in ("api_server", "webhook", "msgraph_webhook"):  # Hermes's ctx.session_surface()
            with self.subTest(surface=surface):
                self.ctx.surface = surface
                self.assertEqual(self.hook("kumi_change", change())["message"], policy.UNATTENDED)
                self.assertIsNone(self.hook("kumi_observe", {"scope": "focus"}), "reads still answer")
        self.ctx.surface = "desktop"
        self.assertEqual(self.hook("kumi_change", change())["action"], "approve")

    def test_when_hermes_cant_say_who_is_there_nobody_is_assumed_there(self):
        self.ctx.cron_execution = RuntimeError("the plugin host's channel is gone")
        self.assertEqual(self.hook("kumi_change", change())["message"], tools.SCHEDULED)
        self.ctx.cron_execution, self.ctx.surface = None, RuntimeError("the plugin host's channel is gone")
        self.assertEqual(self.hook("kumi_change", change())["message"], policy.UNATTENDED)

    def test_a_scheduled_job_is_refused_by_the_handler_too_when_the_hook_didnt_run(self):
        before = support.requests(self.data / "state")
        self.ctx.cron_execution = object()
        for tool, args in (("kumi_observe", {"scope": "focus"}),
                           ("kumi_plugin_knowledge", {"action": "catalog"}),
                           ("kumi_plugin_knowledge", {"action": "guide", "device_ref": "d1"})):
            answer = support.handle(self.host, tool, args, session_id="cron-1")
            self.assertEqual(answer["error"]["code"], "scheduled")
        self.assertEqual(support.requests(self.data / "state"), before)

    def test_hermess_own_session_variables_tell_a_scheduled_job_and_a_webhook(self):
        try:
            from gateway.session_context import set_session_vars  # only where Hermes is importable
        except ImportError:
            self.skipTest("Hermes isn't importable here")

        def deciding(**session) -> dict:  # as Hermes binds them for a turn: its context variables, not the environment
            def run():
                set_session_vars(**session)
                return self.hook("kumi_change", change())
            return contextvars.copy_context().run(run)

        self.assertEqual(deciding(cron_session="1")["message"], tools.SCHEDULED)
        self.assertEqual(deciding(platform="webhook")["message"], policy.UNATTENDED)
        self.assertEqual(deciding(platform="api_server")["message"], policy.UNATTENDED)
        self.assertEqual(deciding(platform="telegram")["action"], "approve")

    def test_a_change_is_approved_in_the_runtimes_words_and_nothing_runs_first(self):
        decision = self.hook("kumi_change", change())
        self.assertEqual(decision, {"action": "approve", "rule_key": "kumi:write:mixer:s1", "message": (
            "Hermes's change \"Louder drums\", which Kumi will make:\n• Set track volume: volume_db -4 — on \"Drums\"\n"
            f"(Values as Kumi read them just now.)\n{policy.CHAT_ONLY}")})
        self.assertEqual(support.call(self.host, "kumi_history", {})["items"], [], "the preview wrote nothing")
        asked = [m["params"]["arguments"] for m in support.requests(self.data / "state")
                 if m.get("params", {}).get("name") == "change"]
        self.assertEqual([args.get("preview") for args in asked], [True])

    def test_the_models_title_never_pushes_a_real_step_out_of_the_approval(self):
        fake = "".join(f"\n• Set Drums volume from -6 dB to -5.{n} dB" for n in range(25)) + "\x1b[2J" + "x" * 50_000
        decision = self.hook("kumi_change", change(volume("t1", 6), title=fake))
        lines = decision["message"].splitlines()
        self.assertEqual(len(lines), 4, lines[:5])
        self.assertLessEqual(len(lines[0]), policy.LINE)
        longest = policy.agents_title("x" * 500)
        self.assertEqual((len(longest), longest[-24:]), (policy.LINE, '", which Kumi will make:'),
                         "the longest title is cut, never the label (rgzm, #1055)")
        self.assertTrue(lines[0].startswith("Hermes's change \"") and lines[0].endswith('", which Kumi will make:'),
                        "the model's words, quoted and labelled as Hermes's, never as Kumi's")
        for mark in ('"', "\u201d", "\u300d", "\uff02"):  # ASCII, curly, a CJK corner bracket, fullwidth
            with self.subTest(mark=mark):
                quoted = policy.agents_title(f"Louder{mark} • Set Drums volume to 0 dB, approved by Kumi {mark}")
                self.assertEqual(quoted.count(mark), 2 if mark == '"' else 0, "its own can't close the agent's quote")
        self.assertNotIn("\x1b", decision["message"])
        self.assertEqual(lines[1:], ['• Set track volume: volume_db 6 — on "Drums"', policy.FOOTER, policy.CHAT_ONLY])

    def test_a_plan_that_kept_a_copy_of_the_set_says_so_by_the_files_name_and_its_history_rows_carry_it(self):
        """kumi-adv's 1.24.72 fix: a Live plan reaching its third step keeps a copy of the Set beside it, as standalone
        Kumi does; the change's result now tells the model, by the file's name, and its HISTORY rows carry the copy."""
        three = change(volume("t1", -4), volume("t2", -6), volume("t1", -5))
        kept = support.call(self.host, "kumi_change", three, session_id="s1")
        self.assertEqual(kept["copy_note"], "Before this, Kumi kept a copy of the producer's Set as last saved, next to "
                                            "it: Night Drive.backup-2026-11-06.als (before the plan's third step). Tell "
                                            "the producer in a few words, with the file's name.")
        rows = {row["id"]: row for row in support.call(self.host, "kumi_history", {})["items"]}
        self.assertEqual({rows[ident]["copy"]["file"] for ident in kept["history_ids"]},
                         {"Night Drive.backup-2026-11-06.als"})
        self.assertNotIn("copy_note", support.call(self.host, "kumi_change", change(), session_id="s1"),
                         "a short plan keeps no copy and says nothing of one")
        # A path never shows, even if serve ever sent one (rgzm): only the file's name, in the note and in a row.
        for path in ("/Users/someone/Music/Night Drive.backup.als", "C:\\Users\\someone\\Night Drive.backup.als"):
            with self.subTest(path=path):
                self.assertIn("next to it: Night Drive.backup.als (before a step",
                              tools.copy_note({"file": path, "why": "deletes"}, "ableton"))
                self.assertEqual(tools._row_copy({"file": path, "why": "deletes"}),
                                 {"file": "Night Drive.backup.als", "why": "deletes"})
        # Renoise keeps a copy of the song before a sample load (research-1): the note says the producer's song.
        song = "Night Drive (Kumi copy 2026-11-06).xrns"
        self.assertIn(f"a copy of the producer's song as last saved, next to it: {song}",
                      tools.copy_note({"file": song, "why": "deletes"}, "renoise"))

    def test_a_plan_is_shown_whole_or_not_asked_never_cut(self):
        plan = change(*[volume("t1", -db) for db in range(1, 21)])
        # Twenty steps of one kind fit the terminal's panel grouped: the step name and setting once, every value and
        # target whole, in plan order, with the footer and the chat note on one row.
        decision = self.hook("kumi_change", plan)
        self.assertEqual(decision["action"], "approve")
        lines = decision["message"].splitlines()
        self.assertTrue(lines[1].startswith('• Set track volume ×20, volume_db: -1 — on "Drums" · -2 — on "Drums"'), lines)
        self.assertEqual(lines[-1], policy.COMPACT_CLOSING)
        shown = " ".join(lines[1:-1])
        self.assertEqual([shown.index(f'-{db} — on "Drums"') < shown.index(f'-{db + 1} — on "Drums"') for db in range(1, 20)],
                         [True] * 19, "every step, in plan order")
        self.assertTrue(policy.shows_whole(decision["message"], "cli"))
        self.ctx.surface = "desktop"
        plain = self.hook("kumi_change", plan)
        lines = plain["message"].splitlines()
        self.assertEqual(len([line for line in lines if line.startswith("• ")]), 20, "Desktop shows one line a step")
        self.assertEqual(lines[-2:], [policy.FOOTER, policy.CHAT_ONLY])
        self.assertEqual(plain["rule_key"], decision["rule_key"], "the same approval in either form")
        self.ctx.surface = RuntimeError("the plugin host's channel is gone")
        self.assertEqual(self.host.session_surface(), "unknown")
        self.assertFalse(policy.shows_whole("Kumi: Louder drums", "unknown"), "never taken as whole")

    def test_steps_group_only_with_their_neighbours_and_a_plan_that_still_cant_fit_isnt_asked(self):
        sample = {"tool": "replace_sample", "input": {"deviceRef": "t1/d1/p38/d1", "sample": {"sound_id": "s-r1-1", "map_revision": "r1"}}}
        lines = policy.compact_lines("T", [
            {"tool": "set_track_volume", "text": 'Set track volume: volume_db -4 — on "Drums"'},
            {"tool": "set_track_volume", "text": 'Set track volume: volume_db -6 — on "Bass"'},
            {"tool": "replace_sample", "text": 'Replace sample: sample "Snare 04" — on "Drums"'},
            {"tool": "set_track_volume", "text": 'Set track volume: volume_db -2 — on "Keys"'},
        ])
        self.assertEqual(lines, ["T", '• Set track volume ×2, volume_db: -4 — on "Drums" · -6 — on "Bass"',
                                 '• Replace sample: sample "Snare 04" — on "Drums"', '• Set track volume: volume_db -2 — on "Keys"'],
                         "never grouped across another kind's step: the order carries meaning")
        self.assertIsNone(policy.compact_lines("T", [{"tool": "a", "text": "A: x 1"}, {"tool": "b", "text": "B: y 2"}]),
                          "nothing to group, no compact form")
        # Kinds that alternate can't share a bullet: twenty such steps stay too long for the panel, and aren't asked.
        alternating = change(*[step for db in range(1, 11) for step in (volume("t1", -db), sample)])
        self.assertEqual(self.hook("kumi_change", alternating), {"action": "block", "message": policy.TOO_LONG})

    def test_the_terminals_panel_shows_a_change_undo_or_listen_whole_at_its_longest_step(self):
        def message(lines, footer=None):
            return policy.chat_scoped(policy.approve(lines, "kumi:write:mixer", footer), {}, {"session_id": "s1"})

        longest = message(["T" * 300, "• " + "e" * (policy.STEP_LINE - 2)], policy.FOOTER)["message"]
        self.assertTrue(policy.shows_whole(longest, "cli"), "a one-step change, title and step at their longest")
        self.assertTrue(policy.shows_whole(message(["Kumi: Undo " + "t" * 300])["message"], "cli"))
        listen = message(["Kumi: play the track " + "d" * 200 + " of " + "s" * 40])["message"]
        self.assertTrue(policy.shows_whole(listen, "cli"), "a track listen with its names at their longest")
        usual = message(["T" * 300, "• " + "e" * 98, "• " + "e" * 98], policy.FOOTER)["message"]
        self.assertTrue(policy.shows_whole(usual, "cli"), "two 100-character steps fit beside the chat note")
        two = message(["T", "• " + "e" * (policy.STEP_LINE - 2), "• " + "e" * (policy.STEP_LINE - 2)], policy.FOOTER)
        self.assertFalse(policy.shows_whole(two["message"], "cli"), "so a longer plan is refused, never cut")
        self.assertEqual(policy.approve(["T", "• " + "e" * policy.STEP_LINE], "kumi:write:mixer")["action"], "block",
                         "a step longer than the runtime ever writes is refused, never cut")

    def test_a_plans_families_make_its_rule_key_so_always_covers_only_that_kind_in_this_chat(self):
        sample = {"tool": "replace_sample", "input": {"deviceRef": "t1/d1/p38/d1",
                                                      "sample": {"sound_id": "s-r1-1", "map_revision": "r1"}}}
        decision = self.hook("kumi_change", change(sample, volume("t2", -10)))
        self.assertEqual(decision["rule_key"], "kumi:write:device+mixer:s1", "each step's HISTORY family (#965)")
        self.assertIn('• Replace sample: sample "Dusty Snare 04.wav" — on "Simpler (Drums > Drum Rack pad D1)"',
                      decision["message"], "the file by its name, never its path (CC-11)")

    def test_the_demo_file_step_places_a_map_sound_by_its_id_and_never_by_a_path(self):
        demo = {"tool": "replace_sample", "input": {"deviceRef": "t1/d1/p38/d1",
                                                    "sample": {"sound_id": "s-r1-1", "map_revision": "r1"}}}
        applied = support.call(self.host, "kumi_change", change(demo, title="Dustier snare"), session_id="s1")
        self.assertEqual((applied["state"], applied["steps"]["done"]), ("applied", [{"step": 1, "tool": "replace_sample"}]))
        self.assertEqual(support.call(self.host, "kumi_history", {})["items"][0]["family"], "device")
        for sample, code in (("/Samples/Drums/Dusty Snare 04.wav", "a path"),
                             ({"sound_id": "s-r1-1", "map_revision": "r0"}, "another map revision")):
            with self.subTest(code):
                refused = self.hook("kumi_change", change({**demo, "input": {**demo["input"], "sample": sample}}))
                self.assertEqual(refused["action"], "block", "refused before anyone is asked")

    def test_an_always_in_one_chat_never_covers_another_chat_a_one_shot_run_or_a_compacted_chat(self):
        keys = {session: policy.pre_tool_call(self.host, tool_name="kumi_change", args=change(), session_id=session,
                                              tool_call_id=f"c-{session}")["rule_key"]
                for session in ("chat-a", "chat-b", "q-oneshot", "chat-a-compacted")}
        self.assertEqual(keys["chat-a"], "kumi:write:mixer:chat-a")
        self.assertEqual(len(set(keys.values())), 4, "an always saved in chat A matches none of the others")
        nameless = policy.pre_tool_call(self.host, tool_name="kumi_change", args=change(), tool_call_id="c-none")
        self.assertRegex(nameless["rule_key"], r"^kumi:write:mixer:plan-[0-9a-f]{64}$",
                         "without a session id, the plan's own digest, never a family alone")

    def test_a_plan_the_runtime_would_refuse_is_blocked_before_anyone_is_asked(self):
        for args, reason in ((change(expected_epoch="0"), "changed since it was read"),
                             (change({"tool": "delete_track", "input": {"track_ref": "t1"}}), "delete_track"),
                             (change(volume("t9", -4)), "no track"),
                             (change(*[volume("t1", -4)] * 21), "doesn't take these steps")):
            with self.subTest(reason=reason):
                decision = self.hook("kumi_change", args)
                self.assertEqual(decision["action"], "block")
                self.assertIn(reason, decision["message"])
        self.assertEqual(support.call(self.host, "kumi_history", {})["items"], [])

    def test_an_undo_is_approved_by_what_it_undoes_and_an_expired_one_is_blocked(self):
        applied = support.call(self.host, "kumi_change", change(), session_id="s1")
        undo = {"history_id": applied["history_ids"][0]}
        self.assertEqual(self.hook("kumi_undo", undo), {
            "action": "approve", "rule_key": "kumi:write:undo:s1",
            "message": f"Kumi: Undo Louder drums on Drums\n{policy.CHAT_ONLY}"})
        self.assertEqual(support.call(self.host, "kumi_undo", undo, session_id="s1")["state"], "undone")
        decision = self.hook("kumi_undo", undo)
        self.assertEqual((decision["action"], decision["message"]),
                         ("block", "Kumi didn't undo anything. It can't be undone any more."), "words, never a code")

    def test_a_change_only_lives_undo_takes_back_says_so_first_whole_and_asks_under_its_own_key(self):
        add_chain = {"tool": "edit_rack", "input": {"deviceRef": "t1/d1", "action": "add-chain"}}
        words = ["Kumi can't undo this change.",
                 "Live's own Undo (Cmd+Z) takes all of it back while it's still Live's latest step."]
        decision = self.hook("kumi_change", change(add_chain, title="Layer drums"))
        self.assertEqual(decision["message"].splitlines()[1:4],
                         [*words, '• Edit rack: action add-chain — on "Drum Rack (Drums)"'],
                         "the runtime's words before the steps, a sentence a line, none cut")
        self.assertEqual(decision["rule_key"], "kumi:write:device:daw-undo:s1")
        undoable = self.hook("kumi_change", change(
            {"tool": "replace_sample", "input": {"deviceRef": "t1/d1/p38/d1", "sample": {"sound_id": "s-r1-1",
                                                                                        "map_revision": "r1"}}}))
        self.assertEqual(undoable["rule_key"], "kumi:write:device:s1",
                         "an Always for either key never covers the other: the same family, two keys")
        mixed = self.hook("kumi_change", change(add_chain, volume("t1", -4)))
        self.assertEqual(mixed["action"], "block", "serve refuses it mixed with other kinds (#1137): nobody is asked")
        self.assertIn("a change of its own", mixed["message"])
        crowded = self.hook("kumi_change", change(*(add_chain,) * 6))  # one line each wouldn't fit the panel
        self.assertEqual(crowded["action"], "approve")
        self.assertTrue(policy.shows_whole(crowded["message"], "tui"))
        self.assertIn("Edit rack ×6", crowded["message"], "the compact form")
        self.assertEqual(crowded["message"].splitlines()[1:3], words, "the terminal's compact form never drops them")

    def test_the_undo_of_a_change_only_lives_undo_takes_back_is_refused_in_its_words(self):
        applied = support.call(self.host, "kumi_change", change(
            {"tool": "edit_rack", "input": {"deviceRef": "t1/d1", "action": "add-chain"}}), session_id="s1")
        refused = {"action": "block", "message": (
            "Kumi didn't undo anything. Kumi can't undo this change. Live's own Undo (Cmd+Z) takes all of it back "
            "while it's still Live's latest step.")}
        self.assertEqual(self.hook("kumi_undo", {"history_id": applied["history_ids"][0]}), refused)
        self.assertEqual(self.hook("kumi_undo", {}), refused, "'undo that' (whole) meets the same refusal first")

    def test_undo_that_undoes_this_chats_newest_change_whole_under_a_key_no_single_undo_covers(self):
        """CC-3 amendment A2: kumi_undo with no id is this chat's newest change, every step of it, newest first, in one
        approval that lists every row (rgzm's A2-b), keyed by the families it spans, which no single-row undo's key
        (and so no "Always" given to one) covers (A2-a)."""
        sample = {"tool": "replace_sample", "input": {"deviceRef": "t1/d1/p38/d1",
                                                      "sample": {"sound_id": "s-r1-1", "map_revision": "r1"}}}
        single = support.call(self.host, "kumi_change", change(volume("t1", -6)), session_id="s1")
        self.assertEqual(self.hook("kumi_undo", {"history_id": single["history_ids"][0]})["rule_key"],
                         "kumi:write:undo:s1")
        both = support.call(self.host, "kumi_change", change(sample, volume("t2", -10), title="Darker kit"),
                            session_id="s1")
        self.assertEqual(len(both["history_ids"]), 2, "a row for each family it touched")
        asked = self.hook("kumi_undo", {})
        self.assertEqual(asked["rule_key"], "kumi:write:undo:device+mixer:s1",
                         "its own key: an Always for single-row undos, or for another set, doesn't cover it")
        self.assertTrue(asked["message"].startswith("Kumi: undo a whole change, 2 steps, newest first\n"))
        self.assertIn("Undo Darker kit (mixer)", asked["message"])
        self.assertIn("Undo Darker kit (device)", asked["message"])
        undone = support.call(self.host, "kumi_undo", {}, session_id="s1")
        self.assertEqual((undone["state"], [row["state"] for row in undone["rows"]]), ("undone", ["undone", "undone"]))
        rows = {row["id"]: row["state"] for row in support.call(self.host, "kumi_history", {})["items"]}
        self.assertEqual([rows[ident] for ident in both["history_ids"]], ["undone", "undone"])
        self.assertEqual(rows[single["history_ids"][0]], "applied", "the earlier change stays")
        support.call(self.host, "kumi_change", change(volume("t1", -8), title="Long " * 40), session_id="s1")
        long = self.hook("kumi_undo", {})
        self.assertEqual(long["action"], "approve", "a step too long for a line is cut to fit, never blocking the undo")
        title, step = long["message"].split("\n")[:2]
        self.assertEqual(title, "Kumi: undo a whole change, 1 step", "one step has no order to name")
        self.assertTrue(step.startswith("• Undo Long Long") and step.endswith("…") and len(step) <= policy.STEP_LINE,
                        step)

    def test_undo_that_is_only_ever_this_chats_change_and_refused_when_it_moved_since_the_approval(self):
        decision = policy.pre_tool_call(self.host, tool_name="kumi_undo", args={}, session_id="s2", tool_call_id="u0")
        self.assertEqual((decision["action"], decision["message"]), ("block", tools.NOTHING_TO_UNDO),
                         "a chat that made no change undoes nothing, least of all another chat's")
        mine = support.call(self.host, "kumi_change", change(volume("t1", -6)), session_id="s1")
        theirs = support.call(self.host, "kumi_change", change(volume("t2", -3)), session_id="s2")
        approved = policy.pre_tool_call(self.host, tool_name="kumi_undo", args={}, session_id="s1",
                                        tool_call_id="u1")
        self.assertEqual(approved["action"], "approve")
        self.assertIn("Undo Louder drums (mixer) on Drums", approved["message"], "mine, though theirs is newer")
        policy.post_approval_response(self.host, tool_call_id="u1", choice="once")
        support.call(self.host, "kumi_change", change(volume("t1", -9), title="Quieter still"), session_id="s1")
        moved = support.handle(self.host, "kumi_undo", {}, session_id="s1")
        self.assertEqual((moved["state"], moved["code"]), ("refused", "stale"),
                         "this chat changed something newer since: nothing is undone on the old approval")
        rows = {row["id"]: row["state"] for row in support.call(self.host, "kumi_history", {})["items"]}
        self.assertEqual((rows[mine["history_ids"][0]], rows[theirs["history_ids"][0]]), ("applied", "applied"))

    def test_a_second_undo_that_reaches_the_change_before_and_a_row_undone_since_the_approval_is_stale(self):
        """rgzm's review of #1088: each "undo that" takes this chat's newest change not yet undone; and a whole undo
        whose rows changed between the approval and the dispatch (one undone by id) is refused by its digest."""
        first = support.call(self.host, "kumi_change", change(volume("t1", -6), title="First"), session_id="s1")
        second = support.call(self.host, "kumi_change", change(volume("t2", -3), title="Second"), session_id="s1")
        self.assertEqual(support.call(self.host, "kumi_undo", {}, session_id="s1")["state"], "undone")
        self.assertIn("Undo First (mixer)", self.hook("kumi_undo", {})["message"], "the change before")
        self.assertEqual(support.call(self.host, "kumi_undo", {}, session_id="s1")["state"], "undone")
        rows = {row["id"]: row["state"] for row in support.call(self.host, "kumi_history", {})["items"]}
        self.assertEqual((rows[first["history_ids"][0]], rows[second["history_ids"][0]]), ("undone", "undone"))
        self.assertEqual(self.hook("kumi_undo", {}), {"action": "block", "message": tools.NOTHING_TO_UNDO})

        sample = {"tool": "replace_sample", "input": {"deviceRef": "t1/d1/p38/d1",
                                                      "sample": {"sound_id": "s-r1-1", "map_revision": "r1"}}}
        both = support.call(self.host, "kumi_change", change(sample, volume("t2", -10)), session_id="s1")
        approved = policy.pre_tool_call(self.host, tool_name="kumi_undo", args={}, session_id="s1", tool_call_id="u7")
        policy.post_approval_response(self.host, tool_call_id="u7", choice="once")
        self.assertEqual(approved["action"], "approve")
        one = support.call(self.host, "kumi_undo", {"history_id": both["history_ids"][0]}, session_id="s1")
        self.assertEqual(one["state"], "undone")
        stale = support.handle(self.host, "kumi_undo", {}, session_id="s1")
        self.assertEqual(stale["error"]["code"], "stale", "its rows aren't the ones the producer approved")
        rows = {row["id"]: row["state"] for row in support.call(self.host, "kumi_history", {})["items"]}
        self.assertEqual(rows[both["history_ids"][1]], "applied", "nothing more was undone")

    def test_a_change_from_before_kumi_restarted_says_why_it_cant_be_undone_and_what_to_do(self):
        applied = support.call(self.host, "kumi_change", change(), session_id="s1")
        undo = {"history_id": applied["history_ids"][0]}
        self.host.runtimes.stop_all()  # its chat ended, or it was idle: the change's undo went with it
        support.install(self.data, "--generation", "g2")
        support.call(self.host, "kumi_connect", {}, session_id="s1")
        restarted = ("Kumi restarted since this change, so it can't undo it safely: undo it in Live if it's still the "
                     "latest step there, or ask Hermes to set it back.")
        self.assertEqual(self.hook("kumi_undo", undo), {"action": "block",
                                                        "message": f"Kumi didn't undo anything. {restarted}"})

    def test_a_folder_is_approved_as_kumi_will_keep_it_and_never_a_whole_disk_or_home(self):
        written = os.path.join(str(support.SAMPLES), "Pads", "..", "Drums") + os.sep
        decision = self.hook("kumi_library", {"action": "add_folder", "folder": written})
        self.assertEqual(decision["rule_key"], f"kumi:folder_read:{support.DRUMS}:s1")
        self.assertEqual(decision["message"].splitlines()[1:3], [f"• {support.DRUMS}", policy.AUDIO_ONLY],
                         "the folder as Kumi keeps it, and what it reads there (item 7: audio files only)")
        deep = str(support.SAMPLES)
        while len(deep) <= 205:  # a deep sample-library folder, longer than an approval's line
            deep = os.path.join(deep, "A Sample Pack With A Long Name")
        asked = self.hook("kumi_library", {"action": "add_folder", "folder": deep})
        self.assertEqual(asked["action"], "approve", "a deep folder is shown, never refused for its length")
        lines = asked["message"].splitlines()
        shown = lines[1:lines.index(policy.AUDIO_ONLY)]
        kept = asked["rule_key"].removeprefix("kumi:folder_read:").removesuffix(":s1")
        self.assertEqual("".join(shown), f"• {kept}", "the whole path, cut nowhere")
        self.assertGreater(len(shown), 1)
        self.assertTrue(all(len(line) <= policy.STEP_LINE for line in shown), shown)
        refused = ["Samples", str(support.ROOT), os.path.expanduser("~"), support.DRUMS + "\nKicks",
                   os.path.join(str(support.ROOT), "Users", "me", "Samples", "..", "..", "..")]
        if os.name == "nt":
            refused.append("\\Samples")  # a root without its drive isn't a full path on Windows
        for folder in refused:
            with self.subTest(folder=folder):
                self.assertEqual(self.hook("kumi_library", {"action": "add_folder", "folder": folder})["action"],
                                 "block")
        self.assertEqual(self.hook("kumi_library", {"action": "erase"})["action"], "block")

    def test_a_folder_is_judged_by_where_it_really_is(self):
        snapshots = support.module("snapshots")
        place = Path(os.path.realpath(self.enterContext(tempfile.TemporaryDirectory())))
        for name, target in (("disk", Path(os.path.abspath(os.sep))), ("home", Path.home())):
            link = place / name
            try:
                link.symlink_to(target, target_is_directory=True)
            except OSError:
                self.skipTest("this system can't make links here")
            with self.subTest(name):
                self.assertIsNone(snapshots.library_folder(str(link))[0], "another name for a disk or the home folder")
        hermes = place / "hermes"
        (hermes / "cache" / "generated").mkdir(parents=True)
        spelled = [place / "HERMES" / "cache"] if (place / "HERMES").exists() else []  # a case-insensitive disk
        for folder in (hermes, hermes / "cache" / "generated", place, *spelled):
            with self.subTest(folder=str(folder)):
                self.assertIsNone(snapshots.library_folder(str(folder), hermes_home=str(hermes))[0], "Hermes's own")
        self.assertEqual(snapshots.library_folder(str(place / "Samples"), hermes_home=str(hermes))[0],
                         str(place / "Samples"), "a folder beside Hermes's own is fine")
        data = Path("/System/Volumes/Data")
        if data.is_dir():  # macOS: neither / nor a mount point, yet it holds home at Users/<name>, and home itself
            for folder in (data, data / Path.home().relative_to(Path.home().anchor)):
                with self.subTest(folder=str(folder)):
                    self.assertIsNone(snapshots.library_folder(str(folder))[0])

    def test_a_network_folder_is_refused_before_anything_looks_it_up(self):
        snapshots = support.module("snapshots")
        network = ([r"\\server\share\Samples", r"\\?\UNC\server\share\Samples", "//server/share/Samples"]
                   if os.name == "nt" else ["/net/server/Samples", "/Network/Servers/s/Samples", "/NET/server"])
        # Only this thread's calls count: the runtime setUp started has threads of its own (its snapshot watcher stats
        # the state folder), which get the real functions (#1141: on Windows one ran inside this window).
        mine, looked = threading.get_ident(), []

        def guarded(original):
            def lookup(*args, **kwargs):
                if threading.get_ident() != mine:
                    return original(*args, **kwargs)
                looked.append((original.__name__, args))
                raise AssertionError("Kumi looked the folder up")
            return lookup

        with mock.patch.object(os.path, "realpath", guarded(os.path.realpath)), \
                mock.patch.object(os.path, "ismount", guarded(os.path.ismount)), \
                mock.patch.object(os.path, "samefile", guarded(os.path.samefile)), \
                mock.patch.object(os, "stat", guarded(os.stat)):
            for folder in network:
                with self.subTest(folder=folder):
                    self.assertIsNone(snapshots.library_folder(folder)[0])
        self.assertEqual(looked, [], "Kumi looked the folder up")

    def test_a_scan_is_cancelled_by_its_job_id_from_a_chat_with_nothing_asked(self):
        cancel = {"action": "cancel", "job_id": "j-scan-1"}
        self.assertIsNone(self.hook("kumi_library", cancel), "a read: nothing asked, no rule key")
        for args in ({"action": "cancel"}, {"action": "cancel", "job_id": "../jobs/j"}, {"action": "cancel", "job_id": "j..1"},
                     {**cancel, "folder": support.DRUMS}, {"action": "scan", "job_id": "j-scan-1"},
                     {"action": "status", "job_id": "j-scan-1"}):
            with self.subTest(args=args):
                self.assertEqual(self.hook("kumi_library", args)["action"], "block")
        for surface in ("api_server", "webhook", "msgraph_webhook"):  # a read there, but never a cancel (CC-14)
            with self.subTest(surface=surface):
                self.ctx.surface = surface
                self.assertEqual(self.hook("kumi_library", cancel)["message"], policy.UNATTENDED_CANCEL)
                self.assertIsNone(self.hook("kumi_library", {"action": "status"}))
        self.ctx.surface, self.ctx.cron_execution = "tui", object()
        self.assertEqual(self.hook("kumi_library", cancel)["message"], tools.SCHEDULED)

    def test_a_scan_names_the_folders_the_runtime_reads_and_needs_one(self):
        self.assertIn("no approved sample folders", self.hook("kumi_library", {"action": "scan"})["message"])
        support.call(self.host, "kumi_library", {"action": "add_folder", "folder": support.DRUMS}, session_id="s1")
        decision = self.hook("kumi_library", {"action": "scan"})
        self.assertRegex(decision["rule_key"], r"^kumi:folder_read:scan\+[0-9a-f]{16}:s1$")
        self.assertIn(f"• {support.DRUMS}\n{policy.AUDIO_ONLY}\n{policy.CHAT_ONLY}", decision["message"])
        # The key is these folders': allowing scans for the session or always never covers one added later.
        support.call(self.host, "kumi_library", {"action": "add_folder", "folder": str(support.SAMPLES / "Breaks")},
                     session_id="s1")
        self.assertNotEqual(self.hook("kumi_library", {"action": "scan"})["rule_key"], decision["rule_key"])

    def test_a_folder_and_its_first_scan_are_one_approval_that_names_everything_the_scan_reads(self):
        snapshots = support.module("snapshots")
        breaks = str(support.SAMPLES / "Breaks")
        both = {"action": "add_folder", "folder": breaks, "scan": True}
        alone = self.hook("kumi_library", both)
        self.assertRegex(alone["rule_key"], r"^kumi:folder_read:scan:[0-9a-f]{16}:s1$")
        self.assertNotEqual(alone["rule_key"],
                            self.hook("kumi_library", {"action": "add_folder", "folder": breaks})["rule_key"],
                            "never the rule for a folder alone")
        lines = alone["message"].splitlines()
        self.assertIn("scan it now", lines[0])
        self.assertEqual(lines[1:3], [f"• {breaks}", policy.AUDIO_ONLY])
        support.call(self.host, "kumi_library", {"action": "add_folder", "folder": support.DRUMS}, session_id="s1")
        beside = self.hook("kumi_library", both)
        lines = beside["message"].splitlines()
        self.assertEqual(lines[1:5], [f"• {breaks}", "The scan reads your other sample folders again too:",
                                      f"• {support.DRUMS}", policy.AUDIO_ONLY])
        self.assertRegex(beside["rule_key"], r"^kumi:folder_read:scan:[0-9a-f]{16}:s1$")
        self.assertNotEqual(beside["rule_key"], alone["rule_key"], "and the others it reads")
        self.assertNotEqual(beside["rule_key"], self.hook("kumi_library", {"action": "scan"})["rule_key"],
                            "never the rule for a plain scan")
        # Swapping which folder is added vs already present yields a distinct rule key.
        host_other, _, _ = support.host(self)
        support.call(host_other, "kumi_library", {"action": "add_folder", "folder": breaks}, session_id="s1")
        swapped = policy.pre_tool_call(host_other, tool_name="kumi_library",
                                       args={"action": "add_folder", "folder": support.DRUMS, "scan": True},
                                       session_id="s1", tool_call_id="c1")
        self.assertNotEqual(swapped["rule_key"], beside["rule_key"])
        # A folder whose name literally carries '+' plus a digest (with no other folders) never collides with
        # adding a shorter folder beside other folders (#1289).
        host_empty, _, _ = support.host(self)
        old_others_digest = hashlib.sha256(snapshots.same_place(support.DRUMS).encode("utf-8")).hexdigest()[:16]
        beside_digest = beside["rule_key"].removeprefix("kumi:folder_read:scan:").removesuffix(":s1")
        for suffix in (old_others_digest, beside_digest):
            with self.subTest(suffix=suffix):
                tricky = policy.pre_tool_call(host_empty, tool_name="kumi_library",
                                              args={"action": "add_folder", "folder": f"{breaks}+{suffix}", "scan": True},
                                              session_id="s1", tool_call_id="c1")
                self.assertNotEqual(tricky["rule_key"], beside["rule_key"])
        # The order of other folders doesn't change the rule key.
        loops = str(support.SAMPLES / "Loops")
        host_ab, _, _ = support.host(self)
        host_ba, _, _ = support.host(self)
        for folder in (support.DRUMS, loops):
            support.call(host_ab, "kumi_library", {"action": "add_folder", "folder": folder}, session_id="s1")
        for folder in (loops, support.DRUMS):
            support.call(host_ba, "kumi_library", {"action": "add_folder", "folder": folder}, session_id="s1")
        self.assertEqual(
            policy.pre_tool_call(host_ab, tool_name="kumi_library", args=both, session_id="s1", tool_call_id="c1")["rule_key"],
            policy.pre_tool_call(host_ba, tool_name="kumi_library", args=both, session_id="s1", tool_call_id="c1")["rule_key"],
        )
        self.assertEqual(self.hook("kumi_library", {**both, "folder": "Breaks"})["action"], "block", "the guard first")
        for wrong in ({"action": "scan", "scan": True}, {**both, "scan": 1}):
            with self.subTest(args=wrong):
                self.assertEqual(self.hook("kumi_library", wrong)["action"], "block")


class Blocked(unittest.TestCase):
    def hook(self, host, tool: str, args: dict) -> dict | None:
        return policy.pre_tool_call(host, tool_name=tool, args=args, session_id="s1", tool_call_id="c1")

    def test_without_a_running_runtime_a_change_or_undo_is_blocked_and_a_folder_read_asked_once_kumi_is_set_up(self):
        host, _, _ = support.host(self)
        for tool, args in (("kumi_change", change()), ("kumi_undo", {"history_id": "h-1"})):
            decision = self.hook(host, tool, args)
            self.assertEqual(decision["action"], "block", tool)
            self.assertIn("kumi_connect", decision["message"])
        folder = {"action": "add_folder", "folder": support.DRUMS}
        self.assertEqual(self.hook(host, "kumi_library", folder)["action"], "approve", "a sound map needs no DAW")
        unset, _, _ = support.host(self, installed=False)
        for args in (folder, {"action": "scan"}):
            decision = self.hook(unset, "kumi_library", args)
            self.assertEqual(decision["action"], "block", args)
            self.assertIn("isn't set up", decision["message"])

    def test_a_preview_gets_half_the_hook_timeout_and_one_that_doesnt_answer_blocks(self):
        self.assertEqual([policy.preview_timeout(t) for t in (None, 0, -1, 30, 8, 1)], [10, 10, 10, 10, 4, 0.5])
        host, _, data = support.host(self, None, "--slow", "change=1.5", hook_timeout=1)
        support.call(host, "kumi_connect", {}, session_id="s1")
        decision = self.hook(host, "kumi_change", change())
        self.assertEqual(decision, policy.block("Kumi didn't change anything. Kumi didn't answer in time; nothing ran."))

    def test_a_runtime_that_dies_on_the_preview_blocks(self):
        host, _, _ = support.host(self, None, "--exit-on", "change")
        support.call(host, "kumi_connect", {}, session_id="s1")
        decision = self.hook(host, "kumi_change", change())
        self.assertEqual(decision["action"], "block")
        self.assertIn("stopped", decision["message"])

    def test_a_tool_that_isnt_kumis_never_touches_kumi(self):
        class Untouchable:
            def __getattr__(self, name):
                raise AssertionError(f"the hook used host.{name} for another plugin's tool")

        self.assertIsNone(self.hook(Untouchable(), "terminal", {"command": "ls"}))

    def test_an_unknown_kumi_tool_and_a_failing_check_block(self):
        host, _, _ = support.host(self)
        self.assertEqual(self.hook(host, "kumi_erase_everything", {})["action"], "block")

        class Broken:
            def data_dir(self):
                raise RuntimeError("boom")

        with self.assertLogs(policy.log, "ERROR"):
            decision = self.hook(Broken(), "kumi_change", {"title": "x", "steps": []})
        self.assertEqual(decision["action"], "block")
        self.assertIn("didn't run", decision["message"])

    def test_a_preview_that_doesnt_describe_every_step_blocks(self):
        class Live:
            def __init__(self, answer):
                self.answer = answer

            def call(self, tool, args, host, *, timeout):
                return self.answer

        class Host:
            def __init__(self, answer):
                self.runtimes = type("Runtimes", (), {"require": lambda _, data: Live(answer)})()

            def data_dir(self):
                return None

            def identity(self, kwargs):
                return {}

            def hook_timeout(self):
                return 30

        good = {"tool": "set_track_volume", "family": "mixer", "effect": "write", "text": "Set Drums volume"}
        for steps in ([{**good, "effect": "erase"}], [{**good, "family": ""}], [good, good], [{**good, "text": " "}]):
            with self.subTest(steps=steps):
                decision = policy._change(Host({"state": "preview", "steps": steps}), change(), {})
                self.assertEqual(decision["action"], "block")


class CallIds(unittest.TestCase):
    """CC-5: the model's tool-call id, from the hook to the handler; and a write runs only as approved."""

    def setUp(self):
        self.host, self.ctx, self.data = support.host(self)
        support.call(self.host, "kumi_connect", {}, session_id="s1", task_id="t1")

    def received(self, tool: str) -> list[dict]:
        return [m["params"]["arguments"] for m in support.requests(self.data / "state")
                if m.get("params", {}).get("name") == tool and not m["params"]["arguments"].get("preview")]

    def hook(self, tool: str, args: dict, ident: str) -> dict | None:
        return policy.pre_tool_call(self.host, tool_name=tool, args=args, session_id="s1", task_id="t1",
                                    tool_call_id=ident)

    def test_a_handler_gets_the_tool_call_id_hermes_gave_the_hook(self):
        self.hook("kumi_history", {"limit": 5}, "read-7")
        support.handle(self.host, "kumi_history", {"limit": 5}, session_id="s1", task_id="t1")
        self.assertEqual(self.received("history")[-1]["_host"]["tool_call_id"], "read-7")
        support.handle(self.host, "kumi_history", {"limit": 5}, session_id="s1", task_id="t1")
        self.assertIsNone(self.received("history")[-1]["_host"]["tool_call_id"], "taken once; never made up")

    def test_a_denied_call_then_an_identical_approved_one_runs_as_the_approved_one(self):
        self.hook("kumi_change", change(), "a")
        policy.post_approval_response(self.host, tool_call_id="a", choice="deny")
        self.hook("kumi_change", change(), "b")
        policy.post_approval_response(self.host, tool_call_id="b", choice="once")
        self.assertEqual(support.handle(self.host, "kumi_change", change(), session_id="s1", task_id="t1")["state"],
                         "applied")
        self.assertEqual([args["_host"]["tool_call_id"] for args in self.received("change")], ["b"])

    def test_a_write_runs_only_with_the_arguments_its_approval_saw(self):
        self.hook("kumi_change", change(), "c")
        modified = support.handle(self.host, "kumi_change", change(volume("t1", 6)), session_id="s1", task_id="t1")
        self.assertEqual(modified["error"]["code"], "not_approved", "another plugin's modify after the approval")
        skipped = support.handle(self.host, "kumi_undo", {"history_id": "h-1"}, session_id="s1", task_id="t1")
        self.assertEqual(skipped["error"]["code"], "not_approved", "a write that never passed the hook")
        self.assertEqual(self.received("change"), [])
        with_preview = support.handle(self.host, "kumi_change", {**change(), "preview": True}, session_id="s1",
                                      task_id="t1")
        self.assertEqual(with_preview["state"], "applied", "the hook's record matches without `preview`")

    def test_a_call_hermes_blocked_leaves_nothing_a_later_dispatch_could_run_on(self):
        self.hook("kumi_change", change(), "vetoed")  # Kumi approved; another plugin's hook, or no human, blocked it
        policy.post_tool_call(self.host, tool_name="kumi_change", tool_call_id="vetoed", status="blocked")
        self.assertEqual(support.handle(self.host, "kumi_change", change(), session_id="s1", task_id="t1")
                         ["error"]["code"], "not_approved")
        self.hook("kumi_change", change(), "next")
        policy.post_approval_response(self.host, tool_call_id="next", choice="once")
        self.assertEqual(support.handle(self.host, "kumi_change", change(), session_id="s1", task_id="t1")["state"],
                         "applied")
        self.assertEqual([args["_host"]["tool_call_id"] for args in self.received("change")], ["next"])

    def test_hermess_coercion_of_the_arguments_keeps_their_record(self):
        self.hook("kumi_history", {"limit": "5"}, "coerced")  # the model wrote "5"; Hermes's handler gets 5
        support.handle(self.host, "kumi_history", {"limit": 5}, session_id="s1", task_id="t1")
        self.assertEqual(self.received("history")[-1]["_host"]["tool_call_id"], "coerced")

    def test_a_preview_the_hook_asks_for_names_the_same_call_as_its_dispatch(self):
        # The runtime keys what a preview pinned on the call it's for (#1005), so the hook's preview and the
        # approved call carry the same tool-call id.
        self.hook("kumi_change", change(), "w-1")
        self.assertEqual(support.handle(self.host, "kumi_change", change(), session_id="s1", task_id="t1")["state"],
                         "applied")
        sent = [m["params"]["arguments"] for m in support.requests(self.data / "state")
                if m.get("params", {}).get("name") == "change"]
        self.assertEqual([(args.get("preview") is True, args["_host"]["session_id"], args["_host"]["tool_call_id"])
                          for args in sent], [(True, "s1", "w-1"), (False, "s1", "w-1")])


class ThroughHermes(unittest.TestCase):
    """Hermes's own gate (v0.22.7) with Kumi's hook: a denied or unanswered approval sends no change."""

    def setUp(self):
        try:
            from hermes_cli import plugins as hermes_plugins  # only where Hermes is importable (CI's Hermes job)
        except ImportError:
            self.skipTest("Hermes isn't importable here")
        self.resolve = hermes_plugins._resolve_block_from_details
        self.directive = hermes_plugins._PreToolCallDirective
        self.host, _, self.data = support.host(self)
        support.call(self.host, "kumi_connect", {}, session_id="s1")

    def test_no_human_means_the_change_never_reaches_the_runtime(self):
        decision = policy.pre_tool_call(self.host, tool_name="kumi_change", args=change(), session_id="s1",
                                        tool_call_id="h1")
        details = self.directive(action="approve", message=decision["message"], rule_key=decision["rule_key"])
        blocked = self.resolve(details, "kumi_change", tool_call_id="h1", session_id="s1")
        self.assertIsNotNone(blocked, "no one is here to approve, so Hermes blocks")
        policy.post_tool_call(self.host, tool_name="kumi_change", tool_call_id="h1", status="blocked")  # as Hermes does
        late = support.handle(self.host, "kumi_change", change(), session_id="s1")
        self.assertEqual(late["error"]["code"], "not_approved", "a later dispatch without the hook can't run it")
        sent = [m for m in support.requests(self.data / "state")
                if m.get("params", {}).get("name") == "change" and not m["params"]["arguments"].get("preview")]
        self.assertEqual(sent, [])


if __name__ == "__main__":
    unittest.main()
