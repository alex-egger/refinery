#!/usr/bin/env python3
"""A session pointed at a server that never answers gives its request up at `reply_timeout`.

usage: smoke_timeout.py <binary> <scratch dir>

Reuses the terminal of smoke.py. The binary runs in a network namespace of its own, and in the
same namespace a server listens on the port the session's model is said to be at: it takes every
connection and says nothing. Before the deadline existed, the first request waited for good.
"""

import os
import sqlite3
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import smoke  # noqa: E402

# What listens in the namespace beside the binary: a socket that is bound, and whose connections
# are taken and never answered. The shell that becomes the binary starts it in the background.
DEAF_SERVER = """
import socket
listener = socket.socket()
listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
listener.bind(("127.0.0.1", {port}))
listener.listen(16)
held = []
while True:
    held.append(listener.accept()[0])
"""


def main() -> int:
    binary, scratch = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
    for name in ("home", "xdg-config", "xdg-data", "xdg-cache", "tmp", "ws", "logs"):
        os.makedirs(os.path.join(scratch, name), exist_ok=True)
    workspace = os.path.join(scratch, "ws")
    database = os.path.join(scratch, "xdg-data", "refinery", "memory.db")
    port = 18421
    deaf = os.path.join(scratch, "deaf.py")
    with open(deaf, "w") as file:
        file.write(DEAF_SERVER.format(port=port))
    with open(os.path.join(workspace, ".env.toml"), "w") as file:
        file.write("reply_timeout = 2\n")

    # The shell waits until the deaf server is listening, so that the first request is taken and
    # held rather than refused.
    ready = (
        f"import socket; socket.create_connection(('127.0.0.1', {port}), 0.5)"
    )
    argv = [
        "sh",
        "-c",
        # A namespace of its own has its loopback down until someone brings it up.
        f"ip link set lo up; python3 '{deaf}' & "
        f"until python3 -c \"{ready}\" 2>/dev/null; do sleep 0.1; done; exec '{binary}'",
    ]
    term = smoke.Terminal(
        scratch,
        workspace,
        argv,
        os.path.join(scratch, "logs", "timeout.txt"),
        env={"REFINERY_BASE_URL": f"http://127.0.0.1:{port}/v1"},
    )
    term.read_for(8.0)
    sent = time.time()
    os.write(term.fd, b"why is the gate red\r")
    shown = ""
    waited = None
    # Each ask hangs for the limit, and the backoffs between them grow: the last one is twelve
    # seconds. The turn fails for good at the end of them, and then the error's tip is drawn.
    while time.time() - sent < 75 and "reply_timeout" not in shown:
        shown = term.read_for(0.25)
        if "network transient" in shown and waited is None:
            waited = time.time() - sent
    if waited is None:
        waited = time.time() - sent
    shown += term.close()

    with sqlite3.connect(database) as db:
        kept = db.execute("select id, title from conversations").fetchall()
    checks = [
        (f"the first request was given up at the limit ({waited:.1f}s after it was sent)", 1.5 < waited < 6),
        ("the error is a network one", "network transient" in shown),
        ("its tip names reply_timeout", "reply_timeout" in shown),
        ("the interrupted conversation was kept", len(kept) == 1),
    ]
    for what, ok in checks:
        print(f"[{'PASS' if ok else 'FAIL'}] {what}")
    print(f"{sum(ok for _, ok in checks)} of {len(checks)} checks pass")
    return 0 if all(ok for _, ok in checks) else 1


if __name__ == "__main__":
    sys.exit(main())
