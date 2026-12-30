#!/usr/bin/env python3
# Review and publishing, on the sample served by hermet dev with local storage: run it with `sh tests/local.sh`
# (python3 tests/publishing.py [base URL], with KB_EDITOR the editor's name there). Not for the public demo: it writes
# sessions, posts and an article. The local run also fills the review queue.
#  1. A writer sends a post: it is submitted, and no page or search shows it
#  2. Only the editor gets the review page and the approval form: a guest, a writer and a sample author are refused
#     (the page and the form both send a guest to log in and answer the others 403, from the Gate)
#  3. The editor's review page: the post is in the Island's fragment, and not in the shared HTML
#  4. Approval publishes at once: the article page, the list, the tag's page and the search show it (the pages were
#     cached before the approval, so this also checks the purge); the author's CSV says published
#  5. Approving again changes nothing; an ID that is not one is 400
import html, json, os, re, subprocess, sys, tempfile, time, uuid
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
# Give this script its own local counter so the browser and posting checks can share one Worker.
fresh = B == os.environ.get("KB_FRESH_BASE") and B == "http://127.0.0.1:8790"
WRITER_HEADERS = FORM + ["cf-connecting-ip: 192.0.2.4"] if fresh else FORM
def post(jar, title, body, summary="A summary.", tags="cache", headers=WRITER_HEADERS):
    return req("/posts/new", "POST", headers, urlencode({"title": title, "summary": summary, "body": body, "tags": tags}), jar)
def split(body):
    shared, _, rest = body.partition("<hermet-patch for=")
    patches = dict(re.findall(r'<hermet-patch for="([^"]+)"[^>]*>(.*?)<hermet-end>', body, re.S))
    return shared, patches
def csv_rows(jar):
    s, h, b = req("/my/posts.csv", headers=SAME, jar=jar)
    return [line for line in b.split("\r\n")[1:] if line] if s == 200 else None


EDITOR = os.environ.get("KB_EDITOR")
if not EDITOR:
    sys.exit("set KB_EDITOR to the editor's name (tests/local.sh sets it for the local run)")
mark = uuid.uuid4().hex[:10]
title = f"Publishing check {mark}"
# A tag of this run alone. The tag's page shows the newest two articles in its shared HTML, and articles of one day are
# ordered by slug: with one tag for every run, a new article was among the two only by the luck of its slug, and this
# check failed more often the more runs a day had. With its own tag the page is 404 before the approval (cached) and
# has the article after it
tag = f"check-{mark}"
def search(words):
    s, h, b = req("/api/search?" + urlencode({"q": words}), headers=SAME)
    return [r["title"] for r in json.loads(b)["results"]] if s == 200 else None
def reject(jar, post_id, page=1, confirm="yes"):
    data = {"id": post_id, "page": page}
    if confirm is not None:
        data["confirm"] = confirm
    return req("/review/reject", "POST", FORM, urlencode(data), jar)
def approve(jar, post_id):
    return req("/review/approve", "POST", FORM, urlencode({"id": post_id}), jar)

# 1. A writer sends a post
writer, alice = login("nori"), login("alice")
body = f"The body of the check post.\n\nA second paragraph. <b>{mark}</b> & text"
s, h, b = post(writer, title, body, "A post sent by tests/publishing.py.", tag)
rows = csv_rows(writer)
check("the writer's post is saved and submitted", s == 303 and h.get("location") == "/posts/saved" and rows is not None and len(rows) == 1 and f",{title},submitted,," in rows[0], f"{s} {rows}")
# Put the list and the tag's page in the cache before the approval
for path in ("/", f"/tags/{tag}"):
    req(path); req(path)
home = req("/")
check("before approval: not on the list (a cached page), not on its tag's page, not found by the search",
      mark not in home[2] and cached(home[1]) and mark not in req(f"/tags/{tag}")[2] and search(mark) == [], f"{home[1].get('x-hermet-shared-renderer-cache')} {search(mark)}")

# 2. Who gets the review page and the approval form
s, h, b = req("/review")
check("a guest is sent to the login page from /review", s == 302 and h.get("location", "").startswith("/login?next="), f"{s} {h.get('location')}")
check("a writer and a sample author get 403 on /review", req("/review", jar=writer)[0] == 403 and req("/review", jar=alice)[0] == 403, "")
guest = req("/review/approve", "POST", FORM + ["referer: " + B + "/review"], urlencode({"id": "1"}))
check("the approval form sends a guest to the login page, to come back to the page the form was on", guest[0] == 303 and guest[1].get("location") == "/login?next=/review", f"{guest[0]} {guest[1].get('location')}")
codes = [approve(writer, "1")[0], approve(alice, "1")[0]]
check("the approval form: 403 for a writer and a sample author (the Gate, before the handler)", codes == [403, 403], str(codes))
wrong_type = req("/review/approve", "POST", ["origin: " + B, "content-type: text/plain"], "id=1")
check("a guest who sends the wrong content type is still sent to log in, not answered 415 (who may send it is decided first)", wrong_type[0] == 303 and wrong_type[1].get("location") == "/login?next=/", f"{wrong_type[0]} {wrong_type[1].get('location')}")

# 3. The editor's review page
editor = login(EDITOR)
s, h, b = req("/review", jar=editor)
shared, patches = split(b)
fragment = patches.get("review", "")
found = re.search(r'data-post="(\d+)">\s*<p class="row-title">' + re.escape(title), fragment)
check("the editor's review page: the post is in the Island's fragment, with its approval form, and not in the shared HTML",
      s == 200 and found is not None and 'action="/review/approve"' in fragment and mark not in shared, f"{s} in fragment={mark in fragment} in shared={mark in shared}")
check("the editor sees the whole body as text before the two decisions",
      body not in b and html.escape(body) in fragment and
      'action="/review/approve"' in fragment.partition(html.escape(body))[2] and 'action="/review/reject"' in fragment.partition(html.escape(body))[2])
check("the header gives the editor the Review link, and no New post", 'href="/review"' in patches.get("header", "") and "/posts/new" not in patches.get("header", ""), "")
check("the header shows the fixed (editor) display field", "<strong>(editor)</strong>" in patches.get("header", ""), patches.get("header", ""))
admin_file = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), ".hermet", "dev", "default", "admin.json")
local = B.startswith("http://127.0.0.1:")
# On hermet dev (tests/local.sh, and CI) the session check must run: a missing admin.json is a failure, not a skip
check("hermet dev's admin.json is there, for the session check", not local or os.path.isfile(admin_file), admin_file)
if local and os.path.isfile(admin_file):
    import http.client, ssl
    with open(admin_file) as f:
        admin = json.load(f)
    with open(editor) as f:
        cookie_val = next((line.strip().split("\t")[-1] for line in f if "__Host-hermet-session" in line), "")
    # The cookie is tag.sessionID.keyNumber.expiry.MAC; the KV key is session:<sessionID>
    parts = cookie_val.split(".")
    check("the editor's session cookie has its five parts (tag, session ID, key number, expiry, MAC)", len(parts) == 5, f"{len(parts)} parts")
    sid = parts[1] if len(parts) == 5 else ""
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.load_verify_locations(cadata=admin["certificate"])
    conn = http.client.HTTPSConnection("127.0.0.1", admin["port"], context=context, timeout=5)
    try:
        conn.request("GET", "/kv/SESSIONS/session:" + sid, headers={"x-hermet-dev-token": admin["token"]})
        response = conn.getresponse()
        if response.status != 200:
            raise RuntimeError(f"session KV returned HTTP {response.status}")
        stored = json.load(response)
    finally:
        conn.close()
    stored_values = dict(stored.get("values", []))
    check("the editor session stored in KV holds (editor) and never EDITOR_NAME", stored_values.get("name") == "(editor)" and EDITOR not in json.dumps(stored), str(stored))
post_id = found.group(1) if found else "0"
check("the review fragment renders the confirmation checkbox and post-specific button labels",
      f'id="reject-confirm-{post_id}"' in fragment and 'name="confirm"' in fragment and 'value="yes"' in fragment and
      "required" in fragment and 'autocomplete="off"' in fragment and f'for="reject-confirm-{post_id}"' in fragment and
      f'aria-label="Approve {html.escape(title)}"' in fragment and
      f'aria-label="Reject and delete {html.escape(title)}"' in fragment,
      "")
check("rejecting without confirm=yes returns 400 and leaves the submission in /review and the writer CSV",
      reject(editor, post_id, confirm=None)[0] == 400 and reject(editor, post_id, confirm="no")[0] == 400 and
      mark in split(req("/review", jar=editor)[2])[1].get("review", "") and csv_rows(writer) == rows)
check("the editor cannot send a post (the posting form is for writers)", post(editor, "By the editor", "x")[0] == 403, "")

# 4. Approval publishes at once
s, h, b = approve(editor, post_id)
check("approval: 303 back to /review", s == 303 and h.get("location") == "/review", f"{s} {h.get('location')}")
rows = csv_rows(writer)
# The CSV's fourth column is the article's path (/articles/<slug>)
url = rows[0].split(",")[3] if rows else "/articles/none"
check("the author's CSV says published, with the article's path (the title's words and the post's ID)", bool(rows) and f",{title},published,/articles/publishing-check-{mark}-" in rows[0], str(rows))
s, h, b = req(url)
check("the article page: 200, with the title, the body's two paragraphs, the author's name and the tag",
      s == 200 and title in b and "The body of the check post." in b and "A second paragraph." in b and "nori" in b and f'/tags/{tag}"' in b, f"{s}")
# The purge: the cached list and tag page are rendered again. Give it a little time
shown = False
for _ in range(15):
    if mark in req("/")[2] and mark in req(f"/tags/{tag}")[2]:
        shown = True
        break
    time.sleep(2)
check("the list and the tag's page, cached before, now show the article (purged by the tag)", shown, "")
check("the search finds it", search(mark) == [title], str(search(mark)))
check("the review page no longer lists it", mark not in req("/review", jar=editor)[2], "")

# 5. Again, and a bad ID
s, h, b = approve(editor, post_id)
check("approving the same post again: 303, and still one article", s == 303 and search(mark) == [title], f"{s} {search(mark)}")
check("an ID that is not one: 400", approve(editor, "abc")[0] == 400 and approve(editor, "")[0] == 400, "")

# 6. A stale rejection must leave published posts and drafts alone.
check("rejecting an invalid ID returns 400", reject(editor, "abc")[0] == 400)
check("an unconfirmed stale rejection returns 400", reject(editor, post_id, confirm=None)[0] == 400)
check("a published post stays in the CSV and on the site", reject(editor, post_id)[0] == 303 and csv_rows(writer) == rows and search(mark) == [title])
if fresh:
    before = csv_rows(alice)
    check("a draft stays in its author's CSV", reject(editor, 4)[0] == 303 and csv_rows(alice) == before)
    # Reach both storage limits without making hundreds of HTTP submissions. Keep the fixtures
    # before the real posts so the last page tests entries beyond the old first 100.
    def seed(sql):
        subprocess.run([os.environ.get("HERMET", "hermet"), "dev", "d1", "DB", sql], cwd=os.path.join(os.path.dirname(__file__), ".."), check=True, stdout=subprocess.DEVNULL)
    def review(page):
        return split(req(f"/review?page={page}", jar=editor)[2])[1].get("review", "")
    saved = [post(writer, f"Waiting {i}", "Pending body")[0] for i in range(5)]
    check("the writer submits five posts", saved == [303] * 5, str(saved))
    waiting = [row for row in csv_rows(writer) if ",submitted," in row]
    target = waiting[0].split(",")[0]
    check("the sixth submission reaches the author's limit", len(waiting) == 5 and "already have 5 drafts" in post(writer, "Sixth", "Pending body")[2])
    check("only the editor can reject", [reject(jar, target)[0] for jar in (None, writer, alice)] == [303, 403, 403])
    seed(f"""WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i < 500)
            INSERT INTO posts (id,author,title,status,updated_at)
            SELECT 1000+i,'fixture-{mark}','Test '||i,'submitted','2000-01-01' FROM n
            LIMIT (SELECT 500-count(*) FROM posts WHERE status <> 'published')""")
    other = login("newwriter")
    s, _, b = post(other, "One too many", "Pending body")
    check("the site stops at 500 unpublished posts", s == 422 and "at most 500 drafts" in b and csv_rows(other) == [])
    first, second, last = review(1), review(2), review(25)
    ids = lambda fragment: re.findall(r'data-post="(\d+)"', fragment)
    check("two pages in stable order with links both ways", ids(first) + ids(second) == list(map(str, range(1001, 1041))) and
          'href="/review?page=2">Next' in first and 'href="/review">Previous' in second and 'href="/review?page=3">Next' in second)
    check("the last page includes the writer's post and has no Next link", target in ids(last) and 'name="page" value="25"' in last and ">Next</a>" not in last)
    s, h, _ = reject(editor, target, 25)
    check("rejection returns to the same page, removes the post and publishes nothing",
          s == 303 and h.get("location") == "/review?page=25" and target not in ids(review(25)) and len(csv_rows(writer)) == 5 and search("Waiting") == [])
    check("repeated decisions cannot restore a rejected post", reject(editor, target)[0] == 303 and approve(editor, target)[0] == 303 and search("Waiting") == [])
    check("a single rejection frees both slots", post(writer, "Replacement", "Pending body")[0] == 303 and post(other, "Still full", "Pending body")[0] == 422)
    seed(f"DELETE FROM posts WHERE id BETWEEN 1001 AND 1500 AND author='fixture-{mark}' AND status='submitted'")
    check("an empty page after a decision has a way back", 'href="/review">First page' in review(25))

    # hermet dev counts in fixed minutes. Repeat with a fresh test IP if the clock rolled over.
    for attempt in range(2):
        headers = FORM + [f"cf-connecting-ip: 192.0.2.{attempt+1}"]
        minute = int(time.time()) // 60
        statuses = [post(writer, "", "text", headers=headers)[0] for _ in range(30)]
        s, h, _ = post(other, "New author", "text", headers=headers)
        if minute == int(time.time()) // 60:
            break
    check("the posting limit follows the IP across authors", statuses == [422] * 30 and s == 429 and h.get("cache-control") == "no-store" and csv_rows(other) == [])
    check("a different IP can post", post(other, "New author", "text", headers=FORM + ["cf-connecting-ip: 192.0.2.3"])[0] == 303)
    for jar in (writer, other):
        for row in csv_rows(jar):
            if ",submitted," in row:
                reject(editor, row.split(",")[0])
    os.remove(other)

for jar in (writer, alice, editor): os.remove(jar)
print(f"{'FAILED' if ng else 'passed'}: {ng} NG")
sys.exit(1 if ng else 0)
