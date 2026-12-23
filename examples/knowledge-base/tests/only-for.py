#!/usr/bin/env python3
# Who may call an API, in a running Worker: `.only_for` on a POST API and a GET API, and the GET APIs whose path says it
# (`signed_in(…)`, `only_for(…)`): the checks build served by hermet dev with local storage.
#   hermet build --mode local-checks && KB_MODE=local-checks sh tests/local.sh python3 tests/only-for.py
# The build has two APIs for the editor alone and one that counts how often their handlers ran
# (src/api/only_for_check.rs). For each API: a guest gets 401, a writer and a sample author 403, the editor 200; a
# refused request leaves the count as it was (the Gate answered; the handler was not called); a guest whose request is
# also malformed (wrong content type, a body over the limit, an undecodable query) still gets 401, so who may call is
# decided before the body and the query are looked at; HEAD on the GET API follows GET; another site gets 403 first.
# The GET APIs with it on the path answer a text and a file: the same statuses in the same order, for a part of the file
# (Range) and for HEAD too, and never cached. `.limit` is applied after who may call and after the query, before the handler,
# in both ways to write it. A handler that returns None: null with 200 for JSON, 404 for a text and a file.
# Also in this build: an API whose handler returns Reject::Invalid (a form's answer, with a page) answers a bare 422.
import json, os, re, subprocess, sys, tempfile, time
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
def ran():
    return json.loads(req("/checks/only-for/calls", headers=SAME)[2])["signed_in"]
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

# The GET APIs whose path says who gets the answer
PRIVATE = "private, no-store"
CSP = "default-src 'none'; sandbox"
def private(h): return h.get("cache-control") == PRIVATE and h.get("x-content-type-options") == "nosniff" and h.get("content-security-policy") == CSP
PART = SAME + ["range: bytes=2-4"]
for kind in ("text", "file"):
    mine, theirs = f"/checks/signed-in/a/{kind}", f"/checks/editor/a/{kind}"
    before = ran()
    for method in ("GET", "HEAD"):
        for headers, asked in ((SAME, ""), (PART, " with a Range")):
            for path in (mine, theirs):
                s, h, b = req(path, method, headers)
                check(f"{method} {path}{asked}, guest: 401, not cached", s == 401 and private(h), f"{s} {h.get('cache-control')}")
            for who, jar in (("a writer", writer), ("a sample author", alice)):
                s, h, b = req(theirs, method, headers, jar=jar)
                check(f"{method} {theirs}{asked}, {who}: 403, not cached", s == 403 and private(h), f"{s} {h.get('cache-control')}")
    for path in (mine, theirs):
        check(f"{path}, guest with an undecodable query: 401 (not 400)", req(path + "?q=%zz", headers=SAME)[0] == 401)
        check(f"{path}, the editor with an undecodable query: 400", req(path + "?q=%zz", headers=SAME, jar=editor)[0] == 400)
        check(f"{path}, the editor's cookie from another site: 403", req(path, headers=["sec-fetch-site: cross-site"], jar=editor)[0] == 403)
    check(f"{theirs}, a writer with an undecodable query: 403 (not 400)", req(theirs + "?q=%zz", headers=SAME, jar=writer)[0] == 403)
    check(f"{kind}: none of the refused requests called the handler", ran() == before, f"{ran()} {before}")
    for path, who, jar in ((mine, "a writer", writer), (mine, "the editor", editor), (theirs, "the editor", editor)):
        before = ran()
        s, h, b = req(path + "?q=x%20y", headers=SAME, jar=jar)
        whole = (json.loads(b)[1:] == ["a", "x y"] and json.loads(b)[0] != "") if kind == "text" and s == 200 else b == "0123456789"
        check(f"{path}, {who}: 200, not cached, and the handler ran once", s == 200 and whole and private(h) and ran() == before + 1, f"{s} {h.get('cache-control')} {b[:80]!r}")
        s, h, b = req(path, "HEAD", SAME, jar=jar)
        check(f"HEAD {path}, {who}: 200 with the same headers and no body", s == 200 and b == "" and private(h), f"{s} {h.get('cache-control')} {len(b)}")
        s, h, b = req(path + "?none=1", headers=SAME, jar=jar)
        check(f"{path}, {who}, a handler that returns None: 404, not cached", s == 404 and private(h), f"{s}")
        s, h, b = req(path, headers=PART, jar=jar)
        if kind == "file":
            check(f"{path}, {who}, a Range: 206 with that part, not cached", s == 206 and b == "234" and h.get("content-range") == "bytes 2-4/10" and private(h), f"{s} {h.get('content-range')} {b!r}")
            s, h, b = req(path, "HEAD", PART, jar=jar)
            check(f"HEAD {path}, {who}, a Range: it is for GET alone, so 200 with the whole length, no body, not cached", s == 200 and b == "" and "content-range" not in h and h.get("content-length") == "10" and private(h), f"{s} {h.get('content-range')} {h.get('content-length')}")
            s, h, b = req(path, headers=SAME + ["range: bytes=20-"], jar=jar)
            check(f"{path}, {who}, a Range past the end: 416, not cached", s == 416 and private(h), f"{s}")
            s, h, b = req(path, headers=PART + ['if-range: "old"'], jar=jar)
            check(f"{path}, {who}, a Range with If-Range: 200 with the whole file", s == 200 and b == "0123456789", f"{s} {b!r}")
        else:
            check(f"{path}, {who}, a Range: 200, a text is sent whole", s == 200 and "content-range" not in h, f"{s}")

# The limit (3 a minute for one client), written with the member types on the path and with .only_for: the same order
for path, count in (("/checks/limited/route", ran), ("/checks/limited/method", lambda: calls()[1])):
    # The count starts again with each minute of the clock: do not start near the end of one
    if time.time() % 60 > 45: time.sleep(61 - time.time() % 60)
    before = count()
    refused = [req(path, headers=SAME)[0] for _ in range(4)] + [req(path, headers=SAME, jar=writer)[0] for _ in range(4)] + [req(path + "?q=%zz", headers=SAME, jar=editor)[0] for _ in range(4)]
    check(f"{path}: 401, 403 and 400 come before the limit", refused == [401] * 4 + [403] * 4 + [400] * 4 and count() == before, f"{refused}")
    got = [req(path, "GET", SAME, jar=editor), req(path, "HEAD", SAME, jar=editor), req(path, "GET", PART, jar=editor), req(path, "GET", SAME, jar=editor), req(path, "HEAD", SAME, jar=editor)]
    check(f"{path}, the editor: the refused requests were not counted, HEAD and Range were, and the fourth is a 429", [g[0] for g in got] == [200, 200, 200, 429, 429] and count() == before + 3, f"{[g[0] for g in got]} {count() - before}")
    check(f"{path}: the 429 is not cached", got[3][1].get("cache-control") == PRIVATE, f"{got[3][1]}")
    check(f"{path}, at the limit: a guest still gets 401 and a writer 403", (req(path, headers=SAME)[0], req(path, headers=SAME, jar=writer)[0]) == (401, 403))

# None: a value of JSON at a path alone, no such text or file at a path with who gets it
s, h, b = req("/checks/none/json", headers=SAME)
check("a handler that returns None at a path alone: 200 with null", s == 200 and b == "null" and h.get("content-type", "").startswith("application/json"), f"{s} {b!r}")
for kind in ("text", "file"):
    s, h, b = req(f"/checks/none/{kind}")
    check(f"a handler that returns None::<{kind.capitalize()}> at shared(…): 404", s == 404 and b != "null", f"{s} {b[:40]!r}")

# Reject::Invalid is a form's answer. From an API it is a bare 422: the page the handler made is not sent
s, h, b = req("/checks/invalid-from-api", "POST", JSON, "{}")
check("an API whose handler returns Reject::Invalid: 422, plain text, none of the page's HTML",
      s == 422 and h.get("content-type", "").startswith("text/plain") and "<" not in b and "must not come back" not in b and h.get("cache-control") == "no-store", f"{s} {h.get('content-type')} {b[:60]!r}")
for jar in (writer, alice, editor): os.remove(jar)
print(f"{'FAILED' if ng else 'passed'}: {ng} NG")
sys.exit(1 if ng else 0)
