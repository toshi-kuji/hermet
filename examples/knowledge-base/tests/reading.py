# HTTP checks of the knowledge base on a deployed Worker, with curl (stage 1).
# Usage: python3 tests/reading.py [base URL]   (default: the public demo)
# It logs in as the demo users alice, bob, carol and nobody-kb (each login writes a session to the Worker's KV); it writes
# nothing else. Expects the sample data of db/migrations/ and nothing more.
#  1. The list and an article: 200 from the Shared Renderer (shared HTML), the second request of each a HIT in its cache; an
#     unknown article: 404
#  1b. A tag's page: the cached HTML is the default view and is byte-for-byte the same whatever the query; the Island
#     registered with query("sort", "page") sends another view only when those two ask for one
#  2. The search API: the articles holding every word, case ignored, % matching itself, no words for spaces, 400 without
#     q, 403 from another site, private and no-store
#  3. The CSV: 401 for a guest; for each user only their own rows, as text/csv, saved as my-posts.csv, CRLF, quotes and
#     the formula guard; 403 from another site even with the session cookie; the header Island shows the CSV link
import json, os, re, subprocess, sys
B = sys.argv[1].rstrip("/") if len(sys.argv) > 1 else "https://hermet-knowledge-base.zushi323.workers.dev"
ng = 0
def req(path, method="GET", headers=(), data=None, jar=None):
    cmd = ["curl", "-s", "-D", "-", "-o", "/dev/stdout", "-H", "accept-encoding: identity", "-X", method, "-w", "\n__S__%{http_code}"]
    for h in headers: cmd += ["-H", h]
    if data is not None: cmd += ["--data-raw", data]
    if jar: cmd += ["-b", jar, "-c", jar]
    out = subprocess.run(cmd + [B + path], capture_output=True).stdout.decode("utf-8")
    body, status = out.rsplit("\n__S__", 1)  # the newline is from -w
    head, _, rest = body.partition("\r\n\r\n")
    while head.startswith("HTTP/1.1 200 Connection Established"):  # the proxy's CONNECT answer comes first
        head, _, rest = rest.partition("\r\n\r\n")
    hdr = {k.lower(): v.strip() for k, v in re.findall(r"(?m)^([A-Za-z-]+): (.*)$", head)}
    return int(status), hdr, rest
def check(name, ok, extra=""):
    global ng
    ng += not ok
    print(("OK  " if ok else "NG  ") + name + ((" | " + extra) if extra else ""))
SAME = ["sec-fetch-site: same-origin"]
# Pages (shared HTML, cached)
# The first request may be a MISS or a HIT (an earlier run may have filled the cache); the second must be a HIT
for rnd in (1, 2):
    s, h, b = req("/")
    cache = h.get("x-hermet-shared-renderer-cache")
    check(f"/ round {rnd}: 200, 7 rows, header island, from the Shared Renderer cache ({'HIT' if rnd == 2 else 'MISS or HIT'})",
          s == 200 and b.count('<li class="row">') == 7 + 1 and 'for="header"' in b and (cache == "HIT" if rnd == 2 else cache in ("MISS", "HIT")),
          f"{s} rows={b.count('<li class=\"row\">')} (7 articles + the search Island's template row) shared_renderer={cache}")
for rnd in (1, 2):
    s, h, b = req("/articles/purging-by-tag")
    cache = h.get("x-hermet-shared-renderer-cache")
    check(f"article round {rnd}: 200, title, 2 paragraphs, tags, from the Shared Renderer cache ({'HIT' if rnd == 2 else 'MISS or HIT'})",
          s == 200 and "Purging cached pages by tag</h1>" in b and b.count('class="tag"') == 2 and (cache == "HIT" if rnd == 2 else cache in ("MISS", "HIT")),
          f"{s} shared_renderer={cache}")
s, h, b = req("/articles/no-such-article")
check("unknown article: 404", s == 404, f"{s}")
# A tag's pages: the Shared Renderer's HTML is the default view and is the same whatever the query; the Island gets sort and page
def split(body):
    # (the Patcher's own script in <head> mentions <hermet-patch> in a comment: split at a real fragment)
    shared, _, rest = body.partition("<hermet-patch for=")
    patches = dict(re.findall(r'<hermet-patch for="([^"]+)"[^>]*>(.*?)<hermet-end>', body, re.S))
    return shared, patches
def titles(html):
    return re.findall(r'class="row-title"[^>]*>([^<]+)<', html)
s, h, b = req("/tags/cache")
s, h, b = req("/tags/cache")
base_shared, patches = split(b)
check("/tags/cache: 200, a HIT, the default view (newest first, page 1) in the shared HTML, no Island sent for it",
      s == 200 and h.get("x-hermet-shared-renderer-cache") == "HIT" and h.get("cache-control") == "private, no-store"
      and titles(base_shared) == ["Purging cached pages by tag", "Caching until the next deploy"] and "articles" not in patches and "header" in patches,
      f"{s} {h.get('x-hermet-shared-renderer-cache')} {titles(base_shared)} patches={sorted(patches)}")
def tag_view(query, want_titles, name, extra=lambda html: True):
    s, h, b = req("/tags/cache" + query)
    shared, patches = split(b)
    got = titles(patches.get("articles", "")) if "articles" in patches else None
    check(name, s == 200 and h.get("x-hermet-shared-renderer-cache") == "HIT" and shared == base_shared and got == want_titles and extra(patches.get("articles", "")),
          f"{s} {h.get('x-hermet-shared-renderer-cache')} same shared HTML={shared == base_shared} island={got}")
tag_view("?sort=oldest", ["Shared HTML and Islands", "Caching until the next deploy"], "?sort=oldest: the same cached HTML, the Island sends the oldest two",
         lambda html: 'href="/tags/cache?sort=oldest&amp;page=2"' in html and ">Previous<" not in html)
tag_view("?page=2", ["Shared HTML and Islands"], "?page=2: the Island sends the third article, with Previous and no Next",
         lambda html: 'href="/tags/cache"' in html and ">Previous<" in html and ">Next<" not in html)
tag_view("?sort=oldest&page=2", ["Purging cached pages by tag"], "?sort=oldest&page=2: both names reach the Island")
tag_view("?utm_source=mail&x=%zz", None, "a query the Island did not declare (one pair broken): the same cached HTML, no Island sent")
tag_view("?sort=newest&page=1", None, "the default view spelled out in the query: no Island sent")
tag_view("?sort=%zz&page=2&utm=%zz", ["Shared HTML and Islands"], "a broken sort is dropped alone: page 2 in the default order")
tag_view("?sort=%3Cscript%3Ealert(1)%3C/script%3E&page=abc", None, "values that are not understood are the default view: no Island sent, nothing echoed")
tag_view("?page=9", [], "a page past the end: a note and a link back, not an error", lambda html: "No articles on this page" in html and 'href="/tags/cache"' in html)
tag_view("?sort=%zz&sort=oldest", None, "a name whose first pair is broken has no value: the second does not stand in (the default view, no Island sent)")
tag_view("?page=2&page=1", ["Shared HTML and Islands"], "a name twice: the first value")
for path in ("/tags/no-such-tag", "/tags/Cache", "/tags/100%25"):
    s, h, b = req(path)
    check(f"{path}: 404", s == 404, f"{s}")
s, h, b = req("/articles/purging-by-tag")
check("an article's tags link to their pages", 'class="tag" href="/tags/cache"' in b and 'href="/tags/purge"' in b, "")
# A required route value (RouteParams::require): there, not there, and asked for under a name the route does not have
s, h, b = req("/articles/forms-and-the-303")
check("require: the right name, an article that exists: 200", s == 200 and "Forms and the 303</h1>" in b, f"{s}")
s, h, b = req("/articles/no-such-article")
check("require: the right name, an article that does not exist: 404", s == 404, f"{s}")
# The check route is only in the build of mode local-checks (KB_CHECKS=1 says the Worker under test is that build)
s, h, b = req("/checks/route-param/1")
if os.environ.get("KB_CHECKS") == "1":
    check("require: a load asking for a name its route does not have: 500 (not 404), no-store, nothing of the reason in the body",
          s == 500 and h.get("cache-control") == "private, no-store" and "slug" not in b and "route parameter" not in b, f"{s} {h.get('cache-control')} {b[:60]!r}")
else:
    check("the check route is not in the production build: 404", s == 404, f"{s}")
# Search API
s, h, b = req("/api/search?q=cache%20purge", headers=SAME)
j = json.loads(b) if s == 200 else {}
check("search 'cache purge': 200, JSON, no-store", s == 200 and h.get("cache-control") == "private, no-store" and "application/json" in h.get("content-type", ""), f"{s} {h.get('cache-control')}")
check("search 'cache purge': the articles holding both words", [r["slug"] for r in j.get("results", [])] == ["purging-by-tag", "caching-until-the-next-deploy"] and j.get("words") == ["cache", "purge"], json.dumps([r["slug"] for r in j.get("results", [])]))
s, h, b = req("/api/search?q=CSV", headers=SAME)
check("search is case-insensitive ('CSV')", s == 200 and [r["slug"] for r in json.loads(b)["results"]] == ["downloads-for-one-user"], b[:120])
s, h, b = req("/api/search?q=%25", headers=SAME)
check("'%' matches itself (one article mentions %)", s == 200 and [r["slug"] for r in json.loads(b)["results"]] == ["search-with-a-get-api"], b[:160])
s, h, b = req("/api/search?q=zzzz", headers=SAME)
check("no match: 200, empty", s == 200 and json.loads(b)["results"] == [], b[:80])
s, h, b = req("/api/search?q=%20%20", headers=SAME)
check("spaces only: 200, no words, no results", s == 200 and json.loads(b) == {"words": [], "results": []}, b[:80])
s, h, b = req("/api/search", headers=SAME)
check("no q: 400", s == 400, f"{s}")
s, h, b = req("/api/search?q=cache", headers=["sec-fetch-site: cross-site"])
check("search from another site: 403", s == 403, f"{s}")
# CSV
s, h, b = req("/my/posts.csv", headers=SAME)
check("CSV as a guest: 401, no-store", s == 401 and h.get("cache-control") == "private, no-store", f"{s}")
expect = {
    "alice": ["id,title,status,url,updated_at", "4,\"Layouts, frames, and the header Island\",draft,,2026-11-27", "3,Where state lives,published,/articles/state-lives-on-the-server,2026-11-26", "2,Caching until the next deploy,published,/articles/caching-until-the-next-deploy,2026-11-06", "1,Shared HTML and Islands,published,/articles/shared-html-and-islands,2026-11-02"],
    "bob": ["id,title,status,url,updated_at", "7,\"Why \"\"same origin\"\" matters for GET APIs\",submitted,,2026-11-25", "6,Forms and the 303,published,/articles/forms-and-the-303,2026-11-14", "5,Purging cached pages by tag,published,/articles/purging-by-tag,2026-11-10"],
    "carol": ["id,title,status,url,updated_at", "10,\"'-- notes on webhooks, to sort out\",draft,,2026-11-28", "9,Downloads for one user,published,/articles/downloads-for-one-user,2026-11-22", "8,Searching with a GET API,published,/articles/search-with-a-get-api,2026-11-18"],
    "nobody-kb": ["id,title,status,url,updated_at"],
}
import tempfile
for name, lines in expect.items():
    jar = tempfile.mktemp()
    s, h, b = req("/login", "POST", ["origin: " + B, "content-type: application/x-www-form-urlencoded"] , f"name={name}&next=/", jar)
    check(f"login {name}: 303", s == 303, f"{s} {h.get('location')}")
    s, h, b = req("/my/posts.csv", headers=SAME, jar=jar)
    got = b.split("\r\n")
    check(f"CSV {name}: 200, text/csv, attachment, only own rows, CRLF", s == 200 and h.get("content-type") == "text/csv; charset=utf-8" and 'attachment; filename="my-posts.csv"' in h.get("content-disposition", "") and got == lines + [""], f"{s} {h.get('content-type')} {h.get('content-disposition')} {got[:3]}")
    if name == "alice":
        s, h, b = req("/my/posts.csv", headers=["sec-fetch-site: cross-site"], jar=jar)
        check("CSV from another site, with alice's cookie: 403", s == 403, f"{s}")
        s, h, b = req("/", jar=jar)
        check("header island for alice: name and CSV link", 'Logged in as <strong>alice</strong>' in b and 'href="/my/posts.csv"' in b, "")
    os.remove(jar)
sys.exit(1 if ng else 0)
