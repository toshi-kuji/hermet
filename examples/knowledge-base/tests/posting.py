# Checks of posting, with curl, on the sample served by hermet dev with local storage: run it with `sh tests/local.sh`
# (python3 tests/posting.py [base URL]). Not for the public demo: it writes sessions and posts, and the
# posts would wait in the demo's review list. Each run uses new writers (a new random author ID per login).
#  1. Who gets the form: a guest goes to the login page, a sample author (alice) gets 403, a writer gets the empty form
#     from the shared HTML (a HIT the second time)
#  2. The failed path: a title of spaces with a 3,000-character body is not saved (no draft); the form answers 422 with
#     the posting page itself (private, no-store), the form holding the body and the reason; the page's shared HTML,
#     asked for again, is what it was and has none of the text
#  3. The saved path: with the title fixed, 303 to /posts/saved, one draft in the author's CSV
#  4. Owners: a second session with the same name does not see the draft
#  5. Refusals: the form sent by alice or from another site; markup shown as text; a body over the limit (Japanese)
#  6. Limits under concurrent sends: 8 forms at once from one new writer leave exactly 5 drafts
import html, json, os, re, subprocess, sys, tempfile
B = sys.argv[1].rstrip("/") if len(sys.argv) > 1 else "http://127.0.0.1:8790"
ng = 0
# A page from the Shared Renderer's cache: in production Cloudflare's, under hermet dev its local stand-in
def cached(h):
    return h.get("x-hermet-shared-renderer-cache") == "HIT"
def curl(path, method="GET", headers=(), data=None, jar=None):
    cmd = ["curl", "-s", "-D", "-", "-o", "/dev/stdout", "-H", "accept-encoding: identity", "-X", method, "-w", "\n__S__%{http_code}"]
    for h in headers: cmd += ["-H", h]
    if data is not None: cmd += ["--data-binary", "@-"]
    if jar: cmd += ["-b", jar, "-c", jar]
    return cmd + [B + path]
def parse(out):
    out = out.decode("utf-8")
    body, status = out.rsplit("\n__S__", 1)
    head, _, rest = body.partition("\r\n\r\n")
    while head.startswith("HTTP/1.1 200 Connection Established"):
        head, _, rest = rest.partition("\r\n\r\n")
    hdr = {k.lower(): v.strip() for k, v in re.findall(r"(?m)^([A-Za-z-]+): (.*)$", head)}
    return int(status), hdr, rest
def req(path, method="GET", headers=(), data=None, jar=None):
    return parse(subprocess.run(curl(path, method, headers, data, jar), input=None if data is None else data.encode(), capture_output=True).stdout)
def check(name, ok, extra=""):
    global ng
    ng += not ok
    print(("OK  " if ok else "NG  ") + name + ((" | " + extra) if extra else ""))
from urllib.parse import urlencode
FORM = ["origin: " + B, "content-type: application/x-www-form-urlencoded"]
SAME = ["sec-fetch-site: same-origin"]
def login(name):
    jar = tempfile.mktemp()
    s, h, b = req("/login", "POST", FORM, urlencode({"name": name, "next": "/"}), jar)
    assert s == 303, (name, s)
    return jar
def post(jar, title, body, summary="A summary.", tags="cache", headers=FORM):
    return req("/posts/new", "POST", headers, urlencode({"title": title, "summary": summary, "body": body, "tags": tags}), jar)
def split(body):
    shared, _, rest = body.partition("<hermet-patch for=")
    patches = dict(re.findall(r'<hermet-patch for="([^"]+)"[^>]*>(.*?)<hermet-end>', body, re.S))
    return shared, patches
def csv_rows(jar):
    s, h, b = req("/my/posts.csv", headers=SAME, jar=jar)
    return [line for line in b.split("\r\n")[1:] if line] if s == 200 else None

a, b2, alice = login("mika"), login("mika"), login("alice")
# 1. Who gets the form
s, h, b = req("/posts/new")
check("a guest is sent to the login page", s == 302 and h.get("location", "").startswith("/login?next="), f"{s} {h.get('location')}")
s, h, b = req("/posts/new", jar=alice)
check("a sample author (alice) gets 403 on the page", s == 403, f"{s}")
req("/posts/new", jar=a)
s, h, b = req("/posts/new", jar=a)
new_shared, patches = split(b)
check("a writer gets the empty form from the shared HTML (a HIT), with the header Island showing the name and New post",
      s == 200 and cached(h) and 'name="title" value=""' in new_shared and "<strong>mika</strong>" in patches.get("header", "") and 'href="/posts/new"' in patches.get("header", ""),
      f"{s} {h.get('x-hermet-shared-renderer-cache')} patches={sorted(patches)}")
# 2. The failed path: a title of spaces, a body of 3,000 characters (Japanese and ASCII, with a line break)
BODY = ("本文です。Body text.\n" * 200)[:3000]
assert len(BODY) == 3000
s, h, b = post(a, "   ", BODY)
page, patches = split(b)
kept = re.search(r'<textarea[^>]*>(.*?)</textarea>', page, re.S)
check("a title of spaces: 422 with a page, private and no-store, not a redirect",
      s == 422 and h.get("content-type") == "text/html; charset=utf-8" and h.get("cache-control") == "private, no-store" and "location" not in h and "<h1>New post</h1>" in page, f"{s} {h.get('cache-control')}")
check("nothing was saved: the author has no draft", csv_rows(a) == [], str(csv_rows(a)))
check("the page has the whole body in the form, the title as it was sent, and the reason under the title",
      kept is not None and html.unescape(kept.group(1)).strip() == BODY.strip() and 'name="title" value="   "' in page and 'aria-invalid="true"' in page.split('name="summary"')[0]
      and "spaces alone do not count" in page and "Not saved yet" in page and 'name="summary" value="A summary."' in page,
      f"body kept: {kept is not None and len(html.unescape(kept.group(1)).strip())} chars")
check("the layout's header Island comes with it, for this writer", "<strong>mika</strong>" in patches.get("header", ""), str(sorted(patches)))
s, h, b = req("/posts/new", jar=a)
check("/posts/new is still the same shared HTML (the empty form), with none of the text", split(b)[0] == new_shared and cached(h) and "本文です" not in b, f"{h.get('x-hermet-shared-renderer-cache')}")

# 3. The saved path
s, h, b = post(a, "Notes on caching", BODY)
check("with the title fixed: 303 to /posts/saved", s == 303 and h.get("location") == "/posts/saved", f"{s} {h.get('location')}")
rows = csv_rows(a)
check("one post in the author's CSV, submitted for review", rows is not None and len(rows) == 1 and ",Notes on caching,submitted,," in rows[0], str(rows))
check("the page that held the refused input is no route any more", req("/posts/new/correction", jar=a)[0] == 404, "")
# 4 (second half)
check("the other session with the same name has no draft", csv_rows(b2) == [], str(csv_rows(b2)))

# 5. Refusals and text
before = csv_rows(alice)
s, h, b = post(alice, "From alice", "text")
check("the form sent by a sample author is refused with 403 by the Gate (only_for), and her posts are unchanged", s == 403 and csv_rows(alice) == before, f"{s}")
s, h, b = post(a, "Cross-site", "text", headers=["origin: https://example.com", "content-type: application/x-www-form-urlencoded"])
check("the form sent from another site: 403", s == 403 and len(csv_rows(a)) == 1, f"{s}")
s, h, b = post(None, "No session", "text")
check("the form sent without a session: sent to the login page by the Gate (only_for), nothing saved", s == 303 and h.get("location", "").startswith("/login?next="), f"{s} {h.get('location')}")
s, h, b = post(a, "<script>alert(1)</script>", "</textarea><script>alert(2)</script>", summary="   ")
form = split(b)[0]
check("markup typed into the fields comes back as text (the value, the textarea)",
      s == 422 and 'value="&lt;script&gt;alert(1)&lt;/script&gt;"' in form and "&lt;/textarea&gt;&lt;script&gt;alert(2)" in form and "<script>alert" not in form, "")
s, h, b = post(a, "Long body", "あ" * 5001)
form = split(b)[0]
check("a body of 5,001 Japanese characters is not saved; the reason names the limit and the text is kept",
      s == 422 and "at most 5000 characters" in form and form.count("あ") == 5001 and len(csv_rows(a)) == 1, f"{s} あ×{form.count('あ')}")
s, h, b = post(a, "At the limit", "あ" * 5000)
check("a body of exactly 5,000 Japanese characters is saved", s == 303 and h.get("location") == "/posts/saved" and len(csv_rows(a)) == 2, f"{s} {h.get('location')}")
s, h, b = post(a, "Bad tags", "text", tags="cache, Get API")
form = split(b)[0]
check("a tag that is not a tag is not repaired: not saved, the reason under Tags", s == 422 and "lowercase letters, digits and hyphens" in form and 'value="cache, Get API"' in form, f"{s}")

# 6. The limit of 5 drafts per author, with 8 forms sent at once by a new writer
# (the 8 processes only read the cookie file, -b: with -c each would also write it as it ends)
c = login("racer")
procs = [subprocess.Popen(curl("/posts/new", "POST", FORM, "")[:-1] + ["-b", c, B + "/posts/new"], stdin=subprocess.PIPE, stdout=subprocess.PIPE) for _ in range(8)]
for i, p in enumerate(procs):
    p.stdin.write(urlencode({"title": f"Race {i}", "summary": "s", "body": "b", "tags": ""}).encode()); p.stdin.close()
answers = [parse(p.stdout.read()) for p in procs]
for p in procs: p.wait()
rows = csv_rows(c)
where = [(s, h.get("location")) for s, h, b in answers]
refused = [b for s, h, b in answers if s == 422]
check("8 forms at once: exactly 5 drafts (303 to /posts/saved), the other 3 answered 422",
      rows is not None and len(rows) == 5 and where.count((303, "/posts/saved")) == 5 and len(refused) == 3, f"drafts={len(rows or [])} {where}")
check("each of the 3 shows the limit as the reason, with the text that was not saved", len(refused) == 3 and all("already have 5 drafts" in b and 'value="Race ' in b for b in refused), "")

# 7. Login format hints and inline 422 feedback on invalid names
s, h, b = req("/login")
login_shared, _ = split(b)
check("GET /login exposes format hint, title, aria-describedby, and no error markup",
      s == 200 and 'id="login-name-hint"' in login_shared and 'aria-describedby="login-name-hint"' in login_shared
      and 'aria-invalid="false"' in login_shared and 'title="Use 1 to 32 ASCII' in login_shared
      and 'id="login-name-error"' not in login_shared, f"{s}")
for bad, next_in, next_out in [("alice smith", "/tags/cache", "/tags/cache"), ("太郎", "/posts/new", "/posts/new"), ("<script>x</script>", "//evil.example/x", "")]:
    s, h, b = req("/login", "POST", FORM, urlencode({"name": bad, "next": next_in}))
    page_422, _ = split(b)
    check(f"POST /login invalid name ({bad}): 422 with format guidance, preserved safe next, and no session cookie",
          s == 422 and h.get("cache-control") == "private, no-store" and "set-cookie" not in h
          and 'aria-invalid="true"' in page_422 and 'aria-describedby="login-name-error login-name-hint"' in page_422
          and 'id="login-name-error"' in page_422 and "1 to 32 ASCII" in page_422
          and f'name="next" value="{next_out}"' in page_422 and "<script>x</script>" not in page_422, f"{s}")

for jar in (a, b2, alice, c): os.remove(jar)
sys.exit(1 if ng else 0)
