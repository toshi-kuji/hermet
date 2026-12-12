#!/usr/bin/env python3
# What each state of Worker::websockets puts into the built Worker (no Node.js, no Wrangler; nothing reaches Cloudflare):
#   python3 tests/modes.py
# It builds the site once per mode with hermet build and starts hermet dev on each build, on port 8804 (HERMET names
# the hermet executable; default: hermet on PATH). The code is the same in the four modes:
#  - default (WebSockets::Enabled) and stopped (WebSockets::DisabledKeepData): the Worker exports Hermet's two classes
#  - deleted (WebSockets::DeleteData) and unsaid (nothing said): the Worker exports neither, and is the same size in both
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

def built(mode):
    """Builds the mode. Returns the classes of Hermet's the Worker exports, and the size of its Wasm."""
    run = subprocess.run([HERMET, "build", "--mode", mode], cwd=SITE, capture_output=True)
    if run.returncode != 0:
        print(f"hermet build --mode {mode} failed:\n" + (run.stdout + run.stderr).decode("utf-8")[-3000:])
        sys.exit(1)
    with open(os.path.join(SITE, "build", "index.js"), encoding="utf-8") as f:
        exported = re.findall(r"(?m)^export const (\w+) =", f.read())
    return sorted(name for name in exported if name.startswith("Hermet")), os.path.getsize(os.path.join(SITE, "build", "index_bg.wasm"))

# What hermet dev says about the WebSocket routes of each mode (one line, or none)
SAID = {
    "default": "  WebSocket routes: on. ",
    "stopped": "  WebSocket routes: stopped in this mode (WebSockets::DisabledKeepData). ",
    "deleted": "  WebSocket routes: their data is deleted at a deploy (WebSockets::DeleteData). ",
    "unsaid": None,
}
sizes = {}
for mode, has_classes in [("default", True), ("stopped", True), ("deleted", False), ("unsaid", False)]:
    exported, sizes[mode] = built(mode)
    check(f"{mode}: the built Worker exports " + ("Hermet's two classes" if has_classes else "no class of Hermet's"), exported == (CLASSES if has_classes else []), exported)
    # The Worker starts on hermet dev: with the classes, workerd is given their namespaces and the two bindings
    with Dev(mode) as dev:
        answer = curl(B + "/classes")
        check(f"{mode}: the site's code was compiled " + ("with" if has_classes else "without") + " the classes", answer == ('"exported"' if has_classes else '"none"'), answer)
        lines = [line for line in dev.said().splitlines() if "WebSocket" in line]
        expected = SAID[mode]
        check(f"{mode}: hermet dev says " + ("the state of the routes" if expected else "nothing of WebSocket routes"), (len(lines) == 1 and lines[0].startswith(expected)) if expected else lines == [], lines)

check("deleted: the Worker is the size of a site that says nothing of WebSocket routes", sizes["deleted"] == sizes["unsaid"], sizes)
check("the two classes are code of their own: a Worker without them is smaller", sizes["unsaid"] < sizes["default"], sizes)

print("NG: %d" % ng if ng else "all OK")
sys.exit(1 if ng else 0)
