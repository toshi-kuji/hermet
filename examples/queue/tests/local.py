#!/usr/bin/env python3
# The queue sample served by hermet dev (no Node.js, no Wrangler; nothing reaches Cloudflare):
#   hermet build --mode local && sh ../../scripts/with-hermet-dev.sh 8796 / local python3 tests/local.py
# (python3 tests/local.py [base URL]; default http://127.0.0.1:8796). Run it on fresh local storage (--fresh, as the
# script above does). HERMET names the hermet executable (default: hermet on PATH).
#  1. The form with "both": 303 to /, at once. One batch holds a job that succeeds and one that fails: the first is
#     done after 1 delivery; only the second is delivered again, 3 times in all (max_retries 2), then it is in the
#     dead letter queue, where the second consumer marks it as given up. The page shows both
#  2. A value the form does not have: 400, and no job. From another site: 403, and no job
#  3. hermet dev queue: a message put in by hand is handled by the consumer (exit 0); one for a job that fails ends in
#     the dead letter queue (exit 1, with the number of deliveries); one that does not fit the consumer's type is
#     retried and ends there too; a name that is not a consumer, and a message that is not JSON, are refused
#  4. The table keeps the latest 20 jobs
import json, os, re, subprocess, sys, time
B = (sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:8796").rstrip("/")
HERMET = os.environ.get("HERMET", "hermet")
SITE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
ng = 0
def check(name, ok, extra=""):
    global ng
    ng += not ok
    print(("OK  " if ok else "NG  ") + name + ((" | " + str(extra)) if extra else ""))
def post(choice, origin=None):
    cmd = ["curl", "-s", "--noproxy", "*", "-D", "-", "-o", "/dev/null", "-w", "__S__%{http_code}", "-H", "origin: " + (origin or B),
           "-H", "content-type: application/x-www-form-urlencoded", "--data", "jobs=" + choice, B + "/"]
    out = subprocess.run(cmd, capture_output=True).stdout.decode("utf-8")
    head, status = out.rsplit("__S__", 1)
    return int(status), {k.lower(): v.strip() for k, v in re.findall(r"(?m)^([A-Za-z-]+): (.*)$", head)}
def hermet(*args):
    r = subprocess.run([HERMET, "dev", *args, "--mode", "local"], cwd=SITE, capture_output=True)
    return r.returncode, r.stdout.decode("utf-8") + r.stderr.decode("utf-8")
def jobs():
    code, out = hermet("d1", "LOG", "SELECT id, kind, state, deliveries FROM jobs ORDER BY id")
    return [(r["id"], r["kind"], r["state"], r["deliveries"]) for r in json.loads(out)[0]["results"]] if code == 0 else None
def settled(want, seconds=20):
    # The consumers run after the form's response: wait for the table to say what is expected
    end = time.time() + seconds
    while time.time() < end:
        now = jobs()
        if now == want:
            return now
        time.sleep(0.2)
    return jobs()
def page():
    return subprocess.run(["curl", "-s", "--noproxy", "*", B + "/"], capture_output=True).stdout.decode("utf-8")

check("fresh local storage: no job yet", jobs() == [], jobs())

# 1. One batch with a job that succeeds and one that fails
s, h = post("both")
check("both: 303 to /", s == 303 and h.get("location") == "/", f"{s} {h.get('location')}")
want = [(1, "succeeds", "done", 1), (2, "fails", "given up", 3)]
now = settled(want)
check("the job that succeeds: done after 1 delivery; the one that fails: 3 deliveries, then given up", now == want, now)
html = page()
check("the page shows both, the latest first",
      re.findall(r'<tr data-state="([^"]*)"><td>(\d+)</td><td>(\w+)</td><td><span class="state">([^<]*)</span></td><td>(\d+)</td></tr>', html)
      == [("given up", "2", "fails", "Given up", "3"), ("done", "1", "succeeds", "Done", "1")])
check("the jobs table wrapper is a focusable named region",
      '<div class="card" role="region" aria-label="Latest jobs" tabindex="0">' in html)

# 2. What the form does not send
s, _ = post("all")
check("a value the form does not have: 400, no job", s == 400 and jobs() == want, f"{s} {jobs()}")
s, _ = post("both", origin="https://other.example")
check("another site: 403, no job", s == 403 and jobs() == want, f"{s} {jobs()}")

# 3. A message put in by hand. Job 1 is delivered once more and stays done; job 2 fails 3 more times
code, out = hermet("queue", "RUN", '{"id":1}')
check("hermet dev queue: the consumer finishes the message (exit 0)", code == 0 and out.startswith("Done: RUN finished the message (1 delivery; queue hermet-queue-jobs,"), out.strip())
code, out = hermet("queue", "RUN", '{"id":2}')
check("hermet dev queue: a job that fails ends in the dead letter queue (exit 1)", code == 1 and "RUN did not finish the message in 3 deliveries: moved to the dead letter queue hermet-queue-dead" in out, out.strip())
want = [(1, "succeeds", "done", 2), (2, "fails", "given up", 6)]
now = settled(want)
check("the table counts those deliveries", now == want, now)
code, out = hermet("queue", "RUN", '{"id":"seven"}')
check("a message that does not fit the consumer's type is retried, then moved (exit 1)", code == 1 and "in 3 deliveries: moved to the dead letter queue" in out, out.strip())
code, out = hermet("queue", "GIVEN_UP", '{"id":1}')
check("the consumer of the dead letter queue takes a message too", code == 0 and "GIVEN_UP finished the message" in out and settled([(1, "succeeds", "given up", 2), (2, "fails", "given up", 6)])[0][2] == "given up", out.strip())
code, out = hermet("queue", "NOTIFY", '{"id":1}')
check("a name that is not a consumer is refused", code == 1 and '"NOTIFY" is not a consumer of this mode (RUN, GIVEN_UP)' in out, out.strip()[:200])
code, out = hermet("queue", "RUN", "id=1")
check("a message that is not JSON is refused before it is sent", code == 2 and "dev queue: the message is not JSON: id=1" in out, out.strip()[:120])

# 4. The table keeps the latest 20: 19 more sends, 20 jobs
codes = [post("succeeds")[0] for _ in range(18)] + [post("both")[0]]
check("19 more sends: each 303", codes == [303] * 19, codes)
want = [(i, "succeeds", "done", 1) for i in range(3, 21)] + [(21, "succeeds", "done", 1), (22, "fails", "given up", 3)]
now = settled(want, 40)
check("22 jobs were added, the latest 20 are kept, and every one of them was run", now == want, now)

print("failed: %d" % ng)
sys.exit(1 if ng else 0)
