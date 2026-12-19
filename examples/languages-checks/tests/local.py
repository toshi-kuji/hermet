#!/usr/bin/env python3
# The cache and the purges of a page in languages (Issue #302, part 5), on hermet dev (no Node.js, no Wrangler; nothing
# reaches Cloudflare). In this folder:
#   hermet build && sh ../../scripts/with-hermet-dev.sh 8813 /checks/up default python3 tests/local.py 8813
# HERMET names the hermet executable (default: hermet on PATH), for hermet dev queue.
#
# The Gate says what the Renderer's cache answered (hermet dev's stand-in for it here) in x-hermet-renderer-cache:
# MISS or HIT. A page shows the note's text it was rendered with, so a cached copy is seen to keep an old text.
#  1. A note is cached in each language, one entry each, with one policy for all
#  2. A 404 cached in a language with no text yet is gone after a translation is added and every language is purged
#  3. A purge of the Japanese copy alone: the Japanese copy has its new text, and the English copy is still a HIT with
#     its old text, though the English text changed too
#  4. A page kept across deploys is purged the same way, in one language or in every language
#  5. A page at its path only is one entry: its language paths are 404s that are never cached
#  6. A queue's consumer writes and purges as the form does (hermet dev queue), for a page and a page kept across
#     deploys: in every language, and in Japanese alone
#  7. A form that takes the language (Form::with_context, Issue #302 part 6): each page writes the field
#     {hermet:lang-field} in its language, in its form, in a part its load renders and in a Server Island; a name that is
#     accepted goes to the thanks page in the form's language; one that is not shows the page again (422) in that
#     language, with the reasons in it, and its Island in it; a field that is missing, empty, sent twice or not a
#     language of the site is a 400
#  8. A page a form shows again whose second Island takes another language type than the form's: 500, and neither of
#     its Islands is called, the first one included
#  9. {hermet:lang-field} written where no language is known (a form without the language, an API): written as nothing.
#     The page a form shows again with it is a 500; a redirect and an API's answer are left as they are; a Server Island
#     that writes it fails and keeps its placeholder
import json, os, re, subprocess, sys, urllib.parse
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "websocket-checks", "tests"))
import ws
from ws import check, curl, finish

ws.PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8813
B = f"http://127.0.0.1:{ws.PORT}"
SITE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")

def cached(path):
    """The status, what the Renderer's cache answered, and the note's text of a GET."""
    out = curl("-D", "-", "-w", "__S__%{http_code}", B + path)
    text, status = out.rsplit("__S__", 1)
    head, _, body = text.partition("\r\n\r\n")
    headers = {k.lower(): v.strip() for k, v in re.findall(r"(?m)^([A-Za-z-]+): (.*?)\r?$", head)}
    note = re.search(r'<p class="note">([^<]*)</p>', body)
    return int(status), headers.get("x-hermet-renderer-cache", ""), note.group(1) if note else None

def write(id, lang, text, purge):
    """The form: writes a note's text and purges its pages in that language (one), in every language, or none."""
    return curl("-o", "/dev/null", "-w", "%{http_code}", "-X", "POST", "-H", "origin: " + B, "--data-urlencode", f"id={id}", "--data-urlencode", f"lang={lang}",
                "--data-urlencode", f"text={text}", "--data-urlencode", f"purge={purge}", B + "/checks/notes")

# A note's text is the same at /checks/notes/{id} and /checks/kept/{id}: each round takes a note of its own
for page, id in [("notes", 1), ("kept", 3)]:
    en, ja = f"/en/checks/{page}/{id}", f"/ja/checks/{page}/{id}"
    # 1. Cached in each language
    check(f"{page}: the English text is written (303)", write(id, "en", "one", "every") == "303")
    check(f"{en}: 200 MISS, then HIT", cached(en) == (200, "MISS", "one") and cached(en) == (200, "HIT", "one"), cached(en))
    # 2. No Japanese text yet: a 404, cached as one. A translation added, every language purged: the 404 goes
    check(f"{ja}: 404 MISS, then a cached 404 (HIT)", cached(ja)[:2] == (404, "MISS") and cached(ja)[:2] == (404, "HIT"), cached(ja))
    check(f"{page}: the Japanese text is added, every language purged (303)", write(id, "ja", "一", "every") == "303")
    check(f"{ja}: the cached 404 is gone: 200 MISS with the text", cached(ja) == (200, "MISS", "一"), cached(ja))
    check(f"{en}: purged too: MISS", cached(en) == (200, "MISS", "one"), cached(en))
    check(f"{ja} and {en}: HIT again", cached(ja)[1] == "HIT" and cached(en)[1] == "HIT")
    # 3. The English text changes with no purge, then the Japanese one with a purge of Japanese alone
    check(f"{page}: the English text changes, nothing purged (303)", write(id, "en", "two", "none") == "303")
    check(f"{page}: the Japanese text changes, Japanese purged alone (303)", write(id, "ja", "二", "one") == "303")
    check(f"{ja}: MISS with its new text", cached(ja) == (200, "MISS", "二"), cached(ja))
    check(f"{en}: still a HIT, with its old text (the purge of Japanese left it)", cached(en) == (200, "HIT", "one"), cached(en))
    # Every language purged: the English copy gets its new text
    check(f"{page}: the English text is written again, every language purged (303)", write(id, "en", "two", "every") == "303")
    check(f"{en}: MISS with its new text", cached(en) == (200, "MISS", "two"), cached(en))
    check(f"{ja}: MISS too, with its text", cached(ja) == (200, "MISS", "二"), cached(ja))

# 5. At its path only: one entry, and no entry at a language's path
plain = "/checks/plain/1"
check("plain: the text is written (303)", write(1, "plain", "plain one", "one") == "303")
check(f"{plain}: 200 MISS, then HIT", cached(plain) == (200, "MISS", "plain one") and cached(plain) == (200, "HIT", "plain one"))
for path in ["/en" + plain, "/ja" + plain]:
    first, second = cached(path), cached(path)
    check(f"{path}: 404, and never cached", first[0] == 404 and second[0] == 404 and "HIT" not in (first[1], second[1]), (first, second))
check("plain: the text changes, nothing purged (303)", write(1, "plain", "plain two", "none") == "303")
check(f"{plain}: still a HIT with its old text", cached(plain) == (200, "HIT", "plain one"), cached(plain))
check("plain: its one URL purged (303)", write(1, "plain", "plain two", "one") == "303")
check(f"{plain}: MISS with the new text", cached(plain) == (200, "MISS", "plain two"), cached(plain))

# 6. The queue's consumer, as the form, for a page and a page kept across deploys (notes 2 and 4): a Japanese text
#    added, every language purged; then a Japanese text changed, Japanese purged alone; then every language again
def queue(id, lang, text, purge):
    """hermet dev queue: the consumer writes a note's text and purges as the form does. Whether it finished the message."""
    message = json.dumps({"id": str(id), "lang": lang, "text": text, "purge": purge})
    queued = subprocess.run([os.environ.get("HERMET", "hermet"), "dev", "queue", "TRANSLATED", message], cwd=SITE, capture_output=True)
    out = queued.stdout.decode("utf-8") + queued.stderr.decode("utf-8")
    return queued.returncode == 0 and out.startswith("Done: TRANSLATED finished the message"), out.strip()

for page, id in [("notes", 2), ("kept", 4)]:
    en, ja = f"/en/checks/{page}/{id}", f"/ja/checks/{page}/{id}"
    check(f"{page} {id}: the English text is written (303)", write(id, "en", "one", "every") == "303")
    cached(en), cached(ja)
    check(f"{en} a HIT and {ja} a cached 404", cached(en)[1] == "HIT" and cached(ja)[:2] == (404, "HIT"))
    check("queue: the Japanese text is added, every language purged (exit 0)", *queue(id, "ja", "一", "every"))
    check(f"{ja}: the cached 404 is gone: 200 MISS with the text", cached(ja) == (200, "MISS", "一"), cached(ja))
    check(f"{en}: purged too: MISS", cached(en) == (200, "MISS", "one"), cached(en))
    check(f"{ja} and {en}: HIT again", cached(ja)[1] == "HIT" and cached(en)[1] == "HIT")
    check(f"{page} {id}: the English text changes, nothing purged (303)", write(id, "en", "two", "none") == "303")
    check("queue: the Japanese text changes, Japanese purged alone (exit 0)", *queue(id, "ja", "二", "one"))
    check(f"{ja}: MISS with its new text", cached(ja) == (200, "MISS", "二"), cached(ja))
    check(f"{en}: still a HIT, with its old text (the purge of Japanese left it)", cached(en) == (200, "HIT", "one"), cached(en))
    check("queue: the English text is written again, every language purged (exit 0)", *queue(id, "en", "three", "every"))
    check(f"{en}: MISS with its new text", cached(en) == (200, "MISS", "three"), cached(en))
    check(f"{ja}: MISS too, with its text", cached(ja) == (200, "MISS", "二"), cached(ja))

# 7. The form in the language of its page
def field(tag):
    return f'<input type="hidden" name="hermet-lang" value="{tag}">'

def got(path):
    """The status and the body of a GET."""
    out = curl("-w", "__S__%{http_code}", B + path)
    body, status = out.rsplit("__S__", 1)
    return int(status), body

def contact(*fields, path="/checks/contact"):
    """A form, the contact form by default, with the pairs as sent (a name can be sent twice): the status, the Location,
    and the body."""
    args = ["-D", "-", "-w", "__S__%{http_code}", "-X", "POST", "-H", "origin: " + B, "-H", "content-type: application/x-www-form-urlencoded", "--data", "&".join(
        f"{k}={urllib.parse.quote_plus(v)}" if v is not None else k for k, v in fields)]
    out = curl(*args, B + path)
    text, status = out.rsplit("__S__", 1)
    head, _, body = text.partition("\r\n\r\n")
    location = re.search(r"(?mi)^location: (.*?)\r?$", head)
    return int(status), location.group(1) if location else None, body

def in_language(body, tag, other):
    """The page is written in `tag`: <html lang>, the field in the form, the part and the Island, and the Island's language."""
    return (f'<html lang="{tag}"' in body and body.count(field(tag)) == 3 and field(other) not in body
            and f'<p class="where">{tag}</p>' in body)

for tag, other in [("en", "ja"), ("ja", "en")]:
    status, body = got(f"/{tag}/checks/contact")
    check(f"/{tag}/checks/contact: the field in {tag} in the form, the part and the Island", status == 200 and in_language(body, tag, other), body)
status, location, _ = contact(("hermet-lang", "ja"), ("name", "Aki"))
check("ja, accepted: 303 to the Japanese thanks page", (status, location) == (303, "/ja/checks/thanks"), (status, location))
check("/ja/checks/thanks: in Japanese", "送信しました" in got("/ja/checks/thanks")[1])
status, location, _ = contact(("name", "Aki"), ("hermet-lang", "en"))
check("en, accepted: 303 to the English thanks page", (status, location) == (303, "/en/checks/thanks"), (status, location))
status, _, body = contact(("hermet-lang", "ja"), ("name", ""))
check("ja, no name: 422 in Japanese, with the Japanese reason", status == 422 and in_language(body, "ja", "en") and "お名前を入力してください。" in body, (status, body))
status, _, body = contact(("hermet-lang", "ja"), ("name", "あ" * 21))
check("ja, a name too long: 422 with the Japanese reason and what was sent", status == 422 and "20文字以内で入力してください。" in body and "あ" * 21 in body, (status, body))
status, _, body = contact(("hermet-lang", "en"), ("name", ""))
check("en, no name: 422 in English, with Hermet's English reason", status == 422 and in_language(body, "en", "ja") and "This field is required." in body, (status, body))
for fields, why in [
    ([("name", "Aki")], "missing"),
    ([("hermet-lang", ""), ("name", "Aki")], "empty"),
    ([("hermet-lang", None), ("name", "Aki")], "empty, without ="),
    ([("hermet-lang", "ja"), ("hermet-lang", "ja"), ("name", "Aki")], "twice"),
    ([("hermet-lang", "ja"), ("name", "Aki"), ("hermet-lang", "en")], "twice, two languages"),
    ([("hermet-lang", "fr"), ("name", "Aki")], "not a language of the site"),
    ([("hermet-lang", "JA"), ("name", "Aki")], "not as Hermet writes it"),
    ([("hermet-lang", "/ja"), ("name", "Aki")], "a URL's prefix"),
]:
    status, location, _ = contact(*fields)
    check(f"the field {why}: 400, and the handler is not called", (status, location) == (400, None), (status, location))

# 8. An Island of another language type on a page a form shows again
check("/checks/island-calls: no Island called yet", got("/checks/island-calls") == (200, "0"), got("/checks/island-calls"))
status, _, body = contact(("hermet-lang", "ja"), path="/checks/mixed")
check("/checks/mixed: 500, the page is not shown", status == 500 and 'class="where"' not in body, (status, body))
check("/checks/island-calls: neither Island was called, the first one included", got("/checks/island-calls") == (200, "0"), got("/checks/island-calls"))

# 9. The field where no language is known
status, _, body = contact(("show", "page"), path="/checks/no-language")
check("a form without the language shows a page with the field: 500", status == 500 and "hermet-lang" not in body, (status, body))
status, location, _ = contact(("show", "redirect"), path="/checks/no-language")
check("a form without the language renders the field, then redirects: the 303 is left as it is", (status, location) == (303, "/en/checks/thanks"), (status, location))
status, _, body = contact(("show", "island"), path="/checks/no-language")
check("a page shown again whose Island writes the field: 422, the Island fails, and its placeholder is kept",
      status == 422 and 'data-island="bare"' in body and 'class="where"' not in body and "hermet-lang" not in body, (status, body))
status, body = got("/checks/no-language")
check("an API that renders the field: 200 as it is, without the field", status == 200 and 'class=\\"part\\"' in body and "hermet-lang" not in body, (status, body))
finish()
