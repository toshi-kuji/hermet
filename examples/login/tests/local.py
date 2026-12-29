#!/usr/bin/env python3
# Logging in with a code sent by email, on the sample served by hermet dev (no Node.js, no Wrangler; nothing is sent,
# nothing reaches Cloudflare):
#   hermet build --mode local && sh ../../scripts/with-hermet-dev.sh 8801 / local python3 tests/local.py
# (python3 tests/local.py [base URL]; default http://127.0.0.1:8801). hermet dev keeps each email as a file under
# .hermet/dev/local/mail/MAIL/, which this reads for the code. Run it on fresh local storage (--fresh, as the script
# above does).
#  1. A guest who opens the page for members is sent to the login page
#  2. Not an address: 422 with the page and what was typed, no email
#  3. An address: 303 to the code page with the request's cookie, and one email with a code of six digits
#  4. The code form without the cookie, with a wrong code, with something that is not a code: 422, not logged in
#  5. The right code: 303 to the account page with a session; the page shows the address; the code cannot be used again
#  6. From another site: 403
#  7. A new address and one that is a member get the same answer from the first form
#  8. Five answers to one request: the fifth wrong code removes it, and the right code then finds nothing
#  9. `next`: a same-site path is where the browser goes after logging in; another site's URL is not
# 10. Five codes to one address in an hour; the sixth request gets 429 with Retry-After and no email
# 11. Ten wrong codes from one client in an hour; further answers wait for the next hour
# 12. Logging out ends the session
# 13. The local database holds no code
# 14. The scheduled run (hermet dev cron) removes the requests that are over, with their addresses, and keeps one that
#     can still be answered. Needs the hermet executable (HERMET, default: hermet on PATH), as the script above does
import glob, hashlib, http.client, json, os, re, subprocess, sys, time
from urllib.parse import urlencode, urlsplit
B = (sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:8801").rstrip("/")
HOST = urlsplit(B).netloc
HERE = os.path.dirname(os.path.abspath(__file__))
DEV = os.path.join(HERE, "..", ".hermet", "dev", "local")
MAIL = os.path.join(DEV, "mail", "MAIL")
ng = 0
def check(name, ok, extra=""):
    global ng
    ng += not ok
    print(("OK  " if ok else "NG  ") + name + ((" | " + extra) if extra else ""))
def call(method, path, data=None, cookies=None, origin=None, ip=None):
    """One request. Returns the status, the headers (lower-case names; set-cookie as a list) and the body."""
    headers = {"accept-encoding": "identity"}
    body = None
    if data is not None:
        body = urlencode(data).encode()
        headers["content-type"] = "application/x-www-form-urlencoded"
        headers["origin"] = origin or B
    if ip:
        headers["cf-connecting-ip"] = ip
    if cookies:
        headers["cookie"] = "; ".join(f"{k}={v}" for k, v in cookies.items())
    conn = http.client.HTTPConnection(HOST, timeout=60)
    conn.request(method, path, body=body, headers=headers)
    r = conn.getresponse()
    text = r.read().decode("utf-8")
    h = {}
    for k, v in r.getheaders():
        k = k.lower()
        if k == "set-cookie":
            h.setdefault(k, []).append(v)
        else:
            h[k] = v
    conn.close()
    return r.status, h, text
def set_cookies(h):
    """name -> (value, the attributes as written) of the response's Set-Cookie headers"""
    out = {}
    for line in h.get("set-cookie", []):
        pair, _, attrs = line.partition(";")
        name, _, value = pair.partition("=")
        out[name.strip()] = (value.strip(), attrs)
    return out
def mails(to=None):
    all_ = [json.load(open(f, encoding="utf-8")) for f in sorted(glob.glob(os.path.join(MAIL, "*.json")), key=os.path.getmtime)]
    return [m for m in all_ if to is None or m.get("to") == [{"email": to}]]
def code_of(mail):
    found = re.findall(r"(?m)^(\d{6})$", mail.get("text", ""))
    return found[0] if len(found) == 1 else None
def other(code):
    return "%06d" % ((int(code) + 1) % 1000000)
LOGIN, SESSION = "__Host-hermet-login", "__Host-hermet-session"
def ask(address, **more):
    """Asks for a code. Returns the status, the headers, the request's cookie value and the code in the newest email to the address."""
    before = len(mails())
    s, h, _ = call("POST", "/login", {"email": address, **more})
    cookie = set_cookies(h).get(LOGIN, (None, ""))[0]
    sent = mails()[before:]
    return s, h, cookie, (code_of(sent[-1]) if sent else None)
def answer(cookie, code):
    return call("POST", "/login/code", {"code": code}, cookies={LOGIN: cookie} if cookie else None)

HERMET = os.environ.get("HERMET", "hermet")
def dev(*args):
    """One `hermet dev …` command against the running site. Returns its exit status and what it printed."""
    r = subprocess.run([HERMET, "dev", *args, "--mode", "local"], cwd=os.path.join(HERE, ".."), capture_output=True, text=True, timeout=180)
    return r.returncode, r.stdout + r.stderr

# The counts are per hour of the clock: a run that crosses the hour would count in two. Wait when the hour is about to turn
left = 3600 - int(time.time()) % 3600
if left < 90:
    print(f"waiting {left + 2} s for the hour to turn")
    time.sleep(left + 2)

check("fresh local storage: no email kept yet", len(mails()) == 0, f"{len(mails())}")

# 1. For members only
s, h, _ = call("GET", "/account")
check("a guest at /account: sent to the login page with next", s in (302, 303) and h.get("location") == "/login?next=/account", f"{s} {h.get('location')}")

# 2. Not an address
s, h, body = call("POST", "/login", {"email": "ada at example"})
check("not an address: 422 with the page and what was typed, no cookie, no email", s == 422 and 'value="ada at example"' in body and "not an email address" in body and LOGIN not in set_cookies(h) and len(mails()) == 0, f"{s} {len(mails())}")

s, _, body = call("GET", "/login")
check("the login page: the hidden field next, empty, and the script that fills it from the query", s == 200 and '<input type="hidden" name="next" value="">' in body and "x-next-field" in body, f"{s}")
s, h, body = call("POST", "/login", {"email": "ada at example", "next": "/account?from=mail"})
check("not an address, with next: the page shown again has it in the hidden field", s == 422 and '<input type="hidden" name="next" value="/account?from=mail">' in body, f"{s}")
s, h, body = call("POST", "/login", {"email": "ada at example", "next": "https://attacker.example/"})
check("not an address, with another site's URL in next: not put back", s == 422 and '<input type="hidden" name="next" value="">' in body, f"{s}")

# 3. An address (the capitals and the spaces go)
s, h, cookie, code = ask("  Ada@Example.com ")
attrs = set_cookies(h).get(LOGIN, (None, ""))[1]
check("an address: 303 to the code page", s == 303 and h.get("location") == "/login/code", f"{s} {h.get('location')}")
check("the request's cookie: 22 characters, HttpOnly, Secure, SameSite=Lax, 10 minutes", bool(cookie) and len(cookie) == 22 and all(a in attrs for a in ("HttpOnly", "Secure", "SameSite=Lax", "Path=/", "Max-Age=600")), f"{cookie!r} {attrs}")
kept = mails()
m = kept[0] if kept else {}
check("one email, from the site's sender to the address in lower case", len(kept) == 1 and m.get("from") == {"email": "login@example.com"} and m.get("to") == [{"email": "ada@example.com"}], f"{len(kept)} {m.get('from')} {m.get('to')}")
check("the email: the subject, a code of six digits, plain text only", m.get("subject") == "Your login code" and code is not None and "html" not in m, f"{m.get('subject')!r} {code!r}")
s, _, body = call("GET", "/login/code")
check("the code page: the form, the same for everyone", s == 200 and 'action="/login/code"' in body and 'autocomplete="one-time-code"' in body and "ada@example.com" not in body, f"{s}")

# 4. Not logged in
s, h, body = answer(None, code)
check("the right code without the request's cookie: 422, no code to use, no session", s == 422 and "no code to use" in body and SESSION not in set_cookies(h), f"{s}")
s, h, body = answer(cookie, "12345")
check("not six digits: 422, typed again (not counted as an answer)", s == 422 and "not the code" in body and SESSION not in set_cookies(h), f"{s}")
s, h, body = answer(cookie, other(code))
check("a wrong code: 422, typed again, no session", s == 422 and "not the code" in body and SESSION not in set_cookies(h), f"{s}")

# 5. Logged in
def reserved():
    hour = int(time.time()) // 3600
    key = hashlib.sha256(b"login:hermet login wrong code from unknown").hexdigest()
    status, rows = dev("d1", "DB", f"SELECT count FROM hermet_limits WHERE period = 3600 AND window = {hour} AND key = '{key}'")
    return status == 0 and re.search(r'"count"\s*:\s*1\b', rows) is not None

check("one client place used before login", reserved())
s, h, _ = answer(cookie, f"{code[:3]} {code[3:]}")
check("successful login returns its client reservation", reserved())
got = set_cookies(h)
session = got.get(SESSION, (None, ""))[0]
check("the right code (typed with a space): 303 to the account page with a session", s == 303 and h.get("location") == "/account" and bool(session), f"{s} {h.get('location')} {bool(session)}")
check("the request's cookie is removed", got.get(LOGIN, ("x", ""))[0] == "" and "Max-Age=0" in got.get(LOGIN, ("", ""))[1], f"{got.get(LOGIN)}")
s, _, body = call("GET", "/account", cookies={SESSION: session})
check("the account page: 200, and it shows the address", s == 200 and "Logged in as <strong>ada@example.com</strong>" in body, f"{s}")
s, h, body = answer(cookie, code)
check("the code again: 422, no code to use (used once)", s == 422 and "no code to use" in body and SESSION not in set_cookies(h), f"{s}")

# 6. From another site
s, h, _ = call("POST", "/login", {"email": "ada@example.com"}, origin="https://attacker.example")
check("the first form from another site: 403, no email", s == 403 and len(mails()) == 1, f"{s} {len(mails())}")
s, h, _ = call("POST", "/login/code", {"code": code}, cookies={LOGIN: cookie}, origin="https://attacker.example")
check("the second form from another site: 403", s == 403, f"{s}")

# 7. The first form says nothing about who is a member
s1, h1, c1, code1 = ask("ada@example.com")   # a member
s2, h2, c2, code2 = ask("bob@example.com")   # new
same = lambda a, b: {k: v for k, v in a.items() if k not in ("set-cookie", "date")} == {k: v for k, v in b.items() if k not in ("set-cookie", "date")}
check("a member and a new address: the same status, headers and cookie form, and each gets a code", (s1, s2) == (303, 303) and same(h1, h2) and len(c1) == len(c2) == 22 and c1 != c2 and code1 and code2, f"{s1} {s2}")
s, h, _ = answer(c2, code2)
bob = set_cookies(h).get(SESSION, (None, ""))[0]
s2, _, body = call("GET", "/account", cookies={SESSION: bob or "none"})
check("the new address logs in and is a member", s == 303 and s2 == 200 and "bob@example.com" in body, f"{s} {s2}")
s, h, _ = answer(c1, code2)
check("a code answers its own request only", s == 422, f"{s}")   # the 2nd wrong code of this run

# 8. Five answers to one request
s, _, cookie, code = ask("carol@example.com")
results = [answer(cookie, other(code)) for _ in range(5)]   # wrong codes 3 to 7
check("four wrong codes: typed again each time", all(r[0] == 422 and "not the code" in r[2] for r in results[:4]), f"{[r[0] for r in results[:4]]}")
check("the fifth wrong code: no code to use any more", results[4][0] == 422 and "no code to use" in results[4][2], f"{results[4][0]}")
s, h, body = answer(cookie, code)
check("the right code after that: 422, not logged in", s == 422 and "no code to use" in body and SESSION not in set_cookies(h), f"{s}")

# 9. next
s, _, cookie, code = ask("dave@example.com", next="/?from=login")
s, h, _ = answer(cookie, code)
check("next, a same-site path: where the browser goes after logging in", s == 303 and h.get("location") == "/?from=login", f"{s} {h.get('location')}")
s, _, cookie, code = ask("dave@example.com", next="https://attacker.example/")
s, h, _ = answer(cookie, code)
check("next, another site's URL: not used", s == 303 and h.get("location") == "/account", f"{s} {h.get('location')}")

# 10. Five codes to one address in an hour (ada has had two)
for _ in range(3):
    s, _, cookie, code = ask("ada@example.com")
    check("a code within the hour's five", s == 303 and code is not None, f"{s}")
before = len(mails())
s, h, _ = call("POST", "/login", {"email": "ada@example.com"})
retry = h.get("retry-after", "")
check("the sixth request for the address: 429 with Retry-After, no cookie, no email", s == 429 and retry.isdigit() and 1 <= int(retry) <= 3600 and LOGIN not in set_cookies(h) and len(mails()) == before, f"{s} retry-after={retry!r} {len(mails()) - before}")
s, h, _ = answer(cookie, code)
check("the last code that was sent still logs in", s == 303 and SESSION in set_cookies(h), f"{s}")
ada = set_cookies(h).get(SESSION, (None, ""))[0]

# 11. Ten wrong codes from one client in an hour (seven so far; hermet dev has no connecting IP, so every client is one)
s, _, cookie, code = ask("erin@example.com")
results = [answer(cookie, other(code)) for _ in range(3)]   # wrong codes 8 to 10
check("up to the tenth wrong code of the hour: typed again", all(r[0] == 422 and "not the code" in r[2] for r in results), f"{[r[0] for r in results]}")
# A different member on the same connection must wait too. Neither refusal spends a try.
s, _, cookie, code = ask("frank@example.com")
for label, value in [("wrong", other(code)), ("right", code)]:
    s, h, body = answer(cookie, value)
    retry = h.get("retry-after", "")
    check(f"{label} code at the client limit: plain text", body == "Too Many Requests" and h.get("content-type", "").startswith("text/plain"))
    check(f"{label} code at the client limit: 429, Retry-After and no session",
          s == 429 and retry.isdigit() and 1 <= int(retry) <= 3600 and SESSION not in set_cookies(h), str(s))
status, rows = dev("d1", "DB", "SELECT tries FROM hermet_logins WHERE address = 'frank@example.com'")
check("the blocked request still has all its tries", status == 0 and re.search(r'"tries"\s*:\s*0\b', rows) is not None)
# Simulate the clock turning for the full client counter in this fresh, local D1. Keep the request live.
status, _ = dev("d1", "DB", "UPDATE hermet_limits SET window = window - 1 WHERE period = 3600 AND count = 10")
check("moved the full counter into the previous window", status == 0)
s, h, _ = answer(cookie, code)
check("after the window turns a live code works", s == 303 and SESSION in set_cookies(h), str(s))

# 12. Logging out
s, h, _ = call("POST", "/logout", {}, cookies={SESSION: ada})
check("logging out: 303 to the top page", s == 303 and h.get("location") == "/", f"{s} {h.get('location')}")
s, h, _ = call("GET", "/account", cookies={SESSION: ada})
check("the session is over: sent to the login page", s in (302, 303) and (h.get("location") or "").startswith("/login"), f"{s} {h.get('location')}")

# 13. What the database holds. Every code of this run was sent in an email; none is in the files of the local D1
codes = [c for c in (code_of(m) for m in mails()) if c]
files = [f for f in glob.glob(os.path.join(DEV, "**", "*"), recursive=True) if os.path.isfile(f) and os.sep + "mail" + os.sep not in f]
stored = b"".join(open(f, "rb").read() for f in files)
check("the local storage was read", len(codes) >= 10 and b"hermet_logins" in stored, f"{len(codes)} codes, {len(files)} files")
# A six-digit number can be in a database file by chance (a timestamp holds some): all of them there would not be chance
found = [c for c in codes if c.encode() in stored]
check("the codes are not in the database", len(found) <= 1, f"{len(found)} of {len(codes)} found")

# 14. The scheduled run. Two requests are written into the local D1 as the first form writes them: one that ended a
# second ago, one that ends in ten minutes. No code is asked for after that, so only the scheduled run can remove one
def kept(table, column):
    """Which of the two requests the table still holds"""
    code, out = dev("d1", "DB", f"SELECT {column} AS id FROM {table} WHERE {column} IN ('over', 'open') ORDER BY {column}")
    return sorted(set(re.findall(r'"id"\s*:\s*"(over|open)"', out))) if code == 0 else [f"exit {code}: {out[-200:]}"]
now = int(time.time())
code, out = dev("d1", "DB",
    f"INSERT INTO hermet_logins (id, address, expires, tries, next) VALUES ('over', 'over@example.com', {now - 1}, 0, NULL), ('open', 'open@example.com', {now + 600}, 0, NULL);"
    " INSERT INTO hermet_login_answers (login, kind, mac) VALUES ('over', 'code', 'x'), ('open', 'code', 'x')")
written = code == 0 and kept("hermet_logins", "id") == ["open", "over"] and kept("hermet_login_answers", "login") == ["open", "over"]
check("two requests written into the local D1", written, "" if written else out[-300:])
code, out = dev("cron")
check("the scheduled run ran", code == 0 and "Done" in out, "" if code == 0 and "Done" in out else out[-300:])
check("the request that is over is gone, with its address; the open one stays", kept("hermet_logins", "id") == ["open"], str(kept("hermet_logins", "id")))
check("so is what answered it", kept("hermet_login_answers", "login") == ["open"], str(kept("hermet_login_answers", "login")))
code, out = dev("d1", "DB", "SELECT COUNT(*) AS n FROM hermet_logins WHERE address = 'over@example.com'")
none = code == 0 and re.search(r'"n"\s*:\s*0\b', out) is not None
check("no row holds the address of the request that is over", none, "" if none else out[-200:])
for name, sql in [
    ("sweep answers uses hermet_logins_expires index", f"EXPLAIN QUERY PLAN DELETE FROM hermet_login_answers WHERE login IN (SELECT id FROM hermet_logins WHERE expires <= {now})"),
    ("sweep logins uses hermet_logins_expires index", f"EXPLAIN QUERY PLAN DELETE FROM hermet_logins WHERE expires <= {now}"),
]:
    code, out = dev("d1", "DB", sql)
    indexed = code == 0 and "SEARCH hermet_logins USING INDEX hermet_logins_expires" in out and "SCAN hermet_logins" not in out
    check(name, indexed, "" if indexed else out[-300:])
dev("d1", "DB", "DELETE FROM hermet_logins WHERE id = 'open'; DELETE FROM hermet_login_answers WHERE login = 'open'")

# 15. Seed just this simulated guest's hourly count so the 30/minute brake is still open.
# The thirtieth request can send a code. A new address does not reset the counter.
if urlsplit(B).hostname == "127.0.0.1":
    for attempt in range(2):
        hour = int(time.time()) // 3600
        ip = f"192.0.2.{15 + attempt}"
        key = hashlib.sha256(f"route:POST /login ip:{ip}".encode()).hexdigest()
        code, out = dev("d1", "DB", f"INSERT INTO hermet_limits(period, window, key, count) VALUES(3600, {hour}, '{key}', 29)")
        check("local request count seeded", code == 0, "" if code == 0 else out[-200:])
        address = f"last{attempt}@example.com"
        s, h, _ = call("POST", "/login", {"email": address}, ip=ip)
        cookie = set_cookies(h).get(LOGIN, (None, ""))[0]
        before = len(mails())
        refused, headers, _ = call("POST", "/login", {"email": "another@example.com"}, ip=ip)
        if hour == int(time.time()) // 3600:
            break
    check("the last place sends a code", s == 303 and cookie and len(mails(address)) == 1)
    check("a different address is still limited, with no email", refused == 429 and headers.get("retry-after", "").isdigit() and LOGIN not in set_cookies(headers) and len(mails()) == before)
    if cookie and mails(address):
        s, h, _ = call("POST", "/login/code", {"code": code_of(mails(address)[0])}, cookies={LOGIN: cookie}, ip=ip)
        check("the code form has its own allowance", s == 303 and SESSION in set_cookies(h))

# Seed the local counts directly. Only the holder and the separate IPv6 network
# receive mail. Seed both windows so a UTC hour or day rollover cannot change the result.
if urlsplit(B).hostname == "127.0.0.1":
    def prior(key, period, count):
        window = int(time.time()) // period
        hashed = hashlib.sha256(("login:" + key).encode()).hexdigest()
        status, _ = dev("d1", "DB", f"INSERT OR REPLACE INTO hermet_limits(period, window, key, count) VALUES "
                                  f"({period}, {window}, '{hashed}', {count}), ({period}, {window + 1}, '{hashed}', {count})")
        assert status == 0

    def request(address, ip):
        return call("POST", "/login", {"email": address}, ip=ip)

    address = "holder@example.com"
    ip = "192.0.2.81"
    s, h, _ = request(address, ip)
    cookie = set_cookies(h).get(LOGIN, (None, ""))[0]
    check("one outstanding code", s == 303 and cookie and len(mails(address)) == 1)
    prior(f"hermet login wrong code for {address}", 3600, 10)
    before = len(mails())
    s, h, _ = request(address, "192.0.2.82")
    check("pause new sends to this address", s == 429 and h.get("retry-after", "").isdigit() and len(mails()) == before)
    s, h, _ = call("POST", "/login/code", {"code": code_of(mails(address)[0])}, cookies={LOGIN: cookie}, ip=ip)
    check("the owner can still use the delivered code", s == 303 and SESSION in set_cookies(h))

    prior("hermet login code to daily@example.com", 86400, 20)
    s, h, _ = request("daily@example.com", ip)
    check("daily allowance", s == 429 and h.get("retry-after", "").isdigit() and not mails("daily@example.com"))
    prior("hermet login code from 2001:db8:1::/64", 3600, 30)
    check("one IPv6 network shares a send count", request("one@example.com", "2001:db8:1::7")[0] == 429)
    check("a separate IPv6 network has its own count", request("two@example.com", "2001:db8:2::7")[0] == 303)
    prior("hermet login code from 192.0.2.83", 3600, 30)
    check("a shared IPv4 count applies to another destination", request("three@example.com", "192.0.2.83")[0] == 429)

print("NG:", ng)
sys.exit(1 if ng else 0)
