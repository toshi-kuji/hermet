#!/usr/bin/env python3
# The counter's storage across runs of hermet dev (no Node.js, no Wrangler; nothing reaches Cloudflare):
#   hermet build && python3 tests/kept.py
# It starts hermet dev itself, three times, on port 8803 (HERMET names the hermet executable; default: hermet on PATH).
#  1. --fresh: the number starts at 0; the form is sent twice
#  2. Started again without --fresh: the number is still 2 (the object's storage is on the disk, under .hermet/dev)
#  3. Started again with --fresh: the number is 0
import os, re, signal, subprocess, sys, tempfile, time
PORT = 8803
B = f"http://127.0.0.1:{PORT}"
HERMET = os.environ.get("HERMET", "hermet")
SITE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
ng = 0
def check(name, ok, extra=""):
    global ng
    ng += not ok
    print(("OK  " if ok else "NG  ") + name + ((" | " + str(extra)) if extra else ""))
def curl(*args):
    return subprocess.run(["curl", "-s", "--noproxy", "*", *args], capture_output=True).stdout.decode("utf-8")
def shown():
    found = re.findall(r"<p class=\"count\">Count: <strong>(\d+)</strong></p>", curl(B + "/"))
    return int(found[0]) if len(found) == 1 else None
def add():
    return curl("-o", "/dev/null", "-w", "%{http_code}", "-H", "origin: " + B, "-H", "content-type: application/x-www-form-urlencoded", "--data", "", B + "/")

class Dev:
    """One run of hermet dev: started with the build in place, stopped when the block ends."""
    def __init__(self, *extra):
        self.extra = extra
    def __enter__(self):
        self.log = tempfile.NamedTemporaryFile(mode="w+", suffix=".log")
        self.process = subprocess.Popen([HERMET, "dev", "--no-build", "--no-watch", "--port", str(PORT), *self.extra], cwd=SITE, stdout=self.log, stderr=subprocess.STDOUT)
        end = time.time() + 180
        while time.time() < end and self.process.poll() is None:
            self.log.seek(0)
            if re.search(r"(?m)^Ready", self.log.read()) and curl("-o", "/dev/null", "-w", "%{http_code}", B + "/") == "200":
                return self
            time.sleep(0.5)
        self.log.seek(0)
        print("hermet dev did not start:\n" + self.log.read()[-3000:])
        self.__exit__()
        sys.exit(1)
    def __exit__(self, *_):
        if self.process.poll() is None:
            self.process.send_signal(signal.SIGTERM)
            self.process.wait(timeout=60)
        self.log.close()

with Dev("--fresh"):
    check("--fresh: the number starts at 0", shown() == 0, shown())
    check("the form twice: 303 each", [add(), add()] == ["303", "303"])
    check("the page shows 2", shown() == 2, shown())
with Dev():
    check("started again: the number is still 2", shown() == 2, shown())
    check("and goes on from there: 3", add() == "303" and shown() == 3, shown())
with Dev("--fresh"):
    check("started again with --fresh: the number is 0", shown() == 0, shown())

print("NG: %d" % ng if ng else "all OK")
sys.exit(1 if ng else 0)
