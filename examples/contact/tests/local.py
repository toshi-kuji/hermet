#!/usr/bin/env python3
# The contact form on the sample served by hermet dev (no Node.js, no Wrangler; nothing is sent, nothing reaches Cloudflare):
#   hermet build --mode local && sh ../../scripts/with-hermet-dev.sh 8794 / local python3 tests/local.py
# (python3 tests/local.py [base URL]; default http://127.0.0.1:8794). hermet dev keeps each email as a file under
# .hermet/dev/local/mail/MAIL/, which this reads. Run it on fresh local storage (--fresh, as the script above does).
#  1. An accepted input: 303 to /thanks, and one email kept: from and to the configured addresses, the fixed subject,
#     the visitor's text in the body only (a line break in the name does not start a line there), no html
#  2. An input that is not accepted: 422 with the page, and no email
#  3. From another site: 403, and no email
#  4. The limit: 20 emails in the window; the next accepted input gets 429 with Retry-After (1 to 3600) and no email,
#     and an input that is not accepted still gets its 422 there
#  5. The brake (Rate Limiting, 30 a minute for one client; hermet dev counts exactly): past it the answer is 429 without
#     Retry-After, before the body is read: an input that is not accepted, 422 until then, gets the 429
import glob, json, os, re, subprocess, sys
from urllib.parse import urlencode
B = (sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:8794").rstrip("/")
MAIL = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".hermet", "dev", "local", "mail", "MAIL")
ng = 0
def post(data, origin=None):
    cmd = ["curl", "-s", "--noproxy", "*", "-D", "-", "-o", "/dev/stdout", "-H", "accept-encoding: identity", "-w", "\n__S__%{http_code}",
           "-H", "origin: " + (origin or B), "-H", "content-type: application/x-www-form-urlencoded", "--data-binary", "@-", B + "/"]
    out = subprocess.run(cmd, input=urlencode(data).encode(), capture_output=True).stdout.decode("utf-8")
    body, status = out.rsplit("\n__S__", 1)
    head, _, rest = body.partition("\r\n\r\n")
    return int(status), {k.lower(): v.strip() for k, v in re.findall(r"(?m)^([A-Za-z-]+): (.*)$", head)}, rest
def mails():
    return [json.load(open(f, encoding="utf-8")) for f in sorted(glob.glob(os.path.join(MAIL, "*.json")))]
def check(name, ok, extra=""):
    global ng
    ng += not ok
    print(("OK  " if ok else "NG  ") + name + ((" | " + extra) if extra else ""))

check("fresh local storage: no email kept yet", len(mails()) == 0, f"{len(mails())}")

# 1. An accepted input
s, h, _ = post({"name": "Ada\r\nBcc: someone@example.com", "message": "Hello\nsecond line"})
kept = mails()
check("accepted: 303 to /thanks", s == 303 and h.get("location") == "/thanks", f"{s} {h.get('location')}")
check("accepted: one email kept", len(kept) == 1, f"{len(kept)}")
m = kept[0] if kept else {}
check("the email: from and to are the configured addresses", m.get("from") == {"email": "contact@example.com"} and m.get("to") == [{"email": "owner@example.com"}], f"{m.get('from')} {m.get('to')}")
check("the email: the subject is the site's own", m.get("subject") == "New message from the contact form", f"{m.get('subject')!r}")
check("the email: the visitor's text is in the body, the name on one line", m.get("text") == "Name: Ada  Bcc: someone@example.com\n\nHello\nsecond line\n" and "html" not in m and "cc" not in m and "bcc" not in m, f"{m.get('text')!r}")
check("the email: marked as not sent", m.get("sent") is False and m.get("binding") == "MAIL")

# 2. An input that is not accepted uses nothing
s, h, page = post({"name": "   ", "message": "Hello"})
check("not accepted: 422 with the page, no email", s == 422 and "Not sent." in page and len(mails()) == 1, f"{s} {len(mails())}")

# 3. From another site
s, _, _ = post({"name": "Ada", "message": "Hello"}, origin="https://other.example")
check("another site: 403, no email", s == 403 and len(mails()) == 1, f"{s} {len(mails())}")

# 4. The limit
codes = [post({"name": "Ada", "message": f"Message {i}"})[0] for i in range(2, 21)]
check("up to 20 emails in the window: each 303", codes == [303] * 19 and len(mails()) == 20, f"{codes} {len(mails())}")
s, h, body = post({"name": "Ada", "message": "One too many"})
retry = h.get("retry-after", "")
check("the 21st: 429 with Retry-After, no email", s == 429 and retry.isdigit() and 1 <= int(retry) <= 3600 and len(mails()) == 20, f"{s} retry-after={retry!r} {len(mails())}")
check("the 429: no-store, plain text", h.get("cache-control") == "no-store" and h.get("content-type", "").startswith("text/plain") and body.strip() == "Too Many Requests", f"{h.get('cache-control')} {body!r}")
s, _, _ = post({"name": "Ada", "message": "Again"})
check("at the limit: 429 again, still 20 emails", s == 429 and len(mails()) == 20, f"{s} {len(mails())}")
s, _, _ = post({"name": "", "message": "Hello"})
check("at the limit: an input that is not accepted is still 422", s == 422, f"{s}")

# 5. The brake. Every POST from this site above was counted (24 of them). The ones here are inputs that are not accepted:
# each gets its 422 until the brake's 429, which comes before the body is read. The check is made on that same answer.
# A minute may end during the run and start the brake's count again, so the loop is long enough for a full count of its own
first, s, h, body = None, 0, {}, ""
for i in range(70):
    s, h, body = post({"name": "", "message": f"Flood {i}"})
    if s == 429:
        first = i
        break
    if s != 422:
        break
check("the brake: 422 for an input that is not accepted, until the brake's 429", first is not None, f"first={first} last={s}")
check("the brake's 429: no Retry-After, plain text, the body was not read, still 20 emails", s == 429 and "retry-after" not in h and body.strip() == "Too Many Requests" and len(mails()) == 20, f"{s} retry-after={h.get('retry-after')!r} {body!r} {len(mails())}")

print("failed: %d" % ng)
sys.exit(1 if ng else 0)
