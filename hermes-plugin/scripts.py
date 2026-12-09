"""CC-19: scripts in the DAW (Live's Python, REAPER's and Renoise's Lua), trusted by the chat's provenance.

A script is code with the DAW's access to the computer, so the approval is the boundary: every script is asked, with its
code, under its code's SHA-256 in every chat (the catalog's review). What the chat has read decides the rest:
- A chat is **clean** from its first turn until untrusted outside content enters it (19a, r2): any tool result that
  isn't Kumi's own or one of Hermes's local file-writing, to-do, question and skill tools. That includes the web, the
  browser, video, MCP, delegated subagents, memory, past sessions, every other plugin's output, Hermes's terminal and
  code tools, which can fetch anything (its youtube-content skill gets transcripts through the terminal), and the files
  Hermes reads, which may have been downloaded: fail closed (rgzm's answer to the lead's open question).
- Once **tainted**, a chat stays tainted (19c). The record is kept in the plugin's data (r1), so a restart doesn't
  clean a chat. A chat Kumi first sees after its first turn (resumed after a restart or an upgrade, or after
  compaction) has no record and counts as tainted. So does a messaging chat (Discord, Slack, Telegram…), and a surface
  Hermes can't name.
- A **delegated subagent** never runs a script: its task is the model's words, not the producer's.

Each script's approval asks under `kumi:script:<sha256 of the code>`, whatever the chat has read, as a device's asks
under its spec's: "Allow this session" covers only that same code in this chat, "Always" only that same code in any
chat (Hermes keeps it in its allowlist), and any other script is asked. What the chat has read decides the approval's
line saying why each script is asked, the refusal under Hermes's YOLO or `approvals.mode: off` (a clean chat's scripts
run there, as the owner uses Kumi, and a tainted chat's are refused, since nobody reviews them), and that a messaging
chat counts as tainted.

The code is saved before anyone is asked, to `<plugin data>/state/scripts/<sha256>.py|.lua` (0600, never
overwritten), where the approval names it and Desktop's pane reads it (agent-i's route re-hashes it). A Max for Live
device's canonical spec is kept the same way, as `<sha256>.device.json` (CC-22, `devices.py`).
"""
from __future__ import annotations

import contextlib
import errno
import hashlib
import json
import logging
import os
from pathlib import Path
import tempfile
import threading
import time
from typing import Any, Iterator

log = logging.getLogger(__name__)

# CC-19 r4/r8: one cap everywhere (serve's preview refuses past it too).
MOST_LINES = 400
MOST_BYTES = 32 * 1024
# A device's saved file is its canonical spec (CC-22's 22-r3), named by that spec's SHA-256 like a script's code.
LANGUAGES = {"python": ".py", "lua": ".lua", "device": ".device.json"}
LANGUAGE_NAMES = {"python": "Python", "lua": "Lua"}
# What each DAW runs: Live, Python in its Remote Script; REAPER and Renoise, Lua.
DAW_LANGUAGE = {"ableton": "python", "reaper": "lua", "renoise": "lua"}

# 19e, word for word: the approval, Desktop's pane (through `script.pending`) and the docs all say it this way.
WARNING = "Runs with the DAW's access to your computer. Kumi can't undo it; the DAW's own Undo may."

# Hermes's tools whose results bring nothing from outside this computer (r2): its tools that write files, its to-do list,
# the producer's own answers (`clarify`) and the skills installed here (Kumi's included). Every other tool taints, its
# terminal and code tools, the files it reads (`read_file`, `search_files`: a file may have been downloaded) and a new
# tool included, until it's listed here.
LOCAL_TOOLS = frozenset({"write_file", "patch", "todo_list", "clarify", "skills_list", "skill_view", "skill_manage"})
# Hermes's chat surfaces where the producer is at this computer: the terminal, Desktop, and an editor (ACP). Anything
# else (a messaging app, or a surface Hermes can't name) is a messaging chat here: tainted, and refused unless
# `scripts_in_messaging` is on.
LOCAL_SURFACES = frozenset({"cli", "tui", "desktop", "acp"})

CLEAN, TAINTED, SUBAGENT = "clean", "tainted", "subagent"
_RANK = {CLEAN: 0, TAINTED: 1, SUBAGENT: 2}
NO_RECORD = "Kumi didn't see this chat start"
UNNAMED = "Hermes didn't name this chat"
MESSAGING = "it's a messaging chat"
UNREADABLE = "Kumi couldn't read its record of this chat"
KEPT = 4000  # sessions remembered; the oldest go first, and a forgotten chat counts as tainted (fail-closed)
LOCK_WAIT_S = 2.0
_LOCK_POLL_S = 0.02
_LOCK_CONTENDED = frozenset({
    errno.EACCES, errno.EAGAIN, errno.EDEADLK, errno.EINTR,
    getattr(errno, "EWOULDBLOCK", errno.EAGAIN),
    getattr(errno, "EDEADLOCK", errno.EDEADLK),
})
_UNLOADED = object()
# In the plugin's data: the record of which chats read outside content (outside `state/`, whose top-level JSON files are
# the runtime's snapshots), and the code each approval names, which Desktop's pane reads.
TRUST_FILE = "script-trust.json"
CODE_FOLDER = ("state", "scripts")


def asked_because(why: str) -> str:
    """The approval's line saying that this chat read outside content, or counts as if it had (r5): there, a script or
    a device never runs while Hermes's approvals are off."""
    if why == MESSAGING:
        return "This is a messaging chat."
    if why in (NO_RECORD, UNNAMED, UNREADABLE):
        return f"{why}, so it counts as having read outside content."
    return f"This chat read outside content ({why})."


def refused_because(why: str) -> str:
    """Why a chat counts as having read outside content, inside a refusal's parentheses."""
    return why if why in (MESSAGING, NO_RECORD, UNNAMED, UNREADABLE) else f"it read outside content: {why}"


def sha256(code: str) -> str:
    return hashlib.sha256(code.encode("utf-8")).hexdigest()


def lines_of(code: str) -> int:
    """The script's lines as serve counts them: a final newline doesn't start another."""
    return len(code[:-1].split("\n")) if code.endswith("\n") else len(code.split("\n"))


def taints(tool: str) -> str | None:
    """Why a finished call of `tool` brings outside content into the chat, or None when it doesn't (r2)."""
    if not isinstance(tool, str) or not tool:
        return "a tool Kumi can't name"
    if tool.startswith("kumi_") or tool in LOCAL_TOOLS:
        return None
    return tool


def _rank(entry: dict | None) -> int:
    return _RANK[entry["state"]] if entry is not None else -1


def _stricter(current: dict | None, incoming: dict | None) -> dict | None:
    """The stricter of two records for one chat (`subagent > tainted > clean`); equal rank keeps `current`."""
    if current is None:
        return dict(incoming) if incoming is not None else None
    if incoming is None:
        return dict(current)
    return dict(incoming) if _RANK[incoming["state"]] > _RANK[current["state"]] else dict(current)


def _merge(base: dict[str, dict], extra: dict[str, dict]) -> dict[str, dict]:
    merged = {key: dict(value) for key, value in base.items()}
    for key, value in extra.items():
        merged[key] = _stricter(merged.get(key), value)
    return merged


def _at(entry: dict) -> int | float:
    at = entry.get("at")
    return at if isinstance(at, (int, float)) and not isinstance(at, bool) else 0


def _prune(sessions: dict[str, dict]) -> None:
    if len(sessions) > KEPT:
        order = sorted(sessions, key=lambda key: (1 if sessions[key]["state"] == SUBAGENT else 0, _at(sessions[key])))
        for key in order[:len(sessions) - KEPT]:
            del sessions[key]


def _parse_sessions(text: str) -> dict[str, dict]:
    data = json.loads(text)
    if not isinstance(data, dict) or type(data.get("version")) is not int or data["version"] != 1:
        raise ValueError("unrecognized script trust version")
    sessions = data.get("sessions")
    if not isinstance(sessions, dict):
        raise ValueError("unrecognized script trust sessions")
    parsed: dict[str, dict] = {}
    for key, value in sessions.items():
        if not isinstance(key, str) or not key or not isinstance(value, dict) or value.get("state") not in _RANK:
            raise ValueError("unrecognized script trust entry")
        parsed[key] = dict(value)
    return parsed


class Trust:
    """Each chat's provenance (CC-19 19a–19c, r1), kept in the plugin's data so a restart doesn't clean a chat. One
    thread lock and one OS lock (`script-trust.lock`) serialize writes across Hermes processes (the gateway, a
    terminal resuming the same chat), reloading and monotonically merging (`subagent > tainted > clean`) before an
    atomic replace. An unreadable or corrupt file is never overwritten, and every chat fails closed."""

    def __init__(self, path: Path, *, lock_wait: float = LOCK_WAIT_S):
        self._path = path
        self._lock_path = path.with_suffix(".lock") if path.suffix != ".lock" else path.with_name(f"{path.name}.lock")
        self._lock_wait = lock_wait
        self._lock = threading.Lock()
        self._sessions: dict[str, dict] = {}
        self._unsaved: dict[str, dict] = {}  # stricter-than-clean records not yet persisted after a read/write failure
        self._read_at: tuple[int, ...] | None | object = _UNLOADED  # the file as it was when last read: see `_stamp`
        self._unreadable = False

    def _stamp(self) -> tuple[int, ...] | None | object:
        """Which file is there, and its size, time and mode. Windows stamps a file's time by its clock's tick, so two
        writes can share one; each write replaces the file with a new one (`_write_disk`), which the file's id tells
        apart."""
        try:
            info = self._path.stat()
        except FileNotFoundError:
            return None
        except OSError:
            return _UNLOADED
        return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_mode

    def _read_disk(self) -> tuple[dict[str, dict], tuple[int, ...] | None, bool]:
        try:
            with open(self._path, "r", encoding="utf-8") as file:
                info = os.fstat(file.fileno())
                text = file.read()
            stamp = (info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_mode)
            return _parse_sessions(text), stamp, False
        except FileNotFoundError:
            return {}, None, False
        except (OSError, ValueError, RecursionError):
            log.warning("Kumi couldn't read its record of which chats read outside content: every chat counts as "
                        "having read some", exc_info=True)
            return {}, None, True

    def _mark_unreadable(self) -> None:
        self._sessions = {key: value for key, value in self._sessions.items() if value["state"] != CLEAN}
        self._read_at = _UNLOADED
        self._unreadable = True

    def _remember_strict(self, session: str, entry: dict) -> None:
        self._unsaved[session] = _stricter(self._unsaved.get(session), entry)
        _prune(self._unsaved)

    def _refresh(self) -> None:
        changed = self._stamp()
        if (not self._unreadable and self._read_at is not _UNLOADED
                and changed is not _UNLOADED and changed == self._read_at):
            return
        disk, stamp, unreadable = self._read_disk()
        if unreadable:
            self._mark_unreadable()
            return
        self._sessions = disk
        self._read_at = stamp
        self._unreadable = False

    @contextlib.contextmanager
    def _locked(self) -> Iterator[None]:
        """An exclusive OS lock beside `self._path` (flock, or msvcrt on Windows), released by the OS if the process
        dies. Waits up to `self._lock_wait` for another write."""
        self._path.parent.mkdir(parents=True, exist_ok=True)
        with open(self._lock_path, "a+b") as handle:
            deadline = time.monotonic() + self._lock_wait
            while True:
                try:
                    if os.name == "nt":
                        import msvcrt
                        handle.seek(0)
                        msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
                    else:
                        import fcntl
                        fcntl.flock(handle.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
                    break
                except OSError as failure:
                    if failure.errno not in _LOCK_CONTENDED:
                        raise
                    if time.monotonic() >= deadline:
                        raise TimeoutError("Kumi's script trust record is busy with another change") from None
                    time.sleep(_LOCK_POLL_S)
            try:
                yield
            finally:
                if os.name == "nt":
                    handle.seek(0)
                    msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)
                else:
                    fcntl.flock(handle.fileno(), fcntl.LOCK_UN)

    def _write_disk(self, sessions: dict[str, dict]) -> None:
        _prune(sessions)
        self._path.parent.mkdir(parents=True, exist_ok=True)
        fd, temporary = tempfile.mkstemp(prefix=".script-trust-", dir=self._path.parent)
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as file:
                json.dump({"version": 1, "sessions": sessions}, file, ensure_ascii=False)
            os.replace(temporary, self._path)
        except BaseException:
            Path(temporary).unlink(missing_ok=True)
            raise

    def _update(self, session: str, state: str, why: str) -> None:
        entry = {"state": state, "why": why, "at": int(time.time() * 1000)}
        with self._lock:
            if (not self._unsaved and not self._unreadable
                    and self._read_at is not _UNLOADED and self._read_at == self._stamp()
                    and _rank(self._sessions.get(session)) >= _RANK[state]):
                return
            try:
                with self._locked():
                    disk, stamp, unreadable = self._read_disk()
                    if unreadable:
                        self._mark_unreadable()
                        if state != CLEAN:
                            self._remember_strict(session, entry)
                        return
                    merged = _merge(disk, self._unsaved)
                    merged[session] = _stricter(merged.get(session), entry)
                    if merged == disk:
                        self._sessions = disk
                        self._read_at = stamp
                        self._unreadable = False
                        self._unsaved.clear()
                        return
                    self._write_disk(merged)
                    self._sessions = merged
                    self._read_at = self._stamp()
                    self._unreadable = False
                    self._unsaved.clear()
            except OSError:
                if state != CLEAN:
                    self._remember_strict(session, entry)
                log.warning("Kumi couldn't keep its record that a chat read outside content", exc_info=True)

    def first_turn(self, session: Any, *, surface: str) -> None:
        """A chat's first turn (Hermes's `pre_llm_call` with `is_first_turn`): clean, unless it's a messaging chat.
        A chat Kumi already knows keeps what it has."""
        if not isinstance(session, str) or not session:
            return
        if surface in LOCAL_SURFACES:
            self._update(session, CLEAN, "")
        else:
            self._update(session, TAINTED, MESSAGING)

    def taint(self, session: Any, why: str) -> None:
        if not isinstance(session, str) or not session:
            return
        self._update(session, TAINTED, why)

    def subagent(self, session: Any) -> None:
        if isinstance(session, str) and session:
            self._update(session, SUBAGENT, "it's a delegated subagent")

    def state(self, session: Any) -> tuple[str, str]:
        """(clean, tainted or subagent; why). A chat Kumi has no record of counts as tainted (r1)."""
        if not isinstance(session, str) or not session:
            return TAINTED, UNNAMED
        with self._lock:
            self._refresh()
            known = _stricter(self._sessions.get(session), self._unsaved.get(session))
            unreadable = self._unreadable
        if known is None:
            return TAINTED, UNREADABLE if unreadable else NO_RECORD
        if unreadable and known["state"] == CLEAN:
            return TAINTED, UNREADABLE
        return known["state"], str(known.get("why") or "")


def save(folder: Path, code: str, language: str) -> Path:
    """The approved code at `<folder>/<sha256><ext>`, 0600, written once: a file already there with that name holds
    the same code, which is checked, never replaced."""
    digest = sha256(code)
    path = folder / f"{digest}{LANGUAGES[language]}"
    folder.mkdir(parents=True, exist_ok=True)
    try:
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0), 0o600)
    except FileExistsError:
        if path.is_symlink() or not path.is_file() or sha256(path.read_text(encoding="utf-8")) != digest:
            raise OSError(f"{path} isn't the code it's named for")
        return path
    with os.fdopen(fd, "w", encoding="utf-8", newline="") as file:
        file.write(code)
    return path


def code_line(text: str, width: int) -> str:
    """One line of the code for the approval: tabs as four spaces, indentation kept, cut at `width`. Serve has refused
    every hidden, direction-changing or control character before the approval is built (r7)."""
    line = text.replace("\t", "    ").rstrip()
    return line if len(line) <= width else line[:width - 1] + "…"
