#!/usr/bin/env python3
# The counter sample served by hermet dev (no Node.js, no Wrangler; nothing reaches Cloudflare):
#   hermet build && sh ../../scripts/with-hermet-dev.sh 8802 / default python3 tests/local.py
# (python3 tests/local.py [base URL]; default http://127.0.0.1:8802). Run it on fresh local storage (--fresh, as the
# script above does).
#  1. Fresh storage: the page shows 0. The number is not in the page's own HTML (which is cached and shared): the
#     Server Island adds it to each response
#  2. The form: 303 to /, and the page shows 1
#  3. 20 forms sent at the same moment to the one object: every one is counted (the object takes them in order)
#  4. A POST from another site: 403, and the number stays
import re, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
B = (sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:8802").rstrip("/")
ng = 0
def check(name, ok, extra=""):
    global ng
    ng += not ok
    print(("OK  " if ok else "NG  ") + name + ((" | " + str(extra)) if extra else ""))
def post(origin=None):
    cmd = ["curl", "-s", "--noproxy", "*", "-D", "-", "-o", "/dev/null", "-w", "__S__%{http_code}", "-H", "origin: " + (origin or B),
           "-H", "content-type: application/x-www-form-urlencoded", "--data", "", B + "/"]
    out = subprocess.run(cmd, capture_output=True).stdout.decode("utf-8")
    head, status = out.rsplit("__S__", 1)
    return int(status), {k.lower(): v.strip() for k, v in re.findall(r"(?m)^([A-Za-z-]+): (.*)$", head)}
def page():
    return subprocess.run(["curl", "-s", "--noproxy", "*", B + "/"], capture_output=True).stdout.decode("utf-8")
def shown(html=None):
    found = re.findall(r"<p class=\"count\">Count: <strong>(\d+)</strong></p>", html if html is not None else page())
    return int(found[0]) if len(found) == 1 else None

# 1. Fresh storage
html = page()
check("fresh local storage: the page shows 0", shown(html) == 0, shown(html))
shared = html.split('data-island="count"')[1].split("</div>")[0] if 'data-island="count"' in html else ""
check("the page's own HTML holds the placeholder, not the number", "…" in shared and "Count:" not in shared, shared[:80])

# 2. The form
s, h = post()
check("the form: 303 to /", s == 303 and h.get("location") == "/", f"{s} {h.get('location')}")
check("the page shows 1", shown() == 1, shown())

# 3. Requests at the same moment
with ThreadPoolExecutor(max_workers=20) as pool:
    answers = list(pool.map(lambda _: post()[0], range(20)))
check("20 forms at once: each answered 303", answers == [303] * 20, answers)
check("every one of them is counted: the page shows 21", shown() == 21, shown())

# 4. Another site
s, _ = post(origin="https://other.example")
check("another site: 403, and the number stays", s == 403 and shown() == 21, f"{s} {shown()}")

print("NG: %d" % ng if ng else "all OK")
sys.exit(1 if ng else 0)
