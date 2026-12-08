#!/usr/bin/env python3
# The form's answer to an input it does not accept, with curl, on the sample served by hermet dev (no Node.js, no Wrangler):
#   hermet build && sh ../../scripts/with-hermet-dev.sh 8791 / default python3 tests/refused.py
# (python3 tests/refused.py [base URL]; default http://127.0.0.1:8791). The form stores nothing, so this writes nothing.
#  1. A name of spaces: 422 with the contact page itself (private, no-store, the site's CSP), the same <head> as the
#     page's GET; the note, the reason under the name, the name field marked invalid and naming its hint and its reason,
#     the message kept. Both fields empty: a reason under each
#  2. What was typed comes back as text: markup and quotes in the name and the message are escaped
#  3. A message over the limit: 422, the reason under the message, every character kept
#  4. An accepted input: 303 to /thanks. From another site: 403, whatever the input
#  5. The files of public/ under their own names (answered by Static Assets, before the Worker): /favicon.svg with the
#     SVG rule, /robots.txt and /.well-known/security.txt as text, all with nosniff and no long cache; the page's CSP allows the icon (img-src 'self')
import html, re, subprocess, sys
from urllib.parse import urlencode
B = (sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:8791").rstrip("/")
ng = 0
def req(path, data=None, origin=None):
    cmd = ["curl", "-s", "-D", "-", "-o", "/dev/stdout", "-H", "accept-encoding: identity", "-w", "\n__S__%{http_code}"]
    if data is not None:
        cmd += ["-H", "origin: " + (origin or B), "-H", "content-type: application/x-www-form-urlencoded", "--data-binary", "@-"]
    out = subprocess.run(cmd + [B + path], input=None if data is None else urlencode(data).encode(), capture_output=True).stdout.decode("utf-8")
    body, status = out.rsplit("\n__S__", 1)
    head, _, rest = body.partition("\r\n\r\n")
    while head.startswith("HTTP/1.1 200 Connection Established"):
        head, _, rest = rest.partition("\r\n\r\n")
    return int(status), {k.lower(): v.strip() for k, v in re.findall(r"(?m)^([A-Za-z-]+): (.*)$", head)}, rest
def check(name, ok, extra=""):
    global ng
    ng += not ok
    print(("OK  " if ok else "NG  ") + name + ((" | " + extra) if extra else ""))
def head_of(page):
    return page.split("</head>")[0]
def field(page, pattern):
    m = re.search(pattern, page, re.S)
    return None if m is None else html.unescape(m.group(1))

s, h, get = req("/")
check("the contact page: 200, the empty form; each field names its hint and no reason",
      s == 200 and 'name="name" value=""' in get and "Not sent yet" not in get and 'aria-describedby="name-hint"' in get and 'aria-describedby="message-hint"' in get
      and '<p class="field-hint" id="name-hint">' in get and 'class="field-error"' not in get, f"{s}")

# 1. A name of spaces (the browser's required lets it through)
s, h, page = req("/", {"name": "   ", "message": "Hello\nsecond line"})
check("a name of spaces: 422 with a page, private and no-store, with the site's CSP, not a redirect",
      s == 422 and h.get("content-type") == "text/html; charset=utf-8" and h.get("cache-control") == "private, no-store" and "content-security-policy" in h and "location" not in h, f"{s} {h.get('cache-control')}")
check("the page is the contact page: the same <head> as its GET, a whole document", head_of(page) == head_of(get) and page.rstrip().endswith("</html>"), "")
check("the note, and the reason under the name", 'role="alert"' in page and "Not sent yet" in page and '<p class="field-error" id="name-error">Enter your name' in page, "")
check("the name field is marked invalid and names its reason; the message is not marked",
      re.search(r'<input id="name"[^>]*aria-invalid="true"[^>]*aria-describedby="name-hint name-error"', page) is not None
      and re.search(r'<textarea id="message"[^>]*aria-invalid="false"[^>]*aria-describedby="message-hint"', page) is not None and 'id="message-error"' not in page, "")
check("the message is kept, both lines", field(page, r"<textarea[^>]*>(.*?)</textarea>") == "Hello\nsecond line", repr(field(page, r"<textarea[^>]*>(.*?)</textarea>")))

s, h, page = req("/", {"name": "   ", "message": "  "})
check("both fields empty: each has its reason, under its own ID",
      s == 422 and '<p class="field-error" id="name-error">Enter your name' in page and '<p class="field-error" id="message-error">Enter a message' in page
      and 'aria-describedby="message-hint message-error"' in page, f"{s}")

# 2. What was typed comes back as text
name = '"><script>alert(1)</script>'
message = "</textarea><script>alert(2)</script> & \"quotes\" 'single' <b>"
s, h, page = req("/", {"name": name, "message": "   "})
check("markup in the name is escaped in the value and is the same text when read back",
      s == 422 and "<script>alert(1)" not in page and field(page, r'<input id="name" name="name" value="([^"]*)"') == name, "")
s, h, page = req("/", {"name": "   ", "message": message})
check("markup in the message is escaped in the textarea and is the same text when read back",
      s == 422 and "<script>alert(2)" not in page and page.count("</textarea>") == 1 and field(page, r"<textarea[^>]*>(.*?)</textarea>") == message, "")

# 3. Over the limit
s, h, page = req("/", {"name": "Ada", "message": "あ" * 2001})
check("a message of 2,001 characters: 422, the reason under the message, every character kept",
      s == 422 and '<p class="field-error" id="message-error">The message is too long' in page and page.count("あ") == 2001 and 'value="Ada"' in page, f"{s} あ×{page.count('あ')}")

# 4. Accepted, and another site
s, h, b = req("/", {"name": "Ada", "message": "Hello"})
check("an accepted input: 303 to /thanks", s == 303 and h.get("location") == "/thanks", f"{s} {h.get('location')}")
s, h, b = req("/", {"name": "", "message": ""}, origin="https://example.com")
check("from another site: 403, before the input is looked at", s == 403 and "Not sent yet" not in b, f"{s}")

# 5. The files of public/
s, h, get = req("/")
check("the page's CSP allows the icon from this site", "img-src 'self'" in h.get("content-security-policy", "") and '<link rel="icon" href="/favicon.svg"' in get, h.get("content-security-policy", ""))
s, h, b = req("/favicon.svg")
check("/favicon.svg: the file, as SVG, with the SVG rule (CSP with sandbox) and nosniff, no long cache",
      s == 200 and b.startswith("<svg ") and h.get("content-type") == "image/svg+xml" and h.get("content-security-policy") == "default-src 'none'; style-src 'unsafe-inline'; sandbox"
      and h.get("x-content-type-options") == "nosniff" and "immutable" not in h.get("cache-control", ""), f"{s} {h.get('content-type')} {h.get('content-security-policy')} {h.get('x-content-type-options')} {h.get('cache-control')}")
s, h, b = req("/robots.txt")
check("/robots.txt: the file, as text, with nosniff, no long cache",
      s == 200 and b == "User-agent: *\nAllow: /\n" and h.get("content-type", "").startswith("text/plain") and h.get("x-content-type-options") == "nosniff" and "immutable" not in h.get("cache-control", ""),
      f"{s} {h.get('content-type')} {h.get('x-content-type-options')} {h.get('cache-control')}")
s, h, b = req("/.well-known/security.txt")
check("/.well-known/security.txt: a file under the one folder whose name may start with a dot",
      s == 200 and b.startswith("Contact: ") and h.get("content-type", "").startswith("text/plain") and h.get("x-content-type-options") == "nosniff", f"{s} {h.get('content-type')} {h.get('x-content-type-options')}")
s, h, b = req("/robots.txt", {"x": "1"})
check("a POST to a file's URL is not accepted", s in (403, 404, 405), f"{s}")
print(f"{'FAILED' if ng else 'passed'}: {ng} NG")
sys.exit(1 if ng else 0)
