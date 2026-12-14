#!/usr/bin/env python3
"""A turn that ends in a tab that is not on screen rings the bell, and the title says what waits.

usage: smoke_bell.py <binary> <scratch dir>

Reuses the terminal of smoke.py. The binary runs in a network namespace of its own, and in the
same namespace a chat-completions server answers on the port the session's model is said to be
at, so the reply is a real one and lands while the first tab is on screen. One run with the bell
on: a bell byte and an unread count in the window title when the answer lands, and the title back
to the application's name once the tab is taken up. One run with `[tui] bell = false`: the tab is
counted all the same, and not one byte is written to the terminal for it.
"""

import os
import re
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import smoke  # noqa: E402

# What listens in the namespace beside the binary, answering a chat completion `delay` after it
# is asked, so the second tab can be left behind first. A turn asks the model for an event
# stream and refuses a reply that is not one, so the answer is one, shaped as an OpenAI-shaped
# server sends it: a frame with the reply and its finish reason, then the end of the stream.
FAKE_SERVER = """
import socket
import time

DELAY = {delay}
ANSWER = (
    'data: {{"id":"chatcmpl-1","object":"chat.completion.chunk","created":1700000000,"model":"m",'
    '"choices":[{{"index":0,"delta":{{"role":"assistant","content":"fine"}},'
    '"finish_reason":"stop"}}],"usage":{{"prompt_tokens":1,"completion_tokens":1,'
    '"total_tokens":2}}}}\\n\\n'
    'data: [DONE]\\n\\n'
).encode()

listener = socket.socket()
listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
listener.bind(("127.0.0.1", {port}))
listener.listen(16)
while True:
    stream = listener.accept()[0]
    stream.recv(65536)
    time.sleep(DELAY)
    head = (
        "HTTP/1.1 200 OK\\r\\nContent-Type: text/event-stream\\r\\nCache-Control: no-cache\\r\\n"
        f"Content-Length: {{len(ANSWER)}}\\r\\nConnection: close\\r\\n\\r\\n"
    ).encode()
    stream.sendall(head + ANSWER)
    stream.close()
"""

# The notice, as the terminal is told it: the bell byte, then one OSC 0 title with the count
# (the middle dot is two UTF-8 bytes in the title).
NOTICE = re.compile(rb"\x07\x1b\]0;refinery \xc2\xb7 (\d+) unread\x07")
# The title once the unread mark is cleared: the application's name alone.
RESTORED = re.compile(rb"\x1b\]0;refinery\x07")

PORT = 18471
# How long the server holds an answer back: longer than the tab needs to be left behind, short
# enough that the whole check is quick.
DELAY = 3.0


def run_tab_turn(scratch: str, binary: str, bell_on: bool) -> bytes:
    """One session: a second tab asks and is left behind, and its answer lands in the background.

    Returns the raw bytes the terminal was told from the moment the boot was over, so what the
    notice and the switches wrote can be told apart in them.
    """
    workspace = os.path.join(scratch, "ws")
    with open(os.path.join(workspace, ".env.toml"), "w") as file:
        file.write("[tui]\nbell = false\n" if not bell_on else "")

    fake = os.path.join(scratch, "fake.py")
    with open(fake, "w") as file:
        file.write(FAKE_SERVER.format(delay=DELAY, port=PORT))
    # The shell waits until the server is listening, so the binary is never refused a socket.
    ready = f"import socket; socket.create_connection(('127.0.0.1', {PORT}), 0.5)"
    argv = [
        "sh",
        "-c",
        # A namespace of its own has its loopback down until someone brings it up.
        f"ip link set lo up; python3 '{fake}' & "
        f"until python3 -c \"{ready}\" 2>/dev/null; do sleep 0.1; done; exec '{binary}'",
    ]
    name = "bell-on" if bell_on else "bell-off"
    term = smoke.Terminal(
        scratch,
        workspace,
        argv,
        os.path.join(scratch, "logs", f"{name}.txt"),
        env={"REFINERY_BASE_URL": f"http://127.0.0.1:{PORT}/v1"},
    )
    term.read_for(8.0)
    before = len(term.out)
    # A second tab asks, and is left behind before the answer can land: the turn finishes there
    # while the first tab is on screen.
    term.type("/tabnew", wait=2.0)
    term.type("a prompt of the second tab", wait=1.0)
    term.type("/tabprev", wait=1.0)
    # The answer is given about half a minute; the count on the tab strip says it landed.
    deadline = time.time() + 30.0
    while time.time() < deadline and "+1" not in smoke.words(term.out):
        term.read_for(0.5)
    told = term.out[before:]
    if bell_on:
        # Taking the tab up clears its unread mark, and the title goes back with it.
        term.type("/tabnext", wait=2.0)
        told = term.out[before:]
    term.close()
    return told


def main() -> int:
    binary, scratch = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
    for name in ("home", "xdg-config", "xdg-data", "xdg-cache", "tmp", "ws", "logs"):
        os.makedirs(os.path.join(scratch, name), exist_ok=True)

    told_on = run_tab_turn(scratch, binary, bell_on=True)
    told_off = run_tab_turn(scratch, binary, bell_on=False)

    notice = NOTICE.search(told_on)
    after_notice = told_on[notice.end():] if notice else b""
    checks = [
        (
            "the bell rings when the answer lands, with 1 unread in the title",
            notice is not None and notice.group(1) == b"1",
        ),
        (
            "the title goes back to the name when the tab is taken up",
            RESTORED.search(after_notice) is not None,
        ),
        (
            "with the bell off, not one bell byte arrives",
            b"\x07" not in told_off,
        ),
        (
            "with the bell off, the tab is counted all the same",
            "+1" in smoke.words(told_off),
        ),
        # Anything that lands in a tab rings its bell, an error as much as a reply. So the
        # reply has to be on the tab's screen, and no error.
        (
            "the tab's turn ended in a reply, not an error",
            "llm request error" not in smoke.words(told_on),
        ),
    ]
    for what, ok in checks:
        print(f"[{'PASS' if ok else 'FAIL'}] {what}")
    print(f"{sum(ok for _, ok in checks)} of {len(checks)} checks pass")
    return 0 if all(ok for _, ok in checks) else 1


if __name__ == "__main__":
    sys.exit(main())
