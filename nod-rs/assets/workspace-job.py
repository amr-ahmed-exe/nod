import os
import signal
import subprocess
import sys
import threading
import time

root, command, seconds, protect, kib, folder, copy = sys.argv[1:8]
LOG_BYTES = 4 * 1024 * 1024
TIMED_OUT = 124
STOPPED = 143

state = {"stopped": False, "forwarded": 0, "cut": False}
process = None


def kill_group():
    if process is None:
        return
    try:
        os.killpg(process.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass


def on_stop(signum, frame):
    state["stopped"] = True
    kill_group()


def say(text):
    sys.stdout.write(text + "\n")
    sys.stdout.flush()


def forward(stream):
    for chunk in iter(lambda: stream.read1(65536), b""):
        room = LOG_BYTES - state["forwarded"]
        if room <= 0:
            if not state["cut"]:
                state["cut"] = True
                say("\n[Output beyond %d MiB was dropped.]" % (LOG_BYTES // 1048576))
            continue
        piece = chunk[:room]
        sys.stdout.buffer.write(piece)
        sys.stdout.buffer.flush()
        state["forwarded"] += len(piece)


signal.signal(signal.SIGTERM, on_stop)
signal.signal(signal.SIGINT, on_stop)

if protect == "1":
    kept = subprocess.run(["/bin/sh", "-c", KEEP, "nod", kib, folder, copy], stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if kept.returncode != 0:
        say("Could not protect the workspace files, so the command did not run: " + kept.stdout.decode("utf-8", "replace")[:1000])
        sys.exit(125)

process = subprocess.Popen(
    ["/bin/sh", "-c", command],
    cwd=root,
    stdin=subprocess.DEVNULL,
    stdout=subprocess.PIPE,
    stderr=subprocess.STDOUT,
    start_new_session=True,
)
reader = threading.Thread(target=forward, args=(process.stdout,), daemon=True)
reader.start()
deadline = time.monotonic() + int(seconds)
code = None
while code is None:
    code = process.poll()
    if code is None and time.monotonic() >= deadline:
        kill_group()
        process.wait()
        code = TIMED_OUT
    elif code is None:
        time.sleep(0.2)
if state["stopped"]:
    code = STOPPED
elif code < 0:
    code = 128 - code
kill_group()
reader.join(5)

if protect == "1":
    restored = subprocess.run(["/bin/sh", "-c", RESTORE, "nod", folder, copy], stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    names = [line for line in restored.stdout.decode("utf-8", "replace").splitlines() if line]
    if names:
        say("[Nod put back %d file(s) this command removed: %s]" % (len(names), ", ".join(names)[:600]))
sys.exit(code)
