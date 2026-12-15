#!/usr/bin/env python3
"""The window with a session behind it: a prompt goes in, a call is answered, the turn is watched.

usage: smoke_gui.py <binary> <scratch dir>

The window binary runs the way the terminal checks run theirs: in a network namespace of its
own, under a home and XDG directories of its own, with a key that is not one. In the same
namespace a chat-completions server answers on the port the session's model is said to be at.
A turn always asks for an event stream, so the server answers with one: to the session's first
request a call of the shell tool, to the next a reply. Nobody is at the window. `--drive` takes
the steps a person at it would take (send a prompt, answer the call with "once", quit), and
everything the loop tells the window is on standard output; the check reads that.

A third window takes at the window itself what a person does there: types a prompt into the
composer and sends it with Enter, clicks the answer to the call it leads to, and sends a second
prompt with the Send button. Those go in through the page's own handlers, as a keypress and a
click bring them to it; the others go around them, straight into the loop. The window really
opens, for a few seconds each time, on the desktop of whoever runs this. What the check still
cannot see is the window system's own part: whether the keys and clicks of a keyboard and a
pointer reach the renderer as the events this check hands it.
"""

import json
import os
import signal
import subprocess
import sys
import time

PORT = 18472
# How long the whole run may take. A driven run gives up on its own after two minutes of waiting
# for what a step needs, and then ends the session.
LIMIT = 150.0

PROMPT = "run echo hi through the shell"
AGAIN = "and what did it say"
REPLY = "the command said: hi"


def event(delta: dict, finish: str, identifier: str, usage: dict) -> str:
    """One frame of an event stream, as an OpenAI chat completions endpoint sends it."""
    chunk = {
        "id": identifier,
        "object": "chat.completion.chunk",
        "created": 1700000000,
        "model": "m",
        "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
        "usage": usage,
    }
    return f"data: {json.dumps(chunk)}\n\ndata: [DONE]\n\n"


# The turn's two answers: the call, whole in one frame, and then the reply.
CALL = event(
    {
        "role": "assistant",
        "tool_calls": [
            {
                "index": 0,
                "id": "call-1",
                "type": "function",
                "function": {"name": "shell", "arguments": json.dumps({"command": "echo hi"})},
            }
        ],
    },
    "tool_calls",
    "chatcmpl-1",
    {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15},
)
ANSWER = event(
    {"role": "assistant", "content": REPLY},
    "stop",
    "chatcmpl-2",
    {"prompt_tokens": 20, "completion_tokens": 6, "total_tokens": 26},
)

# What listens in the namespace beside the binary.
FAKE_SERVER = '''
import json
import socket

PORT = __PORT__
CALL = __CALL__
ANSWER = __ANSWER__


def answer(request):
    """A request for the shell tool that has no result of it yet is the turn's first ask."""
    try:
        body = json.loads(request)
    except ValueError:
        return ANSWER
    names = [
        tool["function"]["name"]
        for tool in body.get("tools", [])
        if isinstance(tool, dict) and "function" in tool
    ]
    answered = any(message.get("role") == "tool" for message in body.get("messages", []))
    return ANSWER if answered or "shell" not in names else CALL


def read_request(stream):
    """The headers and then the body, whole: the session's first request is tens of kilobytes."""
    data = b""
    while b"\\r\\n\\r\\n" not in data:
        piece = stream.recv(65536)
        if not piece:
            return b""
        data += piece
    head, _, rest = data.partition(b"\\r\\n\\r\\n")
    size = 0
    for line in head.split(b"\\r\\n"):
        name, _, value = line.partition(b":")
        if name.strip().lower() == b"content-length":
            size = int(value.strip())
    while len(rest) < size:
        piece = stream.recv(65536)
        if not piece:
            break
        rest += piece
    return rest


listener = socket.socket()
listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
listener.bind(("127.0.0.1", PORT))
listener.listen(16)
print("the fake server is listening", flush=True)
while True:
    stream = listener.accept()[0]
    request = read_request(stream)
    body = answer(request).encode()
    head = (
        "HTTP/1.1 200 OK\\r\\nContent-Type: text/event-stream\\r\\nCache-Control: no-cache\\r\\n"
        f"Content-Length: {len(body)}\\r\\nConnection: close\\r\\n\\r\\n"
    ).encode()
    stream.sendall(head + body)
    stream.close()
'''

def environment(scratch: str) -> dict:
    """The terminal checks' environment, and what a window needs to find its display."""
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin"),
        "HOME": os.path.join(scratch, "home"),
        "XDG_CONFIG_HOME": os.path.join(scratch, "xdg-config"),
        "XDG_DATA_HOME": os.path.join(scratch, "xdg-data"),
        "XDG_CACHE_HOME": os.path.join(scratch, "xdg-cache"),
        "TMPDIR": os.path.join(scratch, "tmp"),
        "LANG": "C.UTF-8",
        # A key that is not one, so that the session is a hosted one and no model server is
        # started on this machine.
        "REFINERY_API_KEY": "not-a-key",
        "REFINERY_PROVIDER": "compatible",
        "REFINERY_BASE_URL": f"http://127.0.0.1:{PORT}/v1",
    }
    for name in ("WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "DISPLAY", "XDG_SESSION_TYPE"):
        if os.environ.get(name):
            env[name] = os.environ[name]
    return env


def session(binary: str, scratch: str, name: str, steps: str) -> tuple[int | None, str]:
    """One window with a session behind it, driven by `steps`. Returns how it ended and its log."""
    fake = os.path.join(scratch, f"fake-{name}.py")
    server = FAKE_SERVER
    for mark, value in (
        ("__PORT__", str(PORT)),
        ("__CALL__", repr(CALL)),
        ("__ANSWER__", repr(ANSWER)),
    ):
        server = server.replace(mark, value)
    with open(fake, "w") as file:
        file.write(server)
    drive = os.path.join(scratch, f"steps-{name}.txt")
    with open(drive, "w") as file:
        file.write(steps)
    # The shell waits until the server is listening, so the session is never refused a socket.
    ready = f"import socket; socket.create_connection(('127.0.0.1', {PORT}), 0.5)"
    script = (
        # A namespace of its own has its loopback down until someone brings it up.
        f"ip link set lo up; python3 '{fake}' & "
        f"until python3 -c \"{ready}\" 2>/dev/null; do sleep 0.1; done; "
        f"exec '{binary}' --drive '{drive}'"
    )

    log = os.path.join(scratch, "logs", f"{name}.txt")
    with open(log, "w") as out:
        run = subprocess.Popen(
            ["unshare", "--map-root-user", "--net", "sh", "-c", script],
            cwd=os.path.join(scratch, "ws"),
            env=environment(scratch),
            stdout=out,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        try:
            code = run.wait(timeout=LIMIT)
        except subprocess.TimeoutExpired:
            # Only what this check started: its own session, and nothing by name.
            os.killpg(run.pid, signal.SIGKILL)
            run.wait()
            code = None
    with open(log) as file:
        said = file.read()
    print(f"== {name}: exit {code}", flush=True)
    print(said.rstrip(), flush=True)
    return code, said


def order(said: str, *needles: str) -> bool:
    """Whether each line is in the log, each after the one before it."""
    at = -1
    for needle in needles:
        found = said.find(needle, at + 1)
        if found < 0:
            print(f"       not in the log, or out of order: {needle!r}", flush=True)
            return False
        at = found
    return True


def main() -> int:
    binary, scratch = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
    for name in ("home", "xdg-config", "xdg-data", "xdg-cache", "tmp", "ws", "logs"):
        os.makedirs(os.path.join(scratch, name), exist_ok=True)
    workspace = os.path.join(scratch, "ws")
    subprocess.run(["git", "init", "-q", workspace], check=True)

    checks = []

    # 1. A prompt goes in, the call it leads to is answered, the turn is watched, and the session
    #    is ended the way the terminal's `/q` ends it.
    started = time.time()
    # Before `/q` the driver stays a moment at the window, the way a person does once the turn has
    # landed: the side is told of the saved conversations then, a moment after a turn ends.
    code, said = session(
        binary,
        scratch,
        "answer-and-quit",
        f"# A prompt, the answer to the call it leads to, and the way out.\n{PROMPT}\n--answer y\n--quit\n",
    )
    checks += [
        ("1 answer-and-quit: the window came up", "refinery-gui: page mounted" in said),
        ("1 answer-and-quit: the session is up and idle", "gui: idle" in said),
        (
            "1 answer-and-quit: the prompt went in and was committed",
            order(said, f'gui: send "{PROMPT}"', f'gui: item user "{PROMPT}"'),
        ),
        (
            "1 answer-and-quit: the model's call was shown and waited for an answer",
            order(
                said,
                "gui: turn started",
                "gui: item tool_call shell",
                "gui: approval shell wants to run: echo hi",
            ),
        ),
        (
            "1 answer-and-quit: the answer was taken and the command ran",
            order(said, "gui: answer Once", "gui: approval gone", "gui: item tool_result shell ok "),
        ),
        (
            "1 answer-and-quit: the reply and the turn's closing line were shown",
            order(said, "gui: item assistant", "gui: item footer", "gui: idle"),
        ),
        (
            "1 answer-and-quit: the side was told of the conversation the store saved",
            order(said, "gui: item footer", "gui: 1 conversations saved", "gui: quit"),
        ),
        ("1 answer-and-quit: the session was ended as asked", order(said, "gui: quit") and code == 0),
    ]

    # 2. The window is closed while a call waits for its answer: the call is refused, and the
    #    session ends with the window.
    code, said = session(
        binary,
        scratch,
        "close-while-waiting",
        f"# The call is left waiting, and the window is closed on it.\n{PROMPT}\n--wait 2\n--close\n",
    )
    checks += [
        ("2 close-while-waiting: the window came up", "refinery-gui: page mounted" in said),
        (
            "2 close-while-waiting: a call was waiting when the window was closed",
            order(said, "gui: approval shell wants to run: echo hi", "gui: close"),
        ),
        (
            "2 close-while-waiting: the call was refused for the closed window",
            order(said, "gui: close", "gui: approval gone"),
        ),
        ("2 close-while-waiting: the session ended with the window", code == 0),
    ]

    # 3. By hand, at the window itself: a prompt typed and sent with Enter, the call's answer
    #    clicked, a second prompt sent with the Send button. Each goes in through the page's own
    #    handlers and its channel to the loop, where on 14 December 2026 every one of them was
    #    found wired to a channel with nobody at the other end.
    code, said = session(
        binary,
        scratch,
        "at-the-window",
        "# Typed, sent with Enter, answered with a click, sent with the button.\n"
        f"--type {PROMPT}\n--press Enter\n"
        "--click button.answer.yes\n"
        f"--type {AGAIN}\n--click button.send\n--quit\n",
    )
    checks += [
        ("3 at-the-window: the window came up", "refinery-gui: page mounted" in said),
        ("3 at-the-window: the session is up and idle", "gui: idle" in said),
        (
            "3 at-the-window: the prompt was typed and Enter sent it",
            order(
                said,
                f'gui: type "{PROMPT}"',
                "gui: press Enter",
                "refinery-gui: at the window Enter: true",
                f'gui: item user "{PROMPT}"',
            ),
        ),
        (
            "3 at-the-window: the model's call was shown and waited for an answer",
            order(said, "gui: turn started", "gui: approval shell wants to run: echo hi"),
        ),
        # The page says of the click before the driver has heard of the call: it is told first.
        (
            "3 at-the-window: the call's answer was clicked, and the command ran",
            order(
                said,
                'refinery-gui: at the window Click("button.answer.yes"): true',
                "gui: approval gone",
                "gui: item tool_result shell ok ",
            ),
        ),
        (
            "3 at-the-window: the reply and the turn's closing line were shown",
            order(said, "gui: approval gone", "gui: item assistant", "gui: item footer", "gui: idle"),
        ),
        (
            "3 at-the-window: a second prompt was typed and the Send button sent it",
            order(
                said,
                f'gui: type "{AGAIN}"',
                'refinery-gui: at the window Click("button.send"): true',
                f'gui: item user "{AGAIN}"',
                "gui: item assistant",
            ),
        ),
        ("3 at-the-window: the session was ended as asked", order(said, "gui: quit") and code == 0),
    ]

    failed = [what for what, ok in checks if not ok]
    for what, ok in checks:
        print(f"[{'PASS' if ok else 'FAIL'}] {what}")
    took = time.time() - started
    print(f"\n{len(checks) - len(failed)} of {len(checks)} checks pass, in {took:.1f}s")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
