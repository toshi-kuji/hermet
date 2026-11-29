#!/usr/bin/env python3
# `.only_for` on a POST API and a GET API, in a running Worker: the checks build served by hermet dev with local storage.
#   hermet build --mode local-checks && KB_MODE=local-checks sh tests/local.sh python3 tests/only-for.py
# The build has two APIs for the editor alone and one that counts how often their handlers ran
# (src/api/only_for_check.rs). For each API: a guest gets 401, a writer and a sample author 403, the editor 200; a
# refused request leaves the count as it was (the Gate answered; the handler was not called); a guest whose request is
# also malformed (wrong content type, a body over the limit, an undecodable query) still gets 401, so who may call is
# decided before the body and the query are looked at; HEAD on the GET API follows GET; another site gets 403 first.
# Also in this build: an API whose handler returns Reject::Invalid (a form's answer, with a page) answers a bare 422.
import json, os, re, subprocess, sys, tempfile
from urllib.parse import urlencode
B = (sys.argv[1] if len(sys.argv) > 1 else os.environ.get("KB_BASE", "http://127.0.0.1:8790")).rstrip("/")
EDITOR = os.environ.get("KB_EDITOR", "local-editor")
ng = 0
def req(path, method="GET", headers=(), data=None, jar=None):
    cmd = ["curl", "-s", "-H", "accept-encoding: identity", "-w", "\n__S__%{http_code}"]
    # -I prints the headers itself; with -D - as well they would come twice and look like a body
    cmd += ["-I"] if method == "HEAD" else ["-D", "-", "-o", "/dev/stdout", "-X", method]
    for h in headers: cmd += ["-H", h]
    if data is not None: cmd += ["--data-binary", "@-"]
    if jar: cmd += ["-b", jar, "-c", jar]
    out = subprocess.run(cmd + [B + path], input=None if data is None else data.encode(), capture_output=True).stdout.decode("utf-8")
    body, status = out.rsplit("\n__S__", 1)
    head, _, rest = body.partition("\r\n\r\n")
    while head.startswith("HTTP/1.1 200 Connection Established"):
        head, _, rest = rest.partition("\r\n\r\n")
    return int(status), {k.lower(): v.strip() for k, v in re.findall(r"(?m)^([A-Za-z-]+): (.*)$", head)}, rest
def check(name, ok, extra=""):
    global ng
    ng += not ok
    print(("OK  " if ok else "NG  ") + name + ((" | " + extra) if extra else ""))
ORIGIN = ["origin: " + B]
SAME = ["sec-fetch-site: same-origin"]
JSON = ORIGIN + ["content-type: application/json"]
def login(name):
    jar = tempfile.mktemp()
    s, h, b = req("/login", "POST", ORIGIN + ["content-type: application/x-www-form-urlencoded"], urlencode({"name": name, "next": "/"}), jar)
    assert s == 303, (name, s)
    return jar
def calls():
    s, h, b = req("/checks/only-for/calls", headers=SAME)
    assert s == 200, (s, b[:80])
    c = json.loads(b)
    return c["post"], c["get"]
POST, GET = "/checks/only-for/post", "/checks/only-for/get"
writer, alice, editor = login("only-for-writer"), login("alice"), login(EDITOR)
start = calls()

# The POST API
s, h, b = req(POST, "POST", JSON, "{}")
check("POST API, guest: 401", s == 401, f"{s}")
check("POST API, a writer: 403", req(POST, "POST", JSON, "{}", writer)[0] == 403, "")
check("POST API, a sample author: 403", req(POST, "POST", JSON, "{}", alice)[0] == 403, "")
s, h, b = req(POST, "POST", ORIGIN + ["content-type: text/plain"], "x")
check("POST API, guest with the wrong content type: 401 (not 415)", s == 401, f"{s}")
s, h, b = req(POST, "POST", JSON, "x" * 2_000_000)
check("POST API, guest with a 2 MB body: 401 (not 413)", s == 401, f"{s}")
s, h, b = req(POST, "POST", ORIGIN + ["content-type: text/plain"], "x", writer)
check("POST API, a writer with the wrong content type: 403 (not 415)", s == 403, f"{s}")
s, h, b = req(POST, "POST", ["origin: https://example.com", "content-type: application/json"], "{}", editor)
check("POST API, the editor's cookie from another site: 403 (the Origin check comes first)", s == 403, f"{s}")
check("POST API: none of the refused requests called the handler", calls() == start, f"{calls()} {start}")
s, h, b = req(POST, "POST", JSON, "{}", editor)
check("POST API, the editor: 200, and the handler ran once", s == 200 and calls() == (start[0] + 1, start[1]), f"{s} {calls()}")
s, h, b = req(POST, "POST", ORIGIN + ["content-type: text/plain"], "x", editor)
check("POST API, the editor with the wrong content type: 415 (the body's checks come after who may call)", s == 415 and calls() == (start[0] + 1, start[1]), f"{s}")

# The GET API
mid = calls()
check("GET API, guest: 401", req(GET, headers=SAME)[0] == 401, "")
check("GET API, a writer: 403", req(GET, headers=SAME, jar=writer)[0] == 403, "")
check("GET API, a sample author: 403", req(GET, headers=SAME, jar=alice)[0] == 403, "")
s, h, b = req(GET + "?x=%zz", headers=SAME)
check("GET API, guest with an undecodable query: 401 (not 400)", s == 401, f"{s}")
check("HEAD on the GET API, guest: 401", req(GET, "HEAD", SAME)[0] == 401, "")
check("HEAD on the GET API, a writer: 403", req(GET, "HEAD", SAME, jar=writer)[0] == 403, "")
s, h, b = req(GET, headers=["sec-fetch-site: cross-site"], jar=editor)
check("GET API, the editor's cookie from another site: 403", s == 403, f"{s}")
check("GET API: none of the refused requests called the handler", calls() == mid, f"{calls()} {mid}")
s, h, b = req(GET, headers=SAME, jar=editor)
check("GET API, the editor: 200, private and no-store, and the handler ran once", s == 200 and h.get("cache-control") == "private, no-store" and calls() == (mid[0], mid[1] + 1), f"{s} {h.get('cache-control')} {calls()}")
s, h, b = req(GET, "HEAD", SAME, jar=editor)
check("HEAD on the GET API, the editor: 200 with no body", s == 200 and b == "", f"{s} {len(b)}")

# Reject::Invalid is a form's answer. From an API it is a bare 422: the page the handler made is not sent
s, h, b = req("/checks/invalid-from-api", "POST", JSON, "{}")
check("an API whose handler returns Reject::Invalid: 422, plain text, none of the page's HTML",
      s == 422 and h.get("content-type", "").startswith("text/plain") and "<" not in b and "must not come back" not in b and h.get("cache-control") == "no-store", f"{s} {h.get('content-type')} {b[:60]!r}")
for jar in (writer, alice, editor): os.remove(jar)
print(f"{'FAILED' if ng else 'passed'}: {ng} NG")
sys.exit(1 if ng else 0)
