#!/usr/bin/env python3
"""Record refinery's terminal UI, then render the demo GIF and MP4.

    scripts/record-takes.py                  build, record the demo, write assets/
    scripts/record-takes.py --render-only    render again from the cast already recorded
    scripts/record-takes.py --probe          start the TUI, print its screen, stop
    scripts/record-takes.py --show-cast FILE print the last screen of a cast

What it does, in order:

1. Builds the release binary, so the take is the source you have now.
2. Clones the repository at HEAD into a scratch workspace under target/takes/. The agent
   reads a real tree and its fan-out gets real git worktrees; nothing in the repository is
   touched, and the workspace is thrown away afterwards.
3. Starts a scripted stand-in model on 127.0.0.1 — an OpenAI-shaped server that answers
   from the script in SCENARIOS — and points a scratch HOME at it. No key, no network, no
   spend: the environment the TUI gets carries no other credential.
4. Runs the TUI on a pty, types the prompts, answers each approval, and keeps everything
   the TUI writes with its timing, as an asciicast v2 file under target/takes/.
5. Renders that cast with agg at twice the size and scales it down, which gives the MP4
   and the GIF their exact sizes without resampling the type twice.

The parts you are most likely to change are SCENARIOS (what is typed, what the model
answers) and the two things the recorder watches the screen for: IDLE and APPROVAL. If
the TUI's wording changes, those are the two to update; a take that cannot find either
stops and leaves a screen dump next to the cast.

Only the standard library is used. agg is fetched once into ~/.cache/refinery-takes and
checked against the checksum below; ffmpeg and git are expected on PATH.
"""

from __future__ import annotations

import argparse
import codecs
import fcntl
import hashlib
import http.server
import json
import os
import random
import re
import select
import shutil
import signal
import struct
import subprocess
import sys
import termios
import threading
import time
import unicodedata
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path

# ── What the take is rendered at ─────────────────────────────────────────────

COLS, ROWS = 110, 24

# agg renders at twice the size and ffmpeg scales down: 2158x973 becomes 1100x496, which
# no font size lands on exactly, and the downscale smooths the type on the way.
FONT_SIZE = 32
LINE_HEIGHT = 1.2163
MP4_SIZE = (1100, 496)
GIF_SIZE = (900, 406)
MP4_FPS = 25
GIF_FPS = 10
# A pause in the take longer than this is cut short, and the last screen is held this long.
IDLE_LIMIT = 5
LAST_FRAME = 3

AGG_VERSION = "1.9.0"
AGG_URL = (
    f"https://github.com/asciinema/agg/releases/download/v{AGG_VERSION}/"
    "agg-x86_64-unknown-linux-gnu"
)
AGG_SHA256 = "f111e315cd71056b116302342553dd765b7297579ed511f111d0cedb442aeda6"
CACHE = Path(os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache")) / "refinery-takes"

# The TUI sets no background of its own, so the cast carries the terminal's: the same ink
# the site's emulator uses for the frame around it.
THEME = {
    "fg": "#e4e4e1",
    "bg": "#171717",
    "palette": (
        "#151515:#ac4142:#7e8e50:#e5b567:#6c99bb:#9f4e85:#7dd6cf:#d0d0d0:"
        "#505050:#ac4142:#7e8e50:#e5b567:#6c99bb:#9f4e85:#7dd6cf:#f5f5f5"
    ),
}

# ── What the recorder watches for ────────────────────────────────────────────

# Shown in the input box when the TUI is ready for a prompt, and by the deck while a call
# waits. Both are on screen together only while a call is asking.
IDLE = "ask anything"
WAITING = "waiting for you"
# "read_file wants to read:", "shell wants to run:", "delegate_task wants to start a
# subagent:" — the tool, then what it wants, then a colon.
APPROVAL = re.compile(r"^[ \t]*([A-Za-z_][\w.-]*) wants to ([^:\n]+):", re.M)

KEYS = {
    "Enter": "\r",
    "Tab": "\t",
    "Esc": "\x1b",
    "Backspace": "\x7f",
    "Space": " ",
    "Up": "\x1b[A",
    "Down": "\x1b[B",
    "Left": "\x1b[D",
    "Right": "\x1b[C",
}


class TakeError(RuntimeError):
    """A take could not be made, with the screen as it stood."""

    def __init__(self, message: str, screen: str | None = None):
        super().__init__(message)
        self.screen = screen


# ── A terminal's text ────────────────────────────────────────────────────────


class Screen:
    """Enough of a terminal emulator to read what is on screen.

    Colours are not tracked, and neither is anything drawn outside the grid: the recorder
    only needs to know which words are showing. Cursor moves, erases, scroll regions and
    the scroll commands the TUI uses are all handled; anything else is dropped.
    """

    def __init__(self, cols: int, rows: int):
        self.cols, self.rows = cols, rows
        self.grid = [[" "] * cols for _ in range(rows)]
        self.x = self.y = 0
        self.top, self.bottom = 0, rows - 1
        self.saved = (0, 0)
        self.wrap = False
        self.state = "text"
        self.params = ""
        self.private = ""
        self.replies: list[str] = []

    # -- reading ---------------------------------------------------------------

    def text(self) -> str:
        return "\n".join("".join(row).rstrip() for row in self.grid)

    def take_replies(self) -> list[str]:
        replies, self.replies = self.replies, []
        return replies

    # -- feeding ---------------------------------------------------------------

    def feed(self, data: str) -> None:
        for ch in data:
            if self.state == "text":
                self._text(ch)
            elif self.state == "esc":
                self._esc(ch)
            elif self.state == "csi":
                self._csi(ch)
            elif self.state == "osc":
                if ch == "\x07":
                    self.state = "text"
                elif ch == "\x1b":
                    self.state = "osc_esc"
            elif self.state in ("osc_esc", "charset"):
                self.state = "text"

    def _text(self, ch: str) -> None:
        if ch == "\x1b":
            self.state, self.params, self.private = "esc", "", ""
        elif ch == "\r":
            self.x, self.wrap = 0, False
        elif ch in "\n\x0b\x0c":
            self._index()
        elif ch == "\b":
            self.x, self.wrap = max(0, self.x - 1), False
        elif ch == "\t":
            self.x, self.wrap = min(self.cols - 1, (self.x // 8 + 1) * 8), False
        elif ord(ch) < 32:
            pass
        else:
            self._put(ch)

    def _put(self, ch: str) -> None:
        if unicodedata.combining(ch):
            return
        width = 2 if unicodedata.east_asian_width(ch) in "WF" else 1
        if self.wrap:
            self.x, self.wrap = 0, False
            self._index()
        if self.x + width > self.cols:
            self.x, self.wrap = 0, False
            self._index()
        row = self.grid[self.y]
        row[self.x] = ch
        for extra in range(1, width):
            if self.x + extra < self.cols:
                row[self.x + extra] = ""
        self.x += width
        if self.x >= self.cols:
            self.x, self.wrap = self.cols - 1, True

    def _index(self) -> None:
        self.wrap = False
        if self.y == self.bottom:
            self._scroll(-1)
        elif self.y < self.rows - 1:
            self.y += 1

    def _reverse_index(self) -> None:
        self.wrap = False
        if self.y == self.top:
            self._scroll(1)
        elif self.y > 0:
            self.y -= 1

    def _scroll(self, direction: int, count: int = 1) -> None:
        blank = [" "] * self.cols
        for _ in range(max(1, count)):
            if direction < 0:
                del self.grid[self.top]
                self.grid.insert(self.bottom, blank[:])
            else:
                del self.grid[self.bottom]
                self.grid.insert(self.top, blank[:])

    # -- escape sequences ------------------------------------------------------

    def _esc(self, ch: str) -> None:
        if ch == "[":
            self.state, self.params, self.private = "csi", "", ""
        elif ch == "]":
            self.state = "osc"
        elif ch in "()*+":
            self.state = "charset"
        elif ch == "7":
            self.saved, self.state = (self.x, self.y), "text"
        elif ch == "8":
            self.x, self.y = self.saved
            self.state = "text"
        elif ch == "M":
            self._reverse_index()
            self.state = "text"
        elif ch == "D":
            self._index()
            self.state = "text"
        elif ch == "E":
            self.x = 0
            self._index()
            self.state = "text"
        elif ch == "c":
            self.grid = [[" "] * self.cols for _ in range(self.rows)]
            self.x = self.y = 0
            self.top, self.bottom = 0, self.rows - 1
            self.state = "text"
        else:
            self.state = "text"

    def _csi(self, ch: str) -> None:
        if "@" <= ch <= "~":
            self._dispatch(ch)
            self.state = "text"
        elif ch in "?><" and not self.params:
            self.private += ch
        elif ch.isdigit() or ch in ";:":
            self.params += ch
        else:
            self.state = "text"

    def _dispatch(self, final: str) -> None:
        nums = [int(part) if part.isdigit() else 0 for part in self.params.split(";")]

        def arg(index: int, default: int = 1) -> int:
            value = nums[index] if index < len(nums) else 0
            return value or default

        last = self.cols - 1
        bottom_row = self.rows - 1
        if final in "Hf":
            self.y = min(bottom_row, max(0, arg(0) - 1))
            self.x = min(last, max(0, arg(1) - 1))
        elif final == "A":
            self.y = max(0, self.y - arg(0))
        elif final == "B":
            self.y = min(bottom_row, self.y + arg(0))
        elif final == "C":
            self.x = min(last, self.x + arg(0))
        elif final == "D":
            self.x = max(0, self.x - arg(0))
        elif final == "E":
            self.x, self.y = 0, min(bottom_row, self.y + arg(0))
        elif final == "F":
            self.x, self.y = 0, max(0, self.y - arg(0))
        elif final == "G":
            self.x = min(last, max(0, arg(0) - 1))
        elif final == "d":
            self.y = min(bottom_row, max(0, arg(0) - 1))
        elif final == "J":
            self._erase_display(arg(0, 0))
        elif final == "K":
            self._erase_line(arg(0, 0))
        elif final == "X":
            row = self.grid[self.y]
            for x in range(self.x, min(self.cols, self.x + arg(0))):
                row[x] = " "
        elif final == "S":
            self._scroll(-1, arg(0))
        elif final == "T":
            self._scroll(1, arg(0))
        elif final == "r":
            top = min(bottom_row, max(0, arg(0) - 1))
            bottom = min(bottom_row, max(top, arg(1, self.rows) - 1))
            self.top, self.bottom = top, bottom
            self.x = self.y = 0
        elif final == "n":
            if arg(0) == 6:
                self.replies.append(f"\x1b[{self.y + 1};{self.x + 1}R")
            elif arg(0) == 5:
                self.replies.append("\x1b[0n")
        elif final == "s" and not self.private:
            self.saved = (self.x, self.y)
        elif final == "u" and not self.private:
            self.x, self.y = self.saved
        elif final == "P":
            row = self.grid[self.y]
            del row[self.x : self.x + arg(0)]
            row.extend([" "] * (self.cols - len(row)))
        elif final == "@":
            row = self.grid[self.y]
            for _ in range(arg(0)):
                row.insert(self.x, " ")
            del row[self.cols :]
        elif final == "L":
            for _ in range(arg(0)):
                if self.top <= self.y <= self.bottom:
                    del self.grid[self.bottom]
                    self.grid.insert(self.y, [" "] * self.cols)
        elif final == "M":
            for _ in range(arg(0)):
                if self.top <= self.y <= self.bottom:
                    del self.grid[self.y]
                    self.grid.insert(self.bottom, [" "] * self.cols)
        # Everything else — colours, modes, cursor shape — does not change the words.
        # A wrap already owed survives a colour or a mode change; anything that moves
        # the cursor ends it.
        if final not in "mhln":
            self.wrap = False

    def _erase_display(self, mode: int) -> None:
        blank = [" "] * self.cols
        if mode == 0:
            self.grid[self.y] = self.grid[self.y][: self.x] + blank[self.x :]
            for y in range(self.y + 1, self.rows):
                self.grid[y] = blank[:]
        elif mode == 1:
            for y in range(0, self.y):
                self.grid[y] = blank[:]
            self.grid[self.y] = blank[: self.x + 1] + self.grid[self.y][self.x + 1 :]
        else:
            self.grid = [blank[:] for _ in range(self.rows)]

    def _erase_line(self, mode: int) -> None:
        row = self.grid[self.y]
        if mode == 0:
            for x in range(self.x, self.cols):
                row[x] = " "
        elif mode == 1:
            for x in range(0, min(self.cols, self.x + 1)):
                row[x] = " "
        else:
            self.grid[self.y] = [" "] * self.cols


# ── The cast ─────────────────────────────────────────────────────────────────


class Cast:
    """An asciicast v2 file: a header, then [time, kind, data] lines."""

    def __init__(self, cols: int, rows: int, title: str):
        self.header = {
            "version": 2,
            "width": cols,
            "height": rows,
            "timestamp": 0,
            "env": {"SHELL": "/bin/bash", "TERM": "xterm-256color"},
            "title": title,
            "theme": THEME,
        }
        self.events: list[list] = []

    def add(self, at: float, kind: str, data) -> None:
        self.events.append([round(at, 6), kind, data])

    def write(self, path: Path) -> None:
        lines = [json.dumps(self.header, separators=(",", ":"))]
        lines += [json.dumps(event, separators=(",", ":")) for event in self.events]
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("\n".join(lines) + "\n")


def read_cast(path: Path) -> tuple[dict, list[list]]:
    """A cast from disk, gzipped or not."""
    raw = path.read_bytes()
    if raw[:2] == b"\x1f\x8b":
        import gzip

        raw = gzip.decompress(raw)
    lines = raw.decode("utf-8", "replace").splitlines()
    return json.loads(lines[0]), [json.loads(line) for line in lines[1:] if line.strip()]


# ── The stand-in model ───────────────────────────────────────────────────────


@dataclass
class Reply:
    """One answer from the script: some words, and maybe a call for a tool."""

    text: str = ""
    tool: dict | None = None
    delay: float = 0.3
    usage: dict = field(default_factory=dict)

    @property
    def finish_reason(self) -> str:
        return "tool_calls" if self.tool else "stop"


def message_text(message: dict) -> str:
    """What a message says, whether it is a string or a list of parts."""
    content = message.get("content")
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return " ".join(
            part.get("text", "") for part in content if isinstance(part, dict)
        )
    return ""


def pieces(text: str, size: int):
    for start in range(0, len(text), size):
        yield text[start : start + size]


class StandIn:
    """An OpenAI-shaped server that answers from a script.

    Which answer a request gets is decided by what the request says: the last prompt in
    it names the turn, a tool result at the end means the second half of that turn, and a
    first prompt that names a delegated task means a subagent. Nothing here reads the
    workspace, so the script is the whole of what the model knows.
    """

    def __init__(self, script: dict, model_id: str = "stand-in", log_path: Path | None = None):
        self.script = script
        self.model_id = model_id
        self.log_path = log_path
        self.requests = 0
        self.running = False
        self._server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), self._handler())
        self.port = self._server.server_address[1]
        self._thread = threading.Thread(target=self._server.serve_forever, daemon=True)

    @property
    def base_url(self) -> str:
        return f"http://127.0.0.1:{self.port}/v1"

    def start(self) -> None:
        self._thread.start()
        self.running = True

    def stop(self) -> None:
        if self.running:
            self._server.shutdown()
            self.running = False
        self._server.server_close()

    # -- choosing the answer ---------------------------------------------------

    def reply(self, request: dict) -> Reply:
        messages = request.get("messages") or []
        users = [message_text(m) for m in messages if m.get("role") == "user"]
        after_tool = bool(messages) and messages[-1].get("role") == "tool"
        step = 1 if after_tool else 0
        first = users[0] if users else ""
        for marker, subagent in self.script.get("subagents", {}).items():
            if marker in first:
                return self._build(subagent["steps"], step, request)
        chosen = None
        for marker in self.script.get("turns", {}):
            if any(marker in text for text in users):
                chosen = marker
        if chosen is None:
            self._note("no scripted turn matched", request)
            return Reply(text="Nothing to add.")
        return self._build(self.script["turns"][chosen]["steps"], step, request)

    def _build(self, steps: list[dict], step: int, request: dict) -> Reply:
        spec = steps[min(step, len(steps) - 1)]
        tokens_in = spec.get("in", 4000)
        tokens_out = spec.get("out", 300)
        usage = {
            "prompt_tokens": tokens_in,
            "completion_tokens": tokens_out,
            "total_tokens": tokens_in + tokens_out,
            "completion_tokens_details": {"reasoning_tokens": spec.get("think", 0)},
        }
        return Reply(
            text=spec.get("text", ""),
            tool=spec.get("tool"),
            delay=spec.get("delay", 0.3),
            usage=usage,
        )

    def _note(self, what: str, request: dict) -> None:
        if not self.log_path:
            return
        with self.log_path.open("a") as handle:
            handle.write(f"\n### {what}\n{json.dumps(request, indent=1)}\n")

    # -- HTTP ------------------------------------------------------------------

    def _handler(self):
        standin = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *args):
                pass

            def do_GET(self):
                if self.path.rstrip("/").endswith("/models"):
                    self._json(
                        200,
                        {
                            "object": "list",
                            "data": [
                                {
                                    "id": standin.model_id,
                                    "object": "model",
                                    "created": 0,
                                    "owned_by": "stand-in",
                                }
                            ],
                        },
                    )
                else:
                    self._json(404, {"error": {"message": "not found"}})

            def do_POST(self):
                length = int(self.headers.get("Content-Length") or 0)
                raw = self.rfile.read(length)
                try:
                    request = json.loads(raw or b"{}")
                except json.JSONDecodeError:
                    request = {}
                standin.requests += 1
                standin._note(f"request {standin.requests}", request)
                if not self.path.rstrip("/").endswith("/chat/completions"):
                    self._json(404, {"error": {"message": "not found"}})
                    return
                reply = standin.reply(request)
                time.sleep(reply.delay)
                if request.get("stream"):
                    self._stream(reply, request)
                else:
                    self._json(200, standin._completion(reply, request))

            def _json(self, code: int, payload: dict) -> None:
                body = json.dumps(payload).encode()
                self.send_response(code)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def _stream(self, reply: Reply, request: dict) -> None:
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Cache-Control", "no-cache")
                self.send_header("Connection", "close")
                self.end_headers()
                self.close_connection = True
                base = {
                    "id": "chatcmpl-standin",
                    "object": "chat.completion.chunk",
                    "created": int(time.time()),
                    "model": request.get("model", standin.model_id),
                }

                def send(delta: dict | None = None, finish: str | None = None, **extra):
                    choice = {"index": 0, "delta": delta or {}, "finish_reason": finish}
                    payload = {**base, "choices": [choice], **extra}
                    self.wfile.write(f"data: {json.dumps(payload)}\n\n".encode())
                    self.wfile.flush()

                send({"role": "assistant"})
                for piece in pieces(reply.text, 24):
                    time.sleep(0.018)
                    send({"content": piece})
                if reply.tool:
                    call = {
                        "index": 0,
                        "id": "call_standin_1",
                        "type": "function",
                        "function": {"name": reply.tool["name"], "arguments": ""},
                    }
                    send({"tool_calls": [call]})
                    arguments = json.dumps(reply.tool["args"])
                    for piece in pieces(arguments, 48):
                        time.sleep(0.012)
                        send({"tool_calls": [{"index": 0, "function": {"arguments": piece}}]})
                send({}, reply.finish_reason)
                self.wfile.write(
                    f"data: {json.dumps({**base, 'choices': [], 'usage': reply.usage})}\n\n".encode()
                )
                self.wfile.write(b"data: [DONE]\n\n")
                self.wfile.flush()

        return Handler

    def _completion(self, reply: Reply, request: dict) -> dict:
        message: dict = {"role": "assistant", "content": reply.text or None}
        if reply.tool:
            message["tool_calls"] = [
                {
                    "id": "call_standin_1",
                    "type": "function",
                    "function": {
                        "name": reply.tool["name"],
                        "arguments": json.dumps(reply.tool["args"]),
                    },
                }
            ]
        return {
            "id": "chatcmpl-standin",
            "object": "chat.completion",
            "created": int(time.time()),
            "model": request.get("model", self.model_id),
            "choices": [{"index": 0, "message": message, "finish_reason": reply.finish_reason}],
            "usage": reply.usage,
        }


# ── The recorder ─────────────────────────────────────────────────────────────


class Recorder:
    """The TUI on a pty, with everything it writes kept against the clock."""

    def __init__(
        self,
        binary: Path,
        cwd: Path,
        env: dict,
        cols: int = COLS,
        rows: int = ROWS,
        title: str = "",
        seed: int = 7,
        approve_delay: float = 1.35,
    ):
        self.binary, self.cwd, self.env = binary, cwd, env
        self.cols, self.rows = cols, rows
        self.cast = Cast(cols, rows, title)
        self.screen = Screen(cols, rows)
        self.rng = random.Random(seed)
        self.approve_delay = approve_delay
        self.decoder = codecs.getincrementaldecoder("utf-8")("replace")
        self.started = 0.0
        self.fd = -1
        self.pid = -1
        self.exited = False
        self.recording = True
        self.tail: list[str] = []

    # -- the process -----------------------------------------------------------

    def start(self) -> None:
        master, slave = os.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", self.rows, self.cols, 0, 0))
        pid = os.fork()
        if pid == 0:
            try:
                os.setsid()
                fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
                for fd in (0, 1, 2):
                    os.dup2(slave, fd)
                if slave > 2:
                    os.close(slave)
                os.close(master)
                os.chdir(self.cwd)
                os.execve(str(self.binary), [str(self.binary)], self.env)
            except Exception:
                os._exit(127)
        os.close(slave)
        self.fd, self.pid = master, pid
        self.started = time.monotonic()

    def now(self) -> float:
        return time.monotonic() - self.started

    def close(self) -> None:
        self.recording = False
        if self.pid > 0:
            try:
                os.killpg(os.getpgid(self.pid), signal.SIGTERM)
            except (ProcessLookupError, PermissionError):
                pass
            deadline = time.monotonic() + 3
            while time.monotonic() < deadline:
                self.pump(0.05)
                done, _ = os.waitpid(self.pid, os.WNOHANG)
                if done:
                    break
            else:
                try:
                    os.killpg(os.getpgid(self.pid), signal.SIGKILL)
                except (ProcessLookupError, PermissionError):
                    pass
                os.waitpid(self.pid, 0)
        if self.fd >= 0:
            os.close(self.fd)
            self.fd = -1

    # -- reading and writing ---------------------------------------------------

    def pump(self, timeout: float = 0.05) -> bool:
        """Read whatever the TUI has written. False once it is gone."""
        if self.exited or self.fd < 0:
            return False
        ready, _, _ = select.select([self.fd], [], [], timeout)
        if not ready:
            return True
        try:
            data = os.read(self.fd, 65536)
        except OSError:
            data = b""
        if not data:
            self.exited = True
            return False
        text = self.decoder.decode(data)
        if not text:
            return True
        if self.recording:
            self.cast.add(self.now(), "o", text)
        self.screen.feed(text)
        self.tail.append(text)
        if len(self.tail) > 40:
            del self.tail[: len(self.tail) - 40]
        for reply in self.screen.take_replies():
            # A cursor-position report the TUI asked for. It is an answer to the
            # terminal, not a key anyone pressed, so it is not in the cast.
            os.write(self.fd, reply.encode())
        return True

    def hold(self, seconds: float) -> None:
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            self.pump(0.02)

    def press(self, key: str) -> None:
        data = KEYS.get(key, key)
        if self.recording:
            self.cast.add(self.now(), "i", key if key in KEYS else data)
        os.write(self.fd, data.encode())

    def type(self, text: str) -> None:
        for ch in text:
            self.pump(0.01)
            time.sleep(self.rng.uniform(0.05, 0.1))
            self.press(ch)
        self.pump(0.01)

    def mark(self, label: str) -> None:
        self.cast.add(self.now(), "m", label)

    # -- waiting ---------------------------------------------------------------

    def wait_for(self, what: str, ready, timeout: float) -> None:
        end = time.monotonic() + timeout
        while True:
            self.pump(0.05)
            if ready():
                return
            if self.exited:
                raise TakeError(f"{what}, but the TUI exited", self.screen.text())
            if time.monotonic() > end:
                raise TakeError(f"timed out after {timeout:.0f}s waiting for {what}", self.screen.text())

    def idle(self) -> bool:
        text = self.screen.text()
        return IDLE in text and WAITING not in text

    def wait_idle(self, timeout: float = 90) -> None:
        self.wait_for(f"the TUI to be idle ({IDLE!r})", self.idle, timeout)

    def wait_approval(self, key: str, expect: str | None = None, timeout: float = 90) -> str:
        def asking() -> bool:
            text = self.screen.text()
            return WAITING in text and APPROVAL.search(text) is not None

        self.wait_for(f"a call to ask for an answer ({WAITING!r})", asking, timeout)
        found = APPROVAL.search(self.screen.text())
        tool, verb = found.group(1), found.group(2)
        if expect and tool != expect:
            raise TakeError(f"expected {expect} to ask, but {tool} did", self.screen.text())
        self.hold(self.approve_delay)
        self.mark(f"{tool} wants to {verb}")
        self.press(key)
        return tool

    def expect(self, text: str) -> None:
        if text not in self.screen.text():
            raise TakeError(f"the screen does not show {text!r}", self.screen.text())

    def finish(self, hold: float = 2.5) -> None:
        self.hold(hold)
        self.mark("end")
        self.recording = False


# ── What the demo does ───────────────────────────────────────────────────────

MAP_TABLE = """The harness in four layers, and the one file every call to a model goes out through.

| Layer | Owns | Entry point |
| :--- | :--- | :--- |
| agent | the turn loop, retries, budgets | crates/agent/src/lib.rs |
| tools | workspace I/O, patches, approvals | crates/tools |
| swarm | task DAGs in git worktrees, merges | crates/swarm/src/lib.rs |
| tui | rendering, key routing, the factory | crates/tui/src/lib.rs |

Nothing reaches a model except through crates/models/src/model.rs."""

FAN_TABLE = """The harness in three layers, one reader each.

| Layer | Entry point | In one line |
| :--- | :--- | :--- |
| tui | crates/tui/src/lib.rs | draws the transcript, the deck and the factory |
| agent | crates/agent/src/lib.rs | runs a turn: stream, tool calls, retries |
| swarm | crates/swarm/src/lib.rs | DAGs in worktrees, merged through a queue |

Three readers, one table, and nothing written to the tree."""

TASKS = [
    ("crates/tui", "crates/tui/src/lib.rs", "draws the transcript, the deck and the factory, and routes every key"),
    ("crates/agent", "crates/agent/src/lib.rs", "runs a turn: streams the model, runs tool calls, retries and backs off"),
    ("crates/swarm", "crates/swarm/src/lib.rs", "runs task DAGs in git worktrees and lands them through a merge queue"),
]


def delegated_tasks() -> list[dict]:
    return [
        {
            "prompt": (
                f"Map {layer}: list each module and one line on what it owns. "
                "Five lines, read-only."
            ),
            "role": "research",
        }
        for layer, _entry, _line in TASKS
    ]


SCENARIOS = {
    "demo": {
        "title": "refinery: map the crate, fan out, run a shell check",
        "steps": [
            {"do": "idle"},
            # Long enough to see the intro scene before the first keystroke fades it out.
            {"do": "pause", "seconds": 3.5},
            {"do": "type", "text": "Map the crate, starting at @src/li"},
            {"do": "key", "key": "Tab"},
            {"do": "key", "key": "Enter"},
            {"do": "approve", "expect": "read_file", "key": "a"},
            {"do": "idle"},
            {"do": "expect", "text": "Entry point"},
            # Long enough to read the table before the next prompt is typed.
            {"do": "pause", "seconds": 3.0},
            {"do": "type", "text": "Fan that out"},
            {"do": "key", "key": "Enter"},
            {"do": "approve", "expect": "delegate_task", "key": "a"},
            {"do": "idle"},
            {"do": "expect", "text": "In one line"},
            {"do": "pause", "seconds": 3.0},
            {"do": "type", "text": "Run the shell check"},
            {"do": "key", "key": "Enter"},
            {"do": "approve", "expect": "shell", "key": "y"},
            {"do": "idle"},
            {"do": "expect", "text": "newest first"},
            {"do": "end"},
        ],
        "model": {
            "turns": {
                "Map the crate": {
                    "steps": [
                        {
                            "text": "Starting at the crate root, then the modules it points to.",
                            "tool": {"name": "read_file", "args": {"file": "src/lib.rs"}},
                            "delay": 0.8,
                            "in": 41200,
                            "out": 180,
                            "think": 240,
                        },
                        {
                            "text": MAP_TABLE,
                            "delay": 1.0,
                            "in": 55260,
                            "out": 1920,
                            "think": 840,
                        },
                    ]
                },
                "Fan that out": {
                    "steps": [
                        {
                            "text": (
                                "Three layers, three readers, no writes. Fanning out one "
                                "research subagent per layer."
                            ),
                            "tool": {
                                "name": "delegate_task",
                                "args": {"summary_only": True, "tasks": delegated_tasks()},
                            },
                            "delay": 0.8,
                            "in": 58400,
                            "out": 420,
                            "think": 310,
                        },
                        {
                            "text": FAN_TABLE,
                            "delay": 1.0,
                            "in": 36840,
                            "out": 1280,
                            "think": 560,
                        },
                    ]
                },
                "Run the shell check": {
                    "steps": [
                        {
                            "text": "The last few commits say where the branch stands. Checking.",
                            "tool": {
                                "name": "shell",
                                "args": {"command": "git log --oneline -3", "timeout_secs": 30},
                            },
                            "delay": 0.8,
                            "in": 38900,
                            "out": 210,
                            "think": 180,
                        },
                        {
                            "text": "That is where the branch stands, newest first.",
                            "delay": 0.9,
                            "in": 39400,
                            "out": 160,
                            "think": 90,
                        },
                    ]
                },
            },
            "subagents": {
                f"Map {layer}": {
                    "steps": [
                        {
                            "text": "",
                            "tool": {"name": "read_file", "args": {"file": entry}},
                            "delay": 1.0,
                            "in": 9800,
                            "out": 120,
                        },
                        {
                            "text": f"{entry} {line}.",
                            "delay": 1.2,
                            "in": 19060,
                            "out": 240,
                        },
                    ]
                }
                for layer, entry, line in TASKS
            },
        },
    }
}


# ── Tools around the take ────────────────────────────────────────────────────


def run(cmd: list, cwd: Path | None = None, quiet: bool = False) -> None:
    if not quiet:
        print("  $ " + " ".join(str(part) for part in cmd), flush=True)
    result = subprocess.run([str(part) for part in cmd], cwd=cwd)
    if result.returncode != 0:
        raise TakeError(f"command failed ({result.returncode}): {' '.join(str(p) for p in cmd)}")


def sha256_of(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def ensure_agg(explicit: str | None, allow_download: bool) -> Path:
    if explicit:
        path = Path(explicit).expanduser()
        if not path.exists():
            raise TakeError(f"no agg at {path}")
        return path
    found = shutil.which("agg")
    if found:
        return Path(found)
    target = CACHE / f"agg-{AGG_VERSION}" / "agg"
    if target.exists() and sha256_of(target) == AGG_SHA256:
        return target
    if not allow_download:
        raise TakeError(
            "agg is not installed: run without --no-download, or pass --agg PATH"
        )
    if os.uname().machine != "x86_64" or not sys.platform.startswith("linux"):
        raise TakeError(
            "the pinned agg build is for Linux on x86_64; install agg yourself and pass --agg"
        )
    print(f"fetching agg {AGG_VERSION} into {target.parent}", flush=True)
    target.parent.mkdir(parents=True, exist_ok=True)
    partial = target.with_name("agg.part")
    urllib.request.urlretrieve(AGG_URL, partial)
    if sha256_of(partial) != AGG_SHA256:
        partial.unlink()
        raise TakeError("the agg download did not match its checksum")
    partial.chmod(0o755)
    partial.rename(target)
    return target


def build_binary(repo: Path, profile: str, skip: bool) -> Path:
    binary = repo / "target" / profile / "refinery"
    if skip:
        if not binary.exists():
            raise TakeError(f"no binary at {binary}; drop --no-build")
        return binary
    command = ["cargo", "build", "--locked"]
    if profile == "release":
        command.append("--release")
    run(command, cwd=repo)
    return binary


def make_workspace(repo: Path, scratch: Path, depth: int = 5) -> Path:
    """The repository at HEAD, in a scratch directory that is its own git repository."""
    work = scratch / "home" / "work"
    workspace = work / "refinery"
    work.mkdir(parents=True, exist_ok=True)
    status = subprocess.run(
        ["git", "--no-optional-locks", "-C", str(repo), "status", "--porcelain"],
        capture_output=True,
        text=True,
    ).stdout
    if status.strip():
        print(
            "note: the repository has uncommitted changes; the binary is your working "
            "tree, and the workspace the agent reads is HEAD",
            flush=True,
        )
    run(["git", "clone", "--quiet", "--depth", str(depth), f"file://{repo}", str(workspace)])
    return workspace


def child_env(home: Path, base_url: str, model: str) -> dict:
    """Everything the TUI gets: a scratch home, the stand-in, and no other credential."""
    return {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": str(home),
        "XDG_CONFIG_HOME": str(home / ".config"),
        "XDG_DATA_HOME": str(home / ".local" / "share"),
        "XDG_CACHE_HOME": str(home / ".cache"),
        "TERM": "xterm-256color",
        "COLORTERM": "truecolor",
        "SHELL": "/bin/bash",
        "LANG": os.environ.get("LANG", "C.UTF-8"),
        "REFINERY_API_KEY": model,
        "REFINERY_BASE_URL": base_url,
        "REFINERY_MODEL": model,
        "GIT_AUTHOR_NAME": "refinery takes",
        "GIT_AUTHOR_EMAIL": "takes@example.invalid",
        "GIT_COMMITTER_NAME": "refinery takes",
        "GIT_COMMITTER_EMAIL": "takes@example.invalid",
    }


def render(cast_path: Path, out_dir: Path, work: Path, agg: Path) -> None:
    frames = work / "frames.gif"
    out_dir.mkdir(parents=True, exist_ok=True)
    run(
        [
            agg,
            "--quiet",
            "--font-size",
            FONT_SIZE,
            "--line-height",
            LINE_HEIGHT,
            "--fps-cap",
            MP4_FPS,
            "--idle-time-limit",
            IDLE_LIMIT,
            "--last-frame-duration",
            LAST_FRAME,
            cast_path,
            frames,
        ]
    )
    mp4 = out_dir / "refinery-demo.mp4"
    gif = out_dir / "refinery-demo.gif"
    run(
        [
            "ffmpeg",
            "-y",
            "-v",
            "error",
            "-i",
            frames,
            "-vf",
            f"fps={MP4_FPS},scale={MP4_SIZE[0]}:{MP4_SIZE[1]}:flags=lanczos",
            "-c:v",
            "libx264",
            "-preset",
            "slow",
            "-crf",
            "18",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
            mp4,
        ]
    )
    run(
        [
            "ffmpeg",
            "-y",
            "-v",
            "error",
            "-i",
            frames,
            "-filter_complex",
            (
                f"fps={GIF_FPS},scale={GIF_SIZE[0]}:{GIF_SIZE[1]}:flags=lanczos,"
                "split[a][b];[a]palettegen=max_colors=256:stats_mode=diff[p];"
                "[b][p]paletteuse=dither=none"
            ),
            "-loop",
            "0",
            gif,
        ]
    )
    for path in (mp4, gif):
        probe = subprocess.run(
            [
                "ffprobe",
                "-v",
                "error",
                "-show_entries",
                "format=duration,size:stream=width,height,nb_frames",
                "-of",
                "default=nw=1",
                str(path),
            ],
            capture_output=True,
            text=True,
        ).stdout
        print(f"{path}:\n  " + probe.strip().replace("\n", "\n  "), flush=True)


def record(
    scenario: dict,
    binary: Path,
    workspace: Path,
    scratch: Path,
    cast_path: Path,
    debug_http: Path | None,
    seed: int,
    verbose: bool,
) -> None:
    standin = StandIn(scenario["model"], log_path=debug_http)
    print(f"stand-in model on {standin.base_url}", flush=True)
    env = child_env(scratch / "home", standin.base_url, "stand-in")
    recorder = Recorder(
        binary, workspace, env, COLS, ROWS, scenario["title"], seed=seed
    )
    try:
        # The TUI is forked before the server's thread exists: forking a process that
        # already has threads can deadlock the child. The socket is listening by then,
        # so a request that arrives early waits in the backlog.
        recorder.start()
        standin.start()
        for step in scenario["steps"]:
            do = step["do"]
            if do == "idle":
                recorder.wait_idle()
            elif do == "type":
                recorder.type(step["text"])
            elif do == "key":
                recorder.press(step["key"])
            elif do == "approve":
                tool = recorder.wait_approval(step["key"], step.get("expect"))
                print(f"  answered {tool} with {step['key']}", flush=True)
            elif do == "expect":
                recorder.expect(step["text"])
            elif do == "pause":
                recorder.hold(step["seconds"])
            elif do == "end":
                recorder.finish()
            else:
                raise TakeError(f"unknown step {do!r}")
            if verbose:
                print(f"  [{recorder.now():6.2f}s] {do} {step.get('text', step.get('key', ''))}", flush=True)
        cast_path.parent.mkdir(parents=True, exist_ok=True)
        recorder.cast.write(cast_path)
        markers = [event for event in recorder.cast.events if event[1] == "m"]
        print(
            f"recorded {len(recorder.cast.events)} events, "
            f"{recorder.now():.1f}s, {len(markers)} markers -> {cast_path}",
            flush=True,
        )
        print(f"the stand-in answered {standin.requests} requests", flush=True)
    except TakeError as error:
        dump = cast_path.with_suffix(".screen.txt")
        dump.parent.mkdir(parents=True, exist_ok=True)
        dump.write_text((error.screen or "") + "\n\n--- last output ---\n" + "".join(recorder.tail))
        print(f"take failed: {error}\nscreen written to {dump}", file=sys.stderr, flush=True)
        raise
    finally:
        recorder.close()
        standin.stop()


# ── The command line ─────────────────────────────────────────────────────────


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Record refinery's terminal UI and render the demo GIF and MP4."
    )
    parser.add_argument("--scenario", default="demo", choices=sorted(SCENARIOS))
    parser.add_argument("--repo", default=str(Path(__file__).resolve().parent.parent))
    parser.add_argument("--out-dir", help="where the GIF and MP4 go (default: <repo>/assets)")
    parser.add_argument("--work-dir", help="scratch directory (default: <repo>/target/takes)")
    parser.add_argument("--binary", help="a refinery binary to record instead of building one")
    parser.add_argument("--profile", default="release", choices=["release", "debug"])
    parser.add_argument("--no-build", action="store_true", help="use the binary already built")
    parser.add_argument("--agg", help="an agg binary to render with")
    parser.add_argument("--no-download", action="store_true", help="never fetch agg")
    parser.add_argument("--render-only", action="store_true", help="render the cast already recorded")
    parser.add_argument("--probe", action="store_true", help="start the TUI, print its screen, stop")
    parser.add_argument("--show-cast", metavar="FILE", help="print the last screen of a cast")
    parser.add_argument("--debug-http", metavar="FILE", help="write every model request to FILE")
    parser.add_argument("--keep", action="store_true", help="keep the scratch workspace")
    parser.add_argument("--seed", type=int, default=7, help="typing cadence")
    parser.add_argument("-v", "--verbose", action="store_true")
    args = parser.parse_args(argv)

    repo = Path(args.repo).resolve()
    out_dir = Path(args.out_dir).resolve() if args.out_dir else repo / "assets"
    work_root = Path(args.work_dir).resolve() if args.work_dir else repo / "target" / "takes"
    scratch = work_root / args.scenario
    cast_path = work_root / f"{args.scenario}.cast"

    if args.show_cast:
        header, events = read_cast(Path(args.show_cast))
        screen = Screen(header["width"], header["height"])
        for event in events:
            if event[1] == "o":
                screen.feed(event[2])
        print(screen.text())
        return 0

    scenario = SCENARIOS[args.scenario]

    if args.render_only:
        if not cast_path.exists():
            print(f"no cast at {cast_path}", file=sys.stderr)
            return 1
        agg = ensure_agg(args.agg, not args.no_download)
        work_root.mkdir(parents=True, exist_ok=True)
        render(cast_path, out_dir, work_root, agg)
        return 0

    if scratch.exists():
        shutil.rmtree(scratch)
    scratch.mkdir(parents=True)
    try:
        binary = Path(args.binary).resolve() if args.binary else build_binary(
            repo, args.profile, args.no_build
        )
        workspace = make_workspace(repo, scratch)
        debug_http = Path(args.debug_http) if args.debug_http else None
        if args.probe:
            standin = StandIn(scenario["model"], log_path=debug_http)
            env = child_env(scratch / "home", standin.base_url, "stand-in")
            recorder = Recorder(binary, workspace, env, COLS, ROWS, scenario["title"])
            try:
                recorder.start()
                standin.start()
                recorder.wait_idle()
                recorder.hold(1.0)
                print(recorder.screen.text())
            finally:
                recorder.close()
                standin.stop()
            return 0
        record(scenario, binary, workspace, scratch, cast_path, debug_http, args.seed, args.verbose)
        agg = ensure_agg(args.agg, not args.no_download)
        render(cast_path, out_dir, work_root, agg)
        return 0
    except TakeError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    finally:
        if not args.keep and scratch.exists():
            shutil.rmtree(scratch, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
