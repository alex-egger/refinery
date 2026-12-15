#!/usr/bin/env python3
"""Drive the refinery terminal UI through a pty and check what `/resume` draws.

usage: smoke.py <binary> <scratch dir>

Everything the binary writes goes under the scratch directory: its home, its XDG directories
and the workspace it runs in. It runs in a network namespace of its own, so nothing it does
reaches any other machine, and the model it is pointed at is a closed port on this one.
"""

import fcntl
import os
import pty
import re
import select
import shutil
import signal
import sqlite3
import struct
import subprocess
import sys
import termios
import time

# What a terminal is told, taken out of what it was written, so that the words can be read.
TOLD = re.compile(
    r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07|\x1b[()][A-Za-z0-9]|\x1b[=>]"
)


def words(data: bytes) -> str:
    return TOLD.sub("", data.decode("utf-8", "replace"))


class Terminal:
    """One run of the binary, behind a pty of 45 rows and 140 columns."""

    def __init__(self, scratch: str, workspace: str, argv: list[str], log: str, env: dict | None = None):
        self.log = log
        self.out = b""
        env = {
            "PATH": os.environ.get("PATH", "/usr/bin"),
            "HOME": os.path.join(scratch, "home"),
            "XDG_CONFIG_HOME": os.path.join(scratch, "xdg-config"),
            "XDG_DATA_HOME": os.path.join(scratch, "xdg-data"),
            "XDG_CACHE_HOME": os.path.join(scratch, "xdg-cache"),
            "TMPDIR": os.path.join(scratch, "tmp"),
            "TERM": "xterm-256color",
            "LANG": "C.UTF-8",
            "COLUMNS": "140",
            "LINES": "45",
            # A key that is not one, so that the session is a hosted one and no model server
            # is started on this machine.
            "REFINERY_API_KEY": "not-a-key",
            "REFINERY_PROVIDER": "compatible",
            "REFINERY_BASE_URL": "http://127.0.0.1:9/v1",
        } | (env or {})
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.chdir(workspace)
            os.execvpe(
                "unshare", ["unshare", "--map-root-user", "--net", *argv], env
            )
            os._exit(127)
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 45, 140, 0, 0))

    def read_for(self, seconds: float) -> str:
        """What the binary wrote in the next `seconds`, or less once it is quiet."""
        end = time.time() + seconds
        quiet = time.time() + 1.5
        while time.time() < end and time.time() < quiet:
            ready, _, _ = select.select([self.fd], [], [], 0.2)
            if ready:
                try:
                    chunk = os.read(self.fd, 65536)
                except OSError:
                    break
                if not chunk:
                    break
                self.out += chunk
                quiet = time.time() + 1.5
                # The terminal is asked where its cursor is before the first frame is drawn.
                # A real one answers with a position report; this one says the last row.
                for _ in range(chunk.count(b"\x1b[6n")):
                    os.write(self.fd, b"\x1b[45;1R")
        return words(self.out)

    def type(self, text: str, wait: float = 3.0) -> str:
        """Type `text`, a line at a time, and read for `wait` seconds after each."""
        for line in text.split("\n"):
            for char in line:
                os.write(self.fd, char.encode())
                time.sleep(0.01)
            os.write(self.fd, b"\r")
            time.sleep(0.05)
        return self.read_for(wait)

    def alive(self) -> bool:
        try:
            os.kill(self.pid, 0)
        except ProcessLookupError:
            return False
        return True

    def close(self):
        """The way out, by the ways the terminal has, in order."""
        self.read_for(0.5)
        if self.alive():
            os.write(self.fd, b"/q\r")
            self.read_for(3.0)
        for _ in range(3):
            if not self.alive():
                break
            os.write(self.fd, b"\x03")
            self.read_for(1.0)
        for how in (signal.SIGTERM, signal.SIGKILL):
            if not self.alive():
                break
            os.kill(self.pid, how)
            time.sleep(0.5)
        try:
            os.waitpid(self.pid, 0)
        except ChildProcessError:
            pass
        os.close(self.fd)
        with open(self.log, "w") as file:
            file.write(words(self.out))
        return words(self.out)


def main() -> int:
    binary, scratch = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
    for name in ("home", "xdg-config", "xdg-data", "xdg-cache", "tmp", "ws", "logs"):
        os.makedirs(os.path.join(scratch, name), exist_ok=True)
    workspace = os.path.join(scratch, "ws")
    subprocess.run(["git", "init", "-q", workspace], check=True)
    database = os.path.join(scratch, "xdg-data", "refinery", "memory.db")

    def rows() -> list[tuple]:
        if not os.path.exists(database):
            return []
        with sqlite3.connect(database) as db:
            return db.execute(
                "select id, title, revision, mode, turns, tokens from conversations"
            ).fetchall()

    results = []

    def check(run: str, what: str, shown: str, *needles: str):
        missing = [needle for needle in needles if needle not in shown]
        results.append((run, what, not missing))
        mark = "PASS" if not missing else "FAIL"
        print(f"[{mark}] {run}: {what}", flush=True)
        for needle in missing:
            print(f"       not on screen: {needle!r}", flush=True)

    # 1. A turn that fails leaves a conversation behind.
    term = Terminal(scratch, workspace, [binary], os.path.join(scratch, "logs", "1.txt"))
    shown = term.read_for(6.0)
    # The splash is the first thing drawn; the rest of the screen follows when the boot is done.
    check("1 first turn", "the terminal came up", shown, "starting")
    shown = term.type("why is the gate red", wait=5.0)
    os.write(term.fd, b"\x03")
    shown = term.read_for(2.0)
    shown += term.close()
    kept = rows()
    print(f"       the file holds: {kept}", flush=True)
    results.append(("1 first turn", "one conversation was kept", len(kept) == 1))

    # 2. The list.
    term = Terminal(scratch, workspace, [binary], os.path.join(scratch, "logs", "2.txt"))
    term.read_for(6.0)
    shown = term.type("/resume", wait=3.0)
    shown += term.close()
    check("2 list", "the conversation is listed", shown, "#1 ", "gate red", "1 turn")

    # 3. Taken up again by its number, in the tab that is on screen.
    term = Terminal(scratch, workspace, [binary], os.path.join(scratch, "logs", "3.txt"))
    term.read_for(6.0)
    shown = term.type("/resume 1", wait=3.0)
    shown += term.close()
    check(
        "3 take up",
        "the conversation is back in the tab",
        shown,
        "resumed #1",
        "why is the gate red",
    )

    # 4. From the command line.
    term = Terminal(scratch, workspace, [binary, "resume", "1"], os.path.join(scratch, "logs", "4.txt"))
    shown = term.read_for(8.0)
    shown += term.close()
    check(
        "4 refinery resume",
        "the state takes the conversation up",
        shown,
        "resumed #1",
        "why is the gate red",
    )

    # 5. The newest, then forgotten.
    term = Terminal(scratch, workspace, [binary], os.path.join(scratch, "logs", "5.txt"))
    term.read_for(6.0)
    shown = term.type("/resume latest", wait=3.0)
    check("5 latest", "the newest one is taken up", shown, "resumed #1")
    shown = term.type("/resume forget 1", wait=3.0)
    check("5 forget", "the list says it was forgotten", shown, "forgot #1")
    shown = term.type("/resume", wait=3.0)
    shown += term.close()
    check("5 after", "the list is empty", shown, "none yet")
    results.append(("5 after", "the file holds none", rows() == []))

    # 6. In a tab that has said something, the conversation gets a tab of its own.
    term = Terminal(scratch, workspace, [binary], os.path.join(scratch, "logs", "6.txt"))
    term.read_for(6.0)
    shown = term.type("a prompt of this tab", wait=3.0)
    os.write(term.fd, b"\x03")
    term.read_for(2.0)
    kept = rows()
    print(f"       the file holds: {kept}", flush=True)
    results.append(("6 own tab", "one conversation was kept", len(kept) == 1))
    number = str(kept[0][0]) if kept else "0"
    shown = term.type(f"/resume {number}", wait=3.0)
    check("6 own tab", "it was taken up", shown, f"resumed #{number}")
    shown = term.type("/tabs", wait=3.0)
    shown += term.close()
    # The title of the conversation is on the tab that was made for it, beside the first tab's.
    check("6 own tab", "a tab of its own was made", shown, "a prompt of this tab")

    # 7. With the switch off, the list still shows what was saved, and nothing more is written.
    with open(os.path.join(workspace, ".env.toml"), "w") as file:
        file.write("[memory]\nconversations = false\n")
    before = rows()
    term = Terminal(scratch, workspace, [binary], os.path.join(scratch, "logs", "7.txt"))
    term.read_for(6.0)
    shown = term.type("/resume", wait=3.0)
    check(
        "7 switch off",
        "the list says that none is being saved",
        shown,
        f"#{number} ",
        "no conversation is saved in this run",
    )
    shown = term.type(f"/resume {number}", wait=3.0)
    check("7 switch off", "it is taken up all the same", shown, f"resumed #{number}")
    shown = term.type("and this is not kept", wait=3.0)
    os.write(term.fd, b"\x03")
    shown = term.read_for(2.0)
    shown += term.close()
    results.append(("7 switch off", "the file holds what it held", rows() == before))

    # 8. What the command line says it would do.
    for argument, command in (("7", "/resume 7"), (None, "/resume")):
        argv = [binary, "resume", *([argument] if argument else []), "--dry-run"]
        said = subprocess.run(
            ["unshare", "--map-root-user", "--net", *argv],
            cwd=workspace,
            env={**os.environ, "REFINERY_API_KEY": "not-a-key"},
            capture_output=True,
            text=True,
        ).stdout
        check("8 dry run", f"`{command}` is what it pre-runs", said, command)
    os.remove(os.path.join(workspace, ".env.toml"))

    failed = [f"{run}: {what}" for run, what, ok in results if not ok]
    print(f"\n{len(results) - len(failed)} of {len(results)} checks pass")
    for line in failed:
        print(f"  failed: {line}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
