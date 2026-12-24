#!/usr/bin/env python3
# The languages sample served by hermet dev (no Node.js, no Wrangler; nothing reaches Cloudflare):
#   hermet build && sh ../../scripts/with-hermet-dev.sh 8812 /en default python3 tests/local.py 8812
#   hermet build --mode local-checks && printf 'CHECKS_WEBHOOK_SECRET=whsec_local_test\n' > .dev.vars \
#     && sh ../../scripts/with-hermet-dev.sh 8812 /checks/api local-checks python3 tests/local.py 8812 local-checks
# The WebSocket client is the one of examples/websocket-checks (tests/ws.py there).
#
# Mode default:
#  1. Each generated page is at the URL of each of its languages, with its lang, and the top page of each language
#  2. A post is at the URLs of the languages it was written in only: /ja/posts/b and /en/posts/c are 404
#  3. A path without a language goes to the visitor's language among those the post was written in, and is a 404
#     when it was written in none; the redirect is private, no-store, and varies on Accept-Language. A path with a /
#     at its end first goes to the path without it (308), as on every site
#  4. The page rendered on request is in each language, with its Server Island in the language of the page
#  5. The page marked .unlocalized() is at its path only
#  6. The sitemap lists the URLs that were written. A generated page has its canonical URL, and names the languages it
#     was written in (hreflang, x-default) when they are more than one
#  7. The folder of Markdown (content/docs/en/, content/docs/ja/): each page at the URL of its language, with its lang,
#     its links and its navigation in that language; a page one language has not is a 404 in it; a path without a
#     language goes to a language the folder has the page in (308 first for a / at its end), and a path under the
#     folder that no language has is a 404
# Mode local-checks: an API, a webhook and a WebSocket route answer at the URLs they have without languages, and at
# no language's path
import hashlib, hmac, json, os, re, sys, time
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "websocket-checks", "tests"))
import ws
from ws import Client, check, curl, finish

ws.PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8812
ws.HOST = f"127.0.0.1:{ws.PORT}"
B = f"http://{ws.HOST}"
MODE = sys.argv[2] if len(sys.argv) > 2 else "default"

def get(path, *headers):
    """The status, the headers (lowercase names) and the body of a GET, without following a redirect."""
    args = ["-D", "-", "-w", "__S__%{http_code}"]
    for h in headers:
        args += ["-H", h]
    out = curl(*args, B + path)
    text, status = out.rsplit("__S__", 1)
    head, _, body = text.partition("\r\n\r\n")
    return int(status), {k.lower(): v.strip() for k, v in re.findall(r"(?m)^([A-Za-z-]+): (.*?)\r?$", head)}, body

def status(path, *headers):
    return get(path, *headers)[0]

def redirect(path, accept):
    code, h, _ = get(path, "accept-language: " + accept)
    return code, h.get("location", "").replace(B, ""), h

if MODE == "default":
    # 1. Generated pages, in each language
    for path, lang, text in [("/en", "en", "Posts"), ("/ja", "ja", "投稿"), ("/en/posts/a", "en", "Hello"), ("/ja/posts/a", "ja", "こんにちは"), ("/en/posts/b", "en", "Only in English"), ("/ja/posts/c", "ja", "日本語だけ")]:
        code, _, body = get(path)
        check(f"{path}: 200, lang={lang}", code == 200 and f'<html lang="{lang}"' in body and text in body, f"{code} {body[:200]}")
    _, _, home_en = get("/en")
    check("the English top page links to /en/hello in English", '<a href="/en/hello">Hello</a>' in home_en, home_en)
    _, _, home_ja = get("/ja")
    check("the Japanese top page lists the posts written in Japanese only", "/ja/posts/a" in home_ja and "/ja/posts/c" in home_ja and "posts/b" not in home_ja, home_ja)
    check("the Japanese top page links to /ja/hello in Japanese", '<a href="/ja/hello">こんにちは</a>' in home_ja and "Hello" not in home_ja, home_ja)

    # 2. No translation: a 404, and no page of another language in its place
    for path in ["/ja/posts/b", "/en/posts/c", "/en/posts/zzz"]:
        code, _, body = get(path)
        check(f"{path}: 404", code == 404 and "<html" not in body, f"{code} {body[:200]}")

    # 3. A path without a language
    for path, accept, to in [("/posts/a", "ja", "/ja/posts/a"), ("/posts/a", "en-US,en;q=0.9", "/en/posts/a"), ("/posts/a", "fr", "/en/posts/a"),
                             ("/posts/b", "ja", "/en/posts/b"), ("/posts/c", "en", "/ja/posts/c"), ("/", "ja-JP,ja;q=0.9", "/ja")]:
        code, location, h = redirect(path, accept)
        check(f"{path} with Accept-Language {accept}: 302 to {to}", code == 302 and location == to, f"{code} {location}")
    code, _, h = redirect("/posts/b", "ja")
    check("the redirect is the visitor's: private, no-store, and it varies on Accept-Language", h.get("cache-control") == "private, no-store" and h.get("vary", "").lower() == "accept-language", h)
    code, location, _ = redirect("/posts/a/", "ja")
    check("/posts/a/: 308 to /posts/a, as on every site, before its language is chosen", code == 308 and location == "/posts/a", f"{code} {location}")
    code, location, _ = redirect("/posts/zzz", "ja")
    check("a post written in no language: 404, with no redirect", code == 404 and location == "", f"{code} {location}")

    # 4. Rendered on request, with a Server Island in the page's language
    for path, lang, heading, copy, greeting, absent in [
        ("/en/hello", "en", "Hello", "<p>This copy is at <code>/en/hello</code>.</p>", "Welcome, visitor.", None),
        ("/ja/hello", "ja", "こんにちは", "<p>このページは <code>/ja/hello</code> にあります。</p>", "ようこそ。", "This copy is at"),
    ]:
        code, _, body = get(path)
        check(f"{path}: 200 in {lang}, at its own URL, with the Island in {lang}", code == 200 and f'<html lang="{lang}"' in body and heading in body and copy in body and greeting in body and (absent is None or absent not in body), f"{code} {body[:400]}")
    code, location, _ = redirect("/hello", "ja")
    check("/hello: 302 to /ja/hello", code == 302 and location == "/ja/hello", f"{code} {location}")

    # 5. One page at its path only
    check("/status: 200, and /en/status, /ja/status: 404", status("/status") == 200 and status("/en/status") == 404 and status("/ja/status") == 404)

    # 6. The sitemap
    sitemap = get("/sitemap.xml")[2]
    listed = re.findall(r"<loc>https://languages\.example([^<]*)</loc>", sitemap)
    docs = ["/en/docs/", "/en/docs/start/", "/en/docs/english-only/", "/ja/docs/", "/ja/docs/start/", "/ja/docs/japanese-only/"]
    check("sitemap.xml lists the URLs that were written", sorted(listed) == sorted(["/en", "/ja", "/en/posts/a", "/ja/posts/a", "/en/posts/b", "/ja/posts/c"] + docs), listed)

    # ... and in each page's <head>: its own canonical URL, and the languages it was written in
    def head_links(path):
        head = get(path)[2].split("</head>")[0]
        canonical = re.findall(r'<link rel="canonical" href="https://languages\.example([^"]*)">', head)
        return canonical, re.findall(r'<link rel="alternate" hreflang="([^"]*)" href="https://languages\.example([^"]*)">', head)
    for en, ja in [("/en", "/ja"), ("/en/posts/a", "/ja/posts/a"), ("/en/docs/", "/ja/docs/"), ("/en/docs/start/", "/ja/docs/start/")]:
        for path in [en, ja]:
            canonical, languages = head_links(path)
            check(f"{path}: canonical is itself, and hreflang en, ja and x-default (the English page)", canonical == [path] and languages == [("en", en), ("ja", ja), ("x-default", en)], (canonical, languages))
            check(f"{path}: each URL it names is in the sitemap", all(url in listed for _, url in languages), languages)
    for path in ["/en/posts/b", "/ja/posts/c", "/en/docs/english-only/", "/ja/docs/japanese-only/"]:
        check(f"{path}: written in one language, so canonical and no hreflang", head_links(path) == ([path], []), head_links(path))
    check("/en/hello, rendered on request: canonical and no hreflang", head_links("/en/hello") == (["/en/hello"], []), head_links("/en/hello"))

    # 7. The folder of Markdown in both languages
    for path, lang, title in [("/en/docs/", "en", "Documentation"), ("/en/docs/start/", "en", "Getting started"), ("/en/docs/english-only/", "en", "Notes in English only"),
                              ("/ja/docs/", "ja", "ドキュメント"), ("/ja/docs/start/", "ja", "はじめに"), ("/ja/docs/japanese-only/", "ja", "日本語だけのメモ")]:
        code, _, body = get(path)
        check(f"{path}: 200, lang={lang} dir=ltr, {title}", code == 200 and f'<html lang="{lang}" dir="ltr">' in body and f"<title>{title}</title>" in body, f"{code} {body[:300]}")
    _, _, start_ja = get("/ja/docs/start/")
    check("a relative link is to the page of the same language", '<a href="/ja/docs/">ドキュメント</a>' in start_ja and '<a href="/ja/docs/japanese-only/">日本語だけのメモ</a>' in start_ja, start_ja)
    check("{nav} has the pages of the page's language only", '<a href="/ja/docs/start/" aria-current="page">はじめに</a>' in start_ja and "/en/docs/" not in start_ja.split("</head>")[1], start_ja)
    _, _, home_ja = get("/ja/docs/")
    check("a link by its path to another language, with its heading", '<a href="/en/docs/start/#c-install">/en/docs/start/</a>' in home_ja, home_ja)
    # (with a / at its end, a URL no file answers goes first to the path without it, as on every site)
    for path in ["/ja/docs/english-only", "/en/docs/japanese-only", "/en/docs/none"]:
        check(f"{path}: 404", status(path) == 404)
    for path, accept, to in [("/docs/start", "ja", "/ja/docs/start/"), ("/docs/start", "en-US,en;q=0.9", "/en/docs/start/"), ("/docs/start", "fr", "/en/docs/start/"),
                             ("/docs", "ja", "/ja/docs/"), ("/docs/english-only", "ja", "/en/docs/english-only/"), ("/docs/japanese-only", "en", "/ja/docs/japanese-only/")]:
        code, location, h = redirect(path, accept)
        check(f"{path} with Accept-Language {accept}: 302 to {to}", code == 302 and location == to and h.get("cache-control") == "private, no-store", f"{code} {location} {h}")
    code, location, _ = redirect("/docs/start/", "ja")
    check("/docs/start/: 308 to /docs/start first, as on every site", code == 308 and location == "/docs/start", f"{code} {location}")
    code, location, _ = redirect("/docs/none", "ja")
    check("a page of the folder in no language: 404, with no redirect", code == 404 and location == "", f"{code} {location}")
else:
    # The API: at its path, and at no language's path
    code, _, body = get("/checks/api?q=x")
    check("the API answers at /checks/api", code == 200 and json.loads(body) == {"route": "api", "q": "x"}, f"{code} {body[:200]}")
    check("... and not at /en/checks/api", status("/en/checks/api?q=x") == 404)
    # The webhook: a signed event is taken at its path
    payload = json.dumps({"id": "evt_1"})
    t = str(int(time.time()))
    signature = hmac.new(b"whsec_local_test", f"{t}.{payload}".encode(), hashlib.sha256).hexdigest()
    def hook(path, sign=True):
        headers = ["-H", "content-type: application/json"] + (["-H", f"stripe-signature: t={t},v1={signature}"] if sign else [])
        return curl("-o", "/dev/null", "-w", "%{http_code}", "-X", "POST", *headers, "--data", payload, B + path)
    check("the webhook takes a signed event at /checks/webhook", hook("/checks/webhook") == "200", hook("/checks/webhook"))
    check("... refuses one without a signature", hook("/checks/webhook", sign=False) in ("400", "401"), hook("/checks/webhook", sign=False))
    check("... and is not at /ja/checks/webhook", hook("/ja/checks/webhook") in ("404", "405"), hook("/ja/checks/webhook"))
    # The WebSocket route
    client = Client("/checks/rooms/one/ws", origin=B)
    check("the WebSocket route answers the handshake at its path: 101", client.status == 101, client.head)
    if client.status == 101:
        check("... and the room opens", client.line() == {"kind": "hello", "room": "echo"})
        client.say("hi")
        check("... and answers", client.line() == {"kind": "heard", "text": "hi"})
        client.close()
    check("... and not at /ja/checks/rooms/one/ws", Client("/ja/checks/rooms/one/ws", origin=B).status == 404)
finish()
