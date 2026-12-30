#!/usr/bin/env python3
# The cache and the purges of a page in languages (Issue #302, part 5), on hermet dev (no Node.js, no Wrangler; nothing
# reaches Cloudflare). In this folder:
#   hermet build && sh ../../scripts/with-hermet-dev.sh 8813 /checks/up default python3 tests/local.py 8813
# HERMET names the hermet executable (default: hermet on PATH), for hermet dev queue.
#
# The Gate says what the Shared Renderer's cache answered (hermet dev's stand-in for it here) in x-hermet-shared-renderer-cache:
# MISS or HIT. A page shows the note's text it was rendered with, so a cached copy is seen to keep an old text.
#  1. A note is cached in each language, one entry each, with one policy for all
#  2. A 404 cached in a language with no text yet is gone after a translation is added and every language is purged
#  3. A purge of the Japanese copy alone: the Japanese copy has its new text, and the English copy is still a HIT with
#     its old text, though the English text changed too
#  4. A page kept across deploys is purged the same way, in one language or in every language
#     1 to 4 also follow the hreflang links of the note, from the languages its load says (ctx.set_available_languages,
#     Issue #515): none while it is in English alone, both languages and x-default on each copy once the Japanese text
#     is added and every language purged, and none again once it is removed and every language purged
#  5. A page at its path only is one entry: its language paths are 404s that are never cached
#  6. A queue's consumer writes and purges as the form does (hermet dev queue), for a page and a page kept across
#     deploys: in every language, and in Japanese alone
#  7. A form that takes the language (context::Form<Lang>, Issue #302 part 6): each page writes the field
#     {hermet:lang-field} in its language, in its form, in a part its load renders and in a Server Island; a name that is
#     accepted goes to the thanks page in the form's language; one that is not shows the page again (422) in that
#     language, with the reasons in it, and its Island in it; a field that is missing, empty, sent twice or not a
#     language of the site is a 400
#  8. A page a form shows again whose second Island takes another language type than the form's: 500, and neither of
#     its Islands is called, the first one included
#  9. {hermet:lang-field} written where no language is known (a form without the language, an API): written as nothing.
#     The page a form shows again with it is a 500; a redirect and an API's answer are left as they are; a Server Island
#     that writes it fails and keeps its placeholder
# 10. The login by a code sent by email (Issue #302 part 6-b), on a site with a prefix on every language. A guest is sent
#     to the login page in the language of the page they opened (from a page at its path only, and from a form for
#     members without a page known, the default language's). With `with_locale`: the page shown again for an address or
#     a code, the email, the code page and the page after the login are in the language of the form sent (the code
#     form's for the last), and `next` is kept as it was sent, in its language or at its path only. A field of the
#     language that is missing, sent twice or not a language of the site is a 400 before an email is sent or a code is
#     counted: the limits of the address and of the request are left as they were. Without `with_locale`: the login page
#     is in the language of its URL, and the rest in the default language. hermet dev keeps each email as a file under
#     .hermet/dev/default/mail/MAIL/
import glob, json, os, re, subprocess, sys, urllib.parse
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "websocket-checks", "tests"))
import ws
from ws import check, curl, finish

ws.PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8813
B = f"http://127.0.0.1:{ws.PORT}"
SITE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")

def cached(path):
    """The status, what the Shared Renderer's cache answered, and the note's text of a GET."""
    out = curl("-D", "-", "-w", "__S__%{http_code}", B + path)
    text, status = out.rsplit("__S__", 1)
    head, _, body = text.partition("\r\n\r\n")
    headers = {k.lower(): v.strip() for k, v in re.findall(r"(?m)^([A-Za-z-]+): (.*?)\r?$", head)}
    note = re.search(r'<p class="note">([^<]*)</p>', body)
    return int(status), headers.get("x-hermet-shared-renderer-cache", ""), note.group(1) if note else None

def languages(path):
    """What the Shared Renderer's cache answered, and the page's hreflang links as {language: path}."""
    out = curl("-D", "-", B + path)
    head, _, body = out.partition("\r\n\r\n")
    cache = re.search(r"(?mi)^x-hermet-shared-renderer-cache: (.*?)\r?$", head)
    links = re.findall(r'<link rel="alternate" hreflang="([^"]*)" href="https://languages-checks\.example([^"]*)">', body.split("</head>")[0])
    return cache.group(1) if cache else "", links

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
    check(f"{en}: in English alone, so no hreflang", languages(en) == ("HIT", []), languages(en))
    # 2. No Japanese text yet: a 404, cached as one. A translation added, every language purged: the 404 goes
    check(f"{ja}: 404 MISS, then a cached 404 (HIT)", cached(ja)[:2] == (404, "MISS") and cached(ja)[:2] == (404, "HIT"), cached(ja))
    check(f"{page}: the Japanese text is added, every language purged (303)", write(id, "ja", "一", "every") == "303")
    check(f"{ja}: the cached 404 is gone: 200 MISS with the text", cached(ja) == (200, "MISS", "一"), cached(ja))
    check(f"{en}: purged too: MISS", cached(en) == (200, "MISS", "one"), cached(en))
    check(f"{ja} and {en}: HIT again", cached(ja)[1] == "HIT" and cached(en)[1] == "HIT")
    both = [("en", en), ("ja", ja), ("x-default", en)]
    check(f"{en} and {ja}: each names both languages, in the cached copy", languages(en) == ("HIT", both) and languages(ja) == ("HIT", both), (languages(en), languages(ja)))
    # 3. The English text changes with no purge, then the Japanese one with a purge of Japanese alone
    check(f"{page}: the English text changes, nothing purged (303)", write(id, "en", "two", "none") == "303")
    check(f"{page}: the Japanese text changes, Japanese purged alone (303)", write(id, "ja", "二", "one") == "303")
    check(f"{ja}: MISS with its new text", cached(ja) == (200, "MISS", "二"), cached(ja))
    check(f"{en}: still a HIT, with its old text (the purge of Japanese left it)", cached(en) == (200, "HIT", "one"), cached(en))
    # Every language purged: the English copy gets its new text
    check(f"{page}: the English text is written again, every language purged (303)", write(id, "en", "two", "every") == "303")
    check(f"{en}: MISS with its new text", cached(en) == (200, "MISS", "two"), cached(en))
    check(f"{ja}: MISS too, with its text", cached(ja) == (200, "MISS", "二"), cached(ja))
    # The Japanese text is removed. Without a purge the English copy still names it; with every language purged it does not
    check(f"{page}: the Japanese text is removed, nothing purged (303)", write(id, "ja", "", "none") == "303")
    check(f"{en}: a HIT that still names both languages", languages(en) == ("HIT", both), languages(en))
    check(f"{page}: the Japanese text is removed, every language purged (303)", write(id, "ja", "", "every") == "303")
    check(f"{en}: MISS, and no hreflang", languages(en) == ("MISS", []), languages(en))
    check(f"{ja}: a 404", cached(ja)[0] == 404, cached(ja))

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
# 10. The login by email
MAILS = os.path.join(SITE, ".hermet", "dev", "default", "mail", "MAIL")
LOGIN, SESSION = "__Host-hermet-login", "__Host-hermet-session"

def mails():
    return [json.load(open(f, encoding="utf-8")) for f in sorted(glob.glob(os.path.join(MAILS, "*.json")), key=os.path.getmtime)]

def code_of(mail):
    found = re.findall(r"(?m)^(\d{6})$", mail.get("text", ""))
    return found[0] if len(found) == 1 else None

def send(method, path, *fields, cookies=None, referer=None):
    """One request: the status, the Location, the cookies set (name -> value) and the body."""
    args = ["-D", "-", "-w", "__S__%{http_code}", "-X", method]
    if method == "POST":
        args += ["-H", "origin: " + B, "-H", "content-type: application/x-www-form-urlencoded", "--data", "&".join(
            f"{k}={urllib.parse.quote_plus(v)}" if v is not None else k for k, v in fields)]
    if cookies:
        args += ["-H", "cookie: " + "; ".join(f"{k}={v}" for k, v in cookies.items())]
    if referer:
        args += ["-H", "referer: " + B + referer]
    out = curl(*args, B + path)
    text, status = out.rsplit("__S__", 1)
    head, _, body = text.partition("\r\n\r\n")
    location = re.search(r"(?mi)^location: (.*?)\r?$", head)
    set_cookies = dict(re.findall(r"(?mi)^set-cookie: ([^=;]+)=([^;]*)", head))
    return int(status), location.group(1) if location else None, set_cookies, body

def ask(address, lang, path="/checks/login", **more):
    """The first form: the status, the Location, the request's cookie and the newest email, if one was sent."""
    before = len(mails())
    fields = [("email", address)] + ([("hermet-lang", lang)] if lang else []) + list(more.items())
    status, location, cookies, body = send("POST", path, *fields)
    sent = mails()[before:]
    return status, location, cookies.get(LOGIN), (sent[-1] if sent else None), body

check("fresh local storage: no email kept yet", len(mails()) == 0, len(mails()))
# A guest is sent to the login page in the language of the page they opened
for opened, to in [("/ja/checks/account", "/ja/checks/login?next=/ja/checks/account"), ("/en/checks/account", "/en/checks/login?next=/en/checks/account"),
                   ("/checks/help", "/en/checks/login?next=/checks/help")]:
    status, location, _, _ = send("GET", opened)
    check(f"a guest at {opened}: 302 to {to}", (status, location) == (302, to), (status, location))
status, _, _, body = send("GET", "/ja/checks/login")
check("/ja/checks/login: in Japanese, with the field in the form", status == 200 and '<html lang="ja"' in body and "login ja" in body and field("ja") in body, (status, body))
# A form for members: the login page in the language of the page it was sent from, or the default language's
status, location, _, _ = send("POST", "/checks/members", ("x", "1"), referer="/ja/checks/contact")
check("a guest sends a form for members from /ja/checks/contact: 303 to the Japanese login page", (status, location) == (303, "/ja/checks/login?next=/ja/checks/contact"), (status, location))
status, location, _, _ = send("POST", "/checks/members", ("x", "1"))
check("the same without a Referer: 303 to the default language's login page", (status, location) == (303, "/en/checks/login?next=/"), (status, location))

# The field of the language, refused before an email is sent: six times, one more than the codes an address may have in an
# hour, and the address can still ask for its code
for fields, why in [([], "missing"), ([("hermet-lang", "ja"), ("hermet-lang", "en")], "twice"), ([("hermet-lang", "fr")], "not a language of the site")] * 2:
    before = len(mails())
    status, location, cookies, _ = send("POST", "/checks/login", ("email", "ann@example.com"), *fields)
    check(f"the address form, the field {why}: 400, no email, no request", (status, location, LOGIN in cookies, len(mails())) == (400, None, False, before), (status, location, cookies))
status, _, _, sent, body = ask("ann at example", "ja")
check("ja, not an address: 422 in Japanese with what was typed, no email", status == 422 and '<html lang="ja"' in body and "not an address ja" in body and 'value="ann at example"' in body and field("ja") in body and sent is None, (status, body))

# In Japanese, then a code in English, then the right code in Japanese without next: the account page in Japanese
status, location, request, sent, _ = ask("ann@example.com", "ja")
code = code_of(sent) if sent else None
check("ja, an address: 303 to the Japanese code page, and the email in Japanese", (status, location) == (303, "/ja/checks/login/code") and request and code and sent.get("subject") == "code ja", (status, location, sent))
status, _, _, body = send("GET", "/ja/checks/login/code")
check("/ja/checks/login/code: in Japanese", status == 200 and '<html lang="ja"' in body and "code ja" in body, (status, body))
wrong = "%06d" % ((int(code or 0) + 1) % 1000000)
# Six answers whose field is refused: none is counted (five wrong codes would end the request)
for fields, why in [([], "missing"), ([("hermet-lang", "ja"), ("hermet-lang", "ja")], "twice"), ([("hermet-lang", "de")], "not a language of the site")] * 2:
    status, location, cookies, _ = send("POST", "/checks/login/code", ("code", wrong), *fields, cookies={LOGIN: request})
    check(f"the code form, the field {why}: 400, not counted", (status, location, SESSION in cookies) == (400, None, False), (status, location, cookies))
status, _, cookies, body = send("POST", "/checks/login/code", ("code", wrong), ("hermet-lang", "en"), cookies={LOGIN: request})
check("en, a wrong code: 422 in the code form's language, English", status == 422 and '<html lang="en"' in body and "wrong en" in body and SESSION not in cookies, (status, body))
status, location, cookies, _ = send("POST", "/checks/login/code", ("code", code or ""), ("hermet-lang", "ja"), cookies={LOGIN: request})
check("ja, the right code, no next: 303 to the account page in Japanese, with a session", (status, location) == (303, "/ja/checks/account") and SESSION in cookies, (status, location, cookies))
status, _, _, body = send("GET", "/ja/checks/account", cookies={SESSION: cookies.get(SESSION, "")})
check("/ja/checks/account with the session: 200 in Japanese", status == 200 and "account ja" in body, (status, body))
status, _, _, body = send("POST", "/checks/login/code", ("code", code or ""), ("hermet-lang", "ja"), cookies={LOGIN: request})
check("the same code again: 422, gone, in Japanese", status == 422 and "gone ja" in body, (status, body))

# next in another language than the forms': kept as it was sent
status, location, request, sent, _ = ask("ben@example.com", "en", next="/ja/checks/account")
check("en, with next in Japanese: 303 to the English code page, the email in English", (status, location) == (303, "/en/checks/login/code") and sent and sent.get("subject") == "code en", (status, location, sent))
status, location, cookies, _ = send("POST", "/checks/login/code", ("code", code_of(sent) if sent else ""), ("hermet-lang", "en"), cookies={LOGIN: request})
check("en, the right code: 303 to next as it was sent, in Japanese", (status, location) == (303, "/ja/checks/account") and SESSION in cookies, (status, location))
# next at its path only
status, location, request, sent, _ = ask("cai@example.com", "ja", next="/checks/help")
status, location, cookies, _ = send("POST", "/checks/login/code", ("code", code_of(sent) if sent else ""), ("hermet-lang", "ja"), cookies={LOGIN: request})
check("ja, next at its path only: 303 back to it, without a language", (status, location) == (303, "/checks/help") and SESSION in cookies, (status, location))
status, _, _, body = send("GET", "/checks/help", cookies={SESSION: cookies.get(SESSION, "")})
check("/checks/help with the session: 200", status == 200 and "help" in body, (status, body))

# Without with_locale: the login page in the language of its URL, the rest in the default language
status, _, _, body = send("GET", "/ja/checks/plain-login")
check("/ja/checks/plain-login: written in Japanese, the language of its URL", status == 200 and '<html lang="ja"' in body and "hermet-lang" not in body, (status, body))
status, _, _, sent, body = ask("dee at example", None, path="/checks/plain-login")
check("without with_locale, not an address: 422 in the default language, English", status == 422 and '<html lang="en"' in body and "not an address" in body and sent is None, (status, body))
status, location, request, sent, _ = ask("dee@example.com", None, path="/checks/plain-login")
check("without with_locale, an address: 303 to the default language's code page, the email of the flow", (status, location) == (303, "/en/checks/plain-login/code") and sent and sent.get("subject") == "code plain", (status, location, sent))
status, _, _, body = send("POST", "/checks/plain-login/code", ("code", "000000" if (code_of(sent) if sent else "") != "000000" else "111111"), cookies={LOGIN: request})
check("without with_locale, a wrong code: 422 in English", status == 422 and '<html lang="en"' in body and "refused" in body, (status, body))
status, location, cookies, _ = send("POST", "/checks/plain-login/code", ("code", code_of(sent) if sent else ""), cookies={LOGIN: request})
check("without with_locale, the right code: 303 to the default language's account page", (status, location) == (303, "/en/checks/account") and SESSION in cookies, (status, location))
finish()
