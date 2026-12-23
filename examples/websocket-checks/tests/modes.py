#!/usr/bin/env python3
# What each state of Worker::websockets puts into the built Worker, and what the build says of the routes the site's
# code registers (no Node.js, no Wrangler; nothing reaches Cloudflare):
#   python3 tests/modes.py
# It builds the site per mode with hermet build and starts hermet dev on the builds, on port 8804 (HERMET names the
# hermet executable; default: hermet on PATH). The code is the same in the five modes:
#  - default (WebSockets::Enabled) and stopped (WebSockets::DisabledKeepData): the Worker exports Hermet's two classes,
#    and the build of "stopped" names the routes that are stopped
#  - deleted (WebSockets::DeleteData) and unsaid (nothing said): the build stops, naming the mode and the routes. Built
#    without the routes (WEBSOCKET_CHECKS=no-routes), the Worker exports neither class and is the same size in both
#  - record (Worker::revocation_record, nothing said of the routes): the build stops with the routes in the code, as
#    in unsaid. Built without them, the Worker exports the record's class alone, and is smaller than one with the two
# An ID registered at two places in the code stops the build too; a constant that nothing registers is not a route.
import os, re, signal, subprocess, sys, tempfile, time
PORT = 8804
B = f"http://127.0.0.1:{PORT}"
HERMET = os.environ.get("HERMET", "hermet")
SITE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
CLASSES = ["HermetWebSocketRegistry", "HermetWebSocketRoom"]
ng = 0
def check(name, ok, extra=""):
    global ng
    ng += not ok
    print(("OK  " if ok else "NG  ") + name + ((" | " + str(extra)) if extra else ""))
def curl(*args):
    return subprocess.run(["curl", "-s", "--noproxy", "*", *args], capture_output=True).stdout.decode("utf-8")

class Dev:
    """One run of hermet dev on the build in place: started for a mode, stopped when the block ends."""
    def __init__(self, mode):
        self.mode = mode
    def __enter__(self):
        self.log = tempfile.NamedTemporaryFile(mode="w+", suffix=".log")
        self.process = subprocess.Popen([HERMET, "dev", "--no-build", "--no-watch", "--fresh", "--mode", self.mode, "--port", str(PORT)], cwd=SITE, stdout=self.log, stderr=subprocess.STDOUT)
        end = time.time() + 180
        while time.time() < end and self.process.poll() is None:
            if re.search(r"(?m)^Ready", self.said()) and curl("-o", "/dev/null", "-w", "%{http_code}", B + "/classes") == "200":
                return self
            time.sleep(0.5)
        print("hermet dev did not start:\n" + self.said()[-3000:])
        self.__exit__()
        sys.exit(1)
    def said(self):
        self.log.seek(0)
        return self.log.read()
    def __exit__(self, *_):
        if self.process.poll() is None:
            self.process.send_signal(signal.SIGTERM)
            self.process.wait(timeout=60)
        self.log.close()

def hermet_build(mode, shape=None):
    """One hermet build of the mode, with the code in another shape when one is named. Returns the run."""
    env = dict(os.environ)
    env.pop("WEBSOCKET_CHECKS", None)
    if shape:
        env["WEBSOCKET_CHECKS"] = shape
    run = subprocess.run([HERMET, "build", "--mode", mode], cwd=SITE, capture_output=True, env=env)
    run.said = (run.stdout + run.stderr).decode("utf-8")
    return run

def built(mode, shape=None):
    """Builds the mode. Returns the classes of Hermet's the Worker exports, the size of its Wasm, and what the build said."""
    run = hermet_build(mode, shape)
    if run.returncode != 0:
        print(f"hermet build --mode {mode} failed:\n" + run.said[-3000:])
        sys.exit(1)
    with open(os.path.join(SITE, "build", "index.js"), encoding="utf-8") as f:
        exported = re.findall(r"(?m)^export const (\w+) =", f.read())
    return sorted(name for name in exported if name.startswith("Hermet")), os.path.getsize(os.path.join(SITE, "build", "index_bg.wasm")), run.said

def stops(name, mode, shape, *expected):
    """The build of the mode stops, and says each of the expected lines."""
    run = hermet_build(mode, shape)
    errors = [line for line in run.said.splitlines() if line.startswith("error [build.websocket_route]")]
    ok = run.returncode == 1 and "No build record was written" in run.said and not os.path.exists(os.path.join(SITE, ".hermet", "build-record.json"))
    check(f"{name}: the build stops", ok, "" if ok else run.said[-1500:])
    ok = len(errors) == len(expected) and all(any(e in line for line in errors) for e in expected)
    check(f"{name}: it says why", ok, "" if ok else errors)

# What hermet dev says about the WebSocket routes of each mode (one line, or none)
SAID = {
    "default": "  WebSocket routes: on. ",
    "stopped": "  WebSocket routes: stopped in this mode (WebSockets::DisabledKeepData). ",
    "deleted": "  WebSocket routes: their data is deleted at a deploy (WebSockets::DeleteData). ",
    "unsaid": None,
    "record": None,
}
# ... and about the record of revocations, in the one mode that has it without the routes
RECORD = "  Record of revocations: on (RevocationRecord::Enabled). "
STOPPED = "Stopped in mode stopped (WebSockets::DisabledKeepData): the WebSocket routes brake-per-client, brake-per-route, exact-per-client, exact-per-route, limited, limited-exact, members, rooms, text. "
sizes = {}
# The routes are in the code in the two modes that keep the classes; the others are built without them
for mode, has_classes in [("default", True), ("stopped", True), ("deleted", False), ("unsaid", False), ("record", False)]:
    exported, sizes[mode], said = built(mode, None if has_classes else "no-routes")
    if mode == "record":
        check("record: the built Worker exports the record's class alone", exported == CLASSES[:1], exported)
    else:
        check(f"{mode}: the built Worker exports " + ("Hermet's two classes" if has_classes else "no class of Hermet's"), exported == (CLASSES if has_classes else []), exported)
    # A stop that is written is a choice: the build goes on and names the routes. NOWHERE, a constant nothing registers, is not one
    notes = [line for line in said.splitlines() if "WebSocket" in line]
    check(f"{mode}: the build says " + ("which routes are stopped" if mode == "stopped" else "nothing of the routes"), (len(notes) == 1 and notes[0].startswith(STOPPED)) if mode == "stopped" else notes == [], notes)
    # The Worker starts on hermet dev: with the classes, workerd is given their namespaces
    with Dev(mode) as dev:
        answer = curl(B + "/classes")
        if mode == "record":
            check("record: the site's code was compiled with the record's class alone", answer == '"record"', answer)
        else:
            check(f"{mode}: the site's code was compiled " + ("with" if has_classes else "without") + " the classes", answer == ('"exported"' if has_classes else '"none"'), answer)
        lines = [line for line in dev.said().splitlines() if line.startswith("  Record of revocations:")]
        check(f"{mode}: hermet dev says " + ("that the record of revocations is on" if mode == "record" else "nothing of a record of revocations"), (len(lines) == 1 and lines[0].startswith(RECORD)) if mode == "record" else lines == [], lines)
        lines = [line for line in dev.said().splitlines() if line.startswith("  WebSocket routes:")]
        expected = SAID[mode]
        check(f"{mode}: hermet dev says " + ("the state of the routes" if expected else "nothing of WebSocket routes"), (len(lines) == 1 and lines[0].startswith(expected)) if expected else lines == [], lines)

check("deleted: the Worker is the size of a site that says nothing of WebSocket routes", sizes["deleted"] == sizes["unsaid"], sizes)
check("the two classes are code of their own: a Worker without them is smaller", sizes["unsaid"] < sizes["default"], sizes)
check("the record alone: more than a Worker without it, and less than one with the routes' code", sizes["unsaid"] < sizes["record"] < sizes["default"], sizes)

# --- The routes in the code against the mode's state: the build stops before a record is written ---------------------
ROUTES = "the site's code registers WebSocket routes (brake-per-client, brake-per-route, exact-per-client, exact-per-route, limited, limited-exact, members, rooms, text), and "
stops("unsaid, with the routes in the code", "unsaid", None, ROUTES + "mode unsaid says nothing of WebSocket routes. Write the state on the mode's Worker")
stops("deleted, with the routes in the code", "deleted", None, ROUTES + "mode deleted deletes what their rooms stored (WebSockets::DeleteData). Take the routes out of the manifest")
stops("record, with the routes in the code: the record does not turn the routes on", "record", None, ROUTES + "mode record says nothing of WebSocket routes. Write the state on the mode's Worker")
# --- An ID at two places in the code -----------------------------------------------------------------------------
TWICE = 'the WebSocket route ID "rooms" is registered at 2 places in the site\'s code'
stops("one constant registered at two places", "default", "same-constant-twice", TWICE)
stops("two constants with one ID, both registered", "default", "same-id-twice", TWICE)
stops("an ID at two places, in a mode that says nothing", "unsaid", "same-id-twice", TWICE, ROUTES + "mode unsaid says nothing")
# hermet dev builds as hermet build does: it does not start on such a build
run = subprocess.run([HERMET, "dev", "--no-watch", "--mode", "unsaid", "--port", str(PORT)], cwd=SITE, capture_output=True, timeout=600)
said = (run.stdout + run.stderr).decode("utf-8")
ok = run.returncode == 1 and ROUTES + "mode unsaid says nothing" in said and "Nothing was started" in said
check("unsaid, with the routes in the code: hermet dev does not start", ok, "" if ok else said[-1500:])

print("NG: %d" % ng if ng else "all OK")
sys.exit(1 if ng else 0)
