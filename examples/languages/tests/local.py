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
#  6. The sitemap lists the URLs that were written
# Mode local-checks: an API, a webhook and a WebSocket route answer at the URLs they have without languages, and at
# no language's path. Then the cache and the purges of a page in languages (the Gate says what the Renderer's cache
# answered, hermet dev's stand-in here, in x-hermet-renderer-cache: MISS or HIT):
#  7. A note is cached in each language, one entry each. A purge of the Japanese copy alone leaves the English one a HIT
#  8. A 404 cached in a language with no text yet is gone after a translation is added and every language is purged
#  9. A page kept across deploys is purged the same way, in one language or in all
# 10. A page at its path only is one entry: its language paths are 404s that are never cached
# 11. A queue's consumer writes and purges as the form does (hermet dev queue)
import hashlib, hmac, json, os, re, subprocess, sys, time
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
    _, _, home_ja = get("/ja")
    check("the Japanese top page lists the posts written in Japanese only", "/ja/posts/a" in home_ja and "/ja/posts/c" in home_ja and "posts/b" not in home_ja, home_ja)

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
    for path, lang, heading, greeting in [("/en/hello", "en", "Hello", "Welcome, visitor."), ("/ja/hello", "ja", "こんにちは", "ようこそ。")]:
        code, _, body = get(path)
        check(f"{path}: 200 in {lang}, at its own URL, with the Island in {lang}", code == 200 and f'<html lang="{lang}"' in body and heading in body and f"<code>{path}</code>" in body and greeting in body, f"{code} {body[:400]}")
    code, location, _ = redirect("/hello", "ja")
    check("/hello: 302 to /ja/hello", code == 302 and location == "/ja/hello", f"{code} {location}")

    # 5. One page at its path only
    check("/status: 200, and /en/status, /ja/status: 404", status("/status") == 200 and status("/en/status") == 404 and status("/ja/status") == 404)

    # 6. The sitemap
    sitemap = get("/sitemap.xml")[2]
    listed = re.findall(r"<loc>https://languages\.example([^<]*)</loc>", sitemap)
    check("sitemap.xml lists the URLs that were written", sorted(listed) == sorted(["/en", "/ja", "/en/posts/a", "/ja/posts/a", "/en/posts/b", "/ja/posts/c"]), listed)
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

    def cached(path):
        """The status, what the Renderer's cache answered, and the note's text of a GET."""
        code, h, body = get(path)
        note = re.search(r'<p class="note">([^<]*)</p>', body)
        return code, h.get("x-hermet-renderer-cache", ""), note.group(1) if note else None

    def write(id, lang, text, purge):
        """The form: writes a note's text and purges its pages in that language alone (one) or in every language."""
        return curl("-o", "/dev/null", "-w", "%{http_code}", "-X", "POST", "-H", "origin: " + B, "--data-urlencode", f"id={id}", "--data-urlencode", f"lang={lang}",
                    "--data-urlencode", f"text={text}", "--data-urlencode", f"purge={purge}", B + "/checks/notes")

    # A note's text is the same at /checks/notes/{id} and /checks/kept/{id}: each loop takes a note of its own
    for page, id in [("notes", 1), ("kept", 3)]:
        en, ja = f"/en/checks/{page}/{id}", f"/ja/checks/{page}/{id}"
        # 7. Cached in each language, one entry each
        check(f"{page}: the English text is written (303)", write(id, "en", f"{page} one", "every") == "303")
        check(f"{en}: 200 MISS, then HIT", cached(en) == (200, "MISS", f"{page} one") and cached(en) == (200, "HIT", f"{page} one"), cached(en))
        # 8. No Japanese text yet: a 404, cached as one
        check(f"{ja}: 404 MISS, then a cached 404 (HIT)", cached(ja)[:2] == (404, "MISS") and cached(ja)[:2] == (404, "HIT"), cached(ja))
        # A translation added: every language is purged, the cached 404 with it
        check(f"{page}: the Japanese text is added, every language purged (303)", write(id, "ja", f"{page} 一", "every") == "303")
        check(f"{ja}: the cached 404 is gone: 200 MISS with the text", cached(ja) == (200, "MISS", f"{page} 一"), cached(ja))
        check(f"{en}: purged too (every language): MISS", cached(en) == (200, "MISS", f"{page} one"), cached(en))
        check(f"{ja} and {en}: HIT again", cached(ja)[1] == "HIT" and cached(en)[1] == "HIT")
        # One translation changed: that language alone
        check(f"{page}: the Japanese text changes, Japanese purged alone (303)", write(id, "ja", f"{page} 二", "one") == "303")
        check(f"{ja}: MISS with the new text", cached(ja) == (200, "MISS", f"{page} 二"), cached(ja))
        check(f"{en}: still a HIT, with what it had", cached(en) == (200, "HIT", f"{page} one"), cached(en))

    # 10. At its path only: one entry, and no entry at a language's path
    plain = "/checks/plain/1"
    check("plain: the text is written (303)", write(1, "plain", "plain one", "one") == "303")
    check(f"{plain}: 200 MISS, then HIT", cached(plain) == (200, "MISS", "plain one") and cached(plain) == (200, "HIT", "plain one"))
    for path in ["/en" + plain, "/ja" + plain]:
        first, second = cached(path), cached(path)
        check(f"{path}: 404, and never cached", first[0] == 404 and second[0] == 404 and first[1] != "HIT" and second[1] != "HIT", (first, second))
    check("plain: the text changes, its one URL purged (303)", write(1, "plain", "plain two", "one") == "303")
    check(f"{plain}: MISS with the new text", cached(plain) == (200, "MISS", "plain two"), cached(plain))

    # 11. The queue's consumer, as the form: a Japanese text added to note 2, every language purged
    en, ja = "/en/checks/notes/2", "/ja/checks/notes/2"
    check("note 2: the English text is written (303)", write(2, "en", "two", "every") == "303")
    cached(en), cached(ja)
    check(f"{en} HIT and {ja} a cached 404", cached(en)[1] == "HIT" and cached(ja)[:2] == (404, "HIT"))
    queued = subprocess.run([os.environ.get("HERMET", "hermet"), "dev", "queue", "TRANSLATED", json.dumps({"id": "2", "lang": "ja", "text": "二", "every": True}), "--mode", "local-checks"],
                            cwd=os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."), capture_output=True)
    out = queued.stdout.decode("utf-8") + queued.stderr.decode("utf-8")
    check("hermet dev queue: the consumer finishes the message (exit 0)", queued.returncode == 0 and out.startswith("Done: TRANSLATED finished the message"), out.strip())
    check(f"{ja}: the cached 404 is gone: 200 MISS with the text", cached(ja) == (200, "MISS", "二"), cached(ja))
    check(f"{en}: purged too: MISS", cached(en) == (200, "MISS", "two"), cached(en))
finish()
