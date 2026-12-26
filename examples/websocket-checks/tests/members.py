#!/usr/bin/env python3
# The WebSocket route for members of this test site, on hermet dev (no Node.js, no Wrangler; nothing reaches
# Cloudflare):
#   python3 tests/members.py
# It builds the default mode and the stopped mode with hermet build and starts hermet dev on each, on port 8805
# (HERMET names the hermet executable; default: hermet on PATH). The client is in tests/ws.py:
#  - who may connect (only_for, limit), and what a callback reads of who connected; and the same limit on a GET API whose
#    member types are on its path and on one with .only_for: it comes after who may ask and after the query, and before
#    the handler. On a route with a {name} in its path, the values share one count, per client and per route
#  - a member who is connected and loses access: the session expires, a logout, revoke_user, a login that ends the
#    earlier session. Nothing arrives after it, and the connection is closed
#  - a login that fails: one refused for its values, one whose new session cannot be stored, and one whose earlier
#    session cannot be ended. The earlier session stays as it was, no cookie is set, and no new session stays in the
#    session KV (the second of these is the one that fails if the earlier session is ended before the new one is
#    stored); and the state of the closing of the earlier session's connections that a login answers
#    (start_with_disconnect)
#  - a handshake and the end of its session that overlap
#  - a user taken out of one room (disconnect_member), its operation IDs and its retries
#  - a room that does not confirm: Pending, the retry by the site, the retry by the record's alarm (and when it
#    comes), and the time at which the record gives up
#  - a record that does not answer: the tries within the call, Unrecorded and the errors, an answer that is lost, and
#    the logout sent again, which asks the record whatever the earlier one told it
#  - a session whose end never reached the record: the room's own check of the session store closes its connection
#    (after a minute, and at once under a fault that makes every send check), a session store that cannot be read,
#    and how many keys a check reads (also more than the 100 of one KV operation)
#  - a session store that cannot be read, at the room's real interval: who is held back in the 10 seconds a room
#    waits after a failed read, and what waits for a room while a read does not answer (3 seconds)
#  - a logout whose markers cannot all be written: when it fails, what stays as it was, and what the logout sent
#    again does; and a logout whose deletion of the stored session fails: it fails for an ID the session KV does
#    not show, and succeeds for a session it shows; when the record did not answer either, the marker for the
#    rooms that was written before the deletion stays, and closes the session's connection
#  - a logout with an ID the session KV does not show: a handshake of that session that comes after it, or
#    overlaps it, opens no connection; a session made by logging in again connects; and how many such ends a
#    user's record keeps; and that a cookie the site did not issue (a made-up ID, tag or MAC) is no session's
#    cookie: its logout reaches neither the session KV nor the record
#  - a logout form as a site writes it: a logout that fails sends the browser to the site's own page and deletes
#    no cookie (tests/logout.cjs follows it in a browser)
#  - a mode whose routes are stopped: no connection is accepted, and the end of a session still reaches the record
#    and the rooms (the stopped mode is started on the storage the default mode left), also on a build whose
#    manifest registers no route any more
# The room's faults and the sessions that expire in seconds come from hermet's feature test-faults (Cargo.toml).
import json, os, random, re, shutil, threading, time, urllib.parse
from ws import *

def post(path, body, cookie=None):
    """A POST of JSON from a page of the site. Returns the answer's JSON (or its text) and the cookie it sets."""
    args = ["-X", "POST", B + path, "-D", "-", "-H", f"Origin: {B}", "-H", "content-type: application/json", "--data-binary", json.dumps(body)]
    if cookie:
        args += ["-H", f"Cookie: {cookie}"]
    head, _, text = curl(*args).partition("\r\n\r\n")
    found = re.search(r"(?im)^set-cookie:\s*([^;\r\n]*)", head)
    try:
        return json.loads(text), (found.group(1) if found else None)
    except ValueError:
        return head.split("\r\n")[0] + " " + text, None

def login(user, cookie=None, **more):
    """Logs a user in (with `cookie`: from a browser that has that session). Returns the new session's cookie."""
    return post("/login", {"user": user, **more}, cookie)[1]
def login_with(user, cookie=None, **more):
    """A login with a session's cookie (`with`: the call that answers the state of the closing; `value_key`: the key
    of a first value; `marker_fault`: a write that fails, as in logout_with, or save: the write of the new
    session). Returns the status, the answer and
    the cookie the answer sets."""
    args = ["-X", "POST", B + "/login", "-D", "-", "-H", f"Origin: {B}", "-H", "content-type: application/json", "--data-binary", json.dumps({"user": user, **more})]
    if cookie:
        args += ["-H", f"Cookie: {cookie}"]
    head, _, text = curl(*args).partition("\r\n\r\n")
    found = re.search(r"(?im)^set-cookie:\s*([^;\r\n]*)", head)
    try:
        answer = json.loads(text)
    except ValueError:
        answer = text
    return int(head.split()[1]), answer, (found.group(1) if found else None)
def stored_sessions(mode="default"):
    """The keys of the sessions the local session KV holds (through the admin port of hermet dev)."""
    with open(os.path.join(SITE, ".hermet", "dev", mode, "admin.json")) as f:
        admin = json.load(f)
    keys, cursor = set(), None
    while True:
        query = "prefix=session:" + (f"&cursor={urllib.parse.quote(cursor)}" if cursor else "")
        page = json.loads(curl(f"http://127.0.0.1:{admin['port']}/kv/SESSIONS/?{query}", "-H", f"x-hermet-dev-token: {admin['token']}"))
        keys.update(key["name"] for key in page["keys"])
        cursor = page.get("cursor")
        if page.get("list_complete", True) or not cursor:
            return keys
def logout(cookie, with_state=True):
    return post("/logout", {"with": with_state}, cookie)[0]
def logout_with(cookie, marker=None, with_state=True):
    """A logout in which a write fails (ended-ref: the marker a room reads; ended: the logout marker; delete: the
    deletion of the stored session; None: none fails). Returns the status, the answer and the cookie the answer sets."""
    body = {"with": with_state, **({"marker_fault": marker} if marker else {})}
    head, _, text = curl("-X", "POST", B + "/logout", "-D", "-", "-H", f"Origin: {B}", "-H", "content-type: application/json", "-H", f"Cookie: {cookie}",
                         "--data-binary", json.dumps(body)).partition("\r\n\r\n")
    found = re.search(r"(?im)^set-cookie:\s*([^;\r\n]*)", head)
    try:
        answer = json.loads(text)
    except ValueError:
        answer = text
    return int(head.split()[1]), answer, (found.group(1) if found else None)
def logout_form(cookie, marker=None):
    """The logout as a site's form writes it (POST /logout-form). Returns the status, where the answer sends the
    browser, and the cookie the answer sets."""
    head = curl("-X", "POST", B + "/logout-form", "-D", "-", "-o", os.devnull, "-H", f"Origin: {B}", "-H", "content-type: application/x-www-form-urlencoded", "-H", f"Cookie: {cookie}",
                "--data", f"marker_fault={marker}" if marker else "")
    found = re.search(r"(?im)^set-cookie:\s*([^\r\n]*)", head)
    to = re.search(r"(?im)^location:\s*([^\r\n]*)", head)
    return int(head.split()[1]), (to.group(1) if to else None), (found.group(1) if found else None)
def forget(cookie):
    """Deletes the stored session of a cookie and nothing else: the session KV no longer shows it, as it does not
    show a session created elsewhere a moment ago."""
    return post("/forget", {}, cookie)[0]
def remember(cookie):
    """Puts back the stored session forget took out, whatever happened to its key since: what a location shows
    that has not seen a logout's deletion yet."""
    return post("/remember", {}, cookie)[0]
def made_up(cookie, part=1):
    """A cookie of the right form that the site did not issue: a session's cookie with one part made up (1: the
    session ID, under the same user tag; 0: the tag; 4: the MAC). The key number, the expiry and the other parts are
    the session's own."""
    name, value = cookie.split("=", 1)
    parts = value.split(".")
    parts[part] = "".join(random.choice("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_") for _ in range(22))
    return name + "=" + ".".join(parts)
def unseen_logout(user):
    """A logout of a session of the user's that the session KV does not show where it arrives: the site's own
    cookie (a login), its stored session taken out (forget), then the logout. Returns what logout_with does."""
    cookie = login(user)
    forget(cookie)
    return logout_with(cookie)
def retry(value):
    return post("/retry", {"value": value})[0]
def revoke(user, with_state=True, operation=None):
    return post("/revoke", {"user": user, "with": with_state, **({"operation": operation} if operation else {})})[0]
def disconnect(room, user, operation):
    return post("/disconnect", {"room": room, "user": user, "operation": operation})[0]
def fault(room, what):
    return post("/fault", {"room": room, "fault": what})[0]
def lost(room):
    """When the room lost each notice under the fault lose-notices (Unix milliseconds)."""
    return post("/lost", {"room": room})[0]
def checks(room):
    """How many keys the room read from the session KV in each check of its members' sessions, since a fault was
    last set on it."""
    return post("/checks", {"room": room})[0]
def deserializations(room):
    """How many times the room deserialized a socket's Kept attachment since a fault was last set on it."""
    return post("/deserializations", {"room": room})[0]
def record_fault(user, what):
    """Makes the record of a user's connections fail its next calls that tell of a closing: fail:<n> (nothing is
    done), lose-answer:<n> (done, and the answer is lost); ignore-leave:1 keeps the rooms its sessions leave."""
    return post("/record-fault", {"user": user, "fault": what})[0]
def whoami(cookie):
    return curl(B + "/whoami", "-H", f"Cookie: {cookie}")
def record_counts(user):
    """What the user's record did since this was last asked (calls, notices to rooms, ...): tests/cost.py has the words."""
    return json.loads(post("/record-counts", {"user": user})[0])
def settle(user, calls, wait=10):
    """The record's calls and notices, added up until it has answered `calls` calls or `wait` seconds are over (a
    room tells the record of a close after the close)."""
    total, end = {"calls": 0, "notices": 0}, time.time() + wait
    while True:
        got = record_counts(user)
        total = {key: total[key] + got[key] for key in total}
        if total["calls"] >= calls or time.time() > end:
            return total
        time.sleep(0.2)
def operation(at_ms=None):
    """A new operation ID: Hermet's own, or a UUIDv7 of a chosen time."""
    if at_ms is None:
        return json.loads(curl(B + "/operation"))
    h = "%012x" % at_ms + "7" + os.urandom(2).hex()[:3] + "8" + os.urandom(8).hex()[:15]
    return f"{h[:8]}-{h[8:12]}-{h[12:16]}-{h[16:20]}-{h[20:]}"
def member(room, cookie, route="members"):
    """Connects to a room with a session's cookie and reads the greeting."""
    client = Client(f"/{route}/{urllib.parse.quote(room)}/ws", headers=[f"Cookie: {cookie}"])
    return client, (client.line() if client.status == 101 else None)
def closed_with(client, code, wait=10.0):
    """Whether the next thing the client receives is a Close of this code."""
    got = client.read(wait)
    return got[:2] == ("close", code), got
def hears(client, room, text, wait=5.0):
    """Sends a notice to a room from a handler; whether this client receives it (after what the room said of
    connections that closed)."""
    sent = notify("members", room, text=text)
    got = client.line(wait)
    while isinstance(got, dict) and got.get("kind") == "left":
        got = client.line(wait)
    return isinstance(got, dict) and got.get("kind") == "notice" and got.get("text") == text, (sent, got)
def lines_for(client, seconds):
    """Everything the client receives within a time, each as line() gives it."""
    got, until = [], time.time() + seconds
    while time.time() < until:
        line = client.line(max(0.05, until - time.time()))
        if line in (("none",), ("gone",)):
            break
        got.append(line)
    return got
class Later(threading.Thread):
    """A handshake that is answered later, run beside the test."""
    def __init__(self, room, cookie):
        super().__init__()
        self.room, self.cookie, self.client = room, cookie, None
        self.start()
    def run(self):
        self.client = Client(f"/members/{urllib.parse.quote(self.room)}/ws", headers=[f"Cookie: {self.cookie}"], timeout=60)
    def status(self):
        self.join(60)
        return self.client.status if self.client else None

def slow_checks():
    """What takes the 30 seconds of a registration, or the time until the record gives up. Run beside the rest."""
    # A registration is good for 30 seconds: the site's function takes longer
    late = login("late")
    c = Later("slow-31000-late", late)
    # ... and one that was used in time, whose socket would open after the time
    fault("late-accept", "slow-accept:31000")
    c2 = Later("late-accept", login("late2"))
    # A room that never confirms, and a session that expires in 8 seconds: the record's alarm gives up once the
    # session has expired and the registration's time is over
    fault("never", "lose-notices")
    short = login("never", seconds=8)
    n, _ = member("never", short)
    ended = logout(short)
    check("never confirmed: the logout answers Pending", ended.get("closing") == "pending" and ended.get("retry"), ended)
    ok, got = closed_with(n, 4401, wait=20)
    check("never confirmed: the room's alarm closes the connection at the session's expiry", ok, got)
    again = retry(ended["retry"])
    check("never confirmed: the expiry is not a confirmation (the state is still Pending while the record tries)", again.get("closing") == "pending", again)
    # The room's own check, at its real interval: a session whose end the record never heard of (it fails all three
    # tries of the call of before, which answers nothing about it)
    began = time.time()
    k1, k2 = login("k1"), login("k2")
    gone, _ = member("minute", k1)
    stays, _ = member("minute", k2)
    record_fault("k1", "fail:3")
    logout(k1, with_state=False)
    ok, got = hears(gone, "minute", "within the minute")
    check("the room's check: a session the Gate confirmed less than a minute ago is not read again (its connection still receives, and no key was read)",
          ok and whoami(k1) == '"guest"' and checks("minute") == [], (got, whoami(k1), checks("minute")))
    stays.line()
    check("a registration past its 30 seconds does not open a connection (the function took 31 seconds); 403", c.status() == 403, c.client and c.client.head)
    check("a registration used in time does not open a connection after its 30 seconds (the room took 31 seconds); 403", c2.status() == 403, c2.client and c2.client.head)
    time.sleep(3)
    again = retry(ended["retry"])
    check("never confirmed: after the time fixed with the end, the answer is ExpiredUnconfirmed", again.get("closing") == "expired unconfirmed", again)
    time.sleep(max(0, began + 62 - time.time()))
    ok, got = hears(stays, "minute", "after the minute")
    closed, was = closed_with(gone, 4401)
    check("the room's check: a minute after the handshake, the next send reads the session store and closes the connection of the ended session (4401), which receives nothing",
          closed and was[2] == "the session has ended", was)
    check("... the member whose session is valid receives the message, and one check read four keys (two sessions, two users)", ok and checks("minute") == [4], (got, checks("minute")))
    ok, got = hears(stays, "minute", "right after")
    check("... and the send after it reads nothing: the session was confirmed a moment ago", ok and checks("minute") == [4], (got, checks("minute")))

def slow_waits():
    """A session store that cannot be read, at the room's real interval (a check a minute for a connection): the
    10 seconds a room waits after a failed read, and what waits for a room during a read. Run beside the rest."""
    q1, q3 = login("q1"), login("q3")
    a, _ = member("wait", q1)
    s1, _ = member("stall", q3)
    a_joined = time.time()
    fault("wait", "fail-reads-of:q1")
    time.sleep(4)
    b_began = time.time()
    b, _ = member("wait", login("q2"))
    b_joined = time.time()
    # a is due and b is not: the read of a's markers fails, which begins the room's wait
    time.sleep(max(0, a_joined + 60.5 - time.time()))
    failed_at = time.time()
    ok, got = hears(b, "wait", "a is due")
    nothing, was = quiet(a, 1.0)
    check("the room's wait, at the real interval: a member whose session was confirmed less than a minute ago receives; the one that is due and whose marker cannot be read receives nothing (one check, two keys)",
          failed_at < b_began + 59 and ok and nothing and checks("wait") == [2], (failed_at - b_began, got, was, checks("wait")))
    # b becomes due within the 10 seconds after the failed read: the room does not read, and b is held back too
    time.sleep(max(0, b_joined + 60.5 - time.time()))
    within = time.time() - failed_at
    notify("members", "wait", text="b is due within the wait")
    nothing_b, was_b = quiet(b, 1.5)
    nothing_a, was_a = quiet(a, 0.3)
    check("... a member who becomes due within the 10 seconds after the failed read is not checked either: the room reads nothing, and that member receives nothing although nothing is wrong with their session",
          within < 9 and nothing_b and nothing_a and checks("wait") == [2], (within, was_b, was_a, checks("wait")))
    # After the 10 seconds the room reads again: b's markers are read, a's still fail
    time.sleep(max(0, failed_at + 12.5 - time.time()))
    ok, got = hears(b, "wait", "after the wait")
    nothing, was = quiet(a, 1.0)
    check("... after the 10 seconds the room reads again (four keys): that member receives again, and the one whose marker cannot be read still receives nothing and is still connected",
          ok and nothing and checks("wait") == [2, 4], (got, was, checks("wait")))
    fault("wait", "")
    ok, got = hears(a, "wait", "the marker can be read again")
    check("... and once the marker can be read, the held member receives again", ok, got)

    # A read that does not answer: the room gives it 3 seconds, and what reaches the room meanwhile waits for it
    fault("stall", "stall-reads")
    q4 = login("q4")
    took = {}
    def send():
        began = time.time()
        took["answer"] = notify("members", "stall", text="KV does not answer")
        took["send"] = time.time() - began
    sending = threading.Thread(target=send)
    sending.start()
    time.sleep(0.5)
    began = time.time()
    s2, hello = member("stall", q4)
    took["handshake"] = time.time() - began
    sending.join()
    nothing, was = quiet(s1, 1.0)
    check("a read that does not answer is given 3 seconds: the send that waited for it took 3 to 5 seconds, the member that was due receives nothing and stays connected",
          3.0 <= took["send"] < 5.0 and nothing, (took, was))
    check("... and what reaches the room meanwhile waits for the read: a handshake that came 0.5 seconds into it was answered when it was over (after 2 to 4.5 seconds), and then as usual",
          hello is not None and 2.0 <= took["handshake"] < 4.5, (took, hello))
    fault("stall", "")
    ok, got = hears(s1, "stall", "KV answers again")
    also = s2.line()
    check("... with KV answering again both receive", ok and isinstance(also, dict) and also.get("text") == "KV answers again", (got, also))

build("default")
with Dev("default") as dev:
    slow = threading.Thread(target=slow_checks)
    slow.start()
    slow2 = threading.Thread(target=slow_waits)
    slow2.start()

    # --- Who may connect -----------------------------------------------------------------------------------------
    c = Client("/members/a/ws")
    check("only_for: a guest is answered 401", c.status == 401, c.head)
    free = login("f1", member="free")
    c = Client("/members/a/ws", headers=[f"Cookie: {free}"])
    check("only_for: a member of another type is answered 403", c.status == 403, c.head)
    u1 = login("u1")
    c = Client("/members/a/ws", headers=[f"Cookie: {u1}"], origin="https://evil.example")
    check("only_for: a member's handshake from another site is answered 403", c.status == 403, c.head)
    a1, hello = member("a", u1)
    check("only_for: a member of the type connects, and the callback reads the user and the member type the Gate confirmed",
          a1.status == 101 and hello.get("user") == "u1" and hello.get("member") == "paid" and hello.get("route") == "members", (a1.head, hello))
    g, hello = enter("a")
    check("a guest on a route for everyone has no user", g.status == 101 and hello.get("user") is None and hello.get("member") is None, hello)
    p, hello = member("a", u1, route="rooms")
    check("a visitor who is logged in connects to a route for everyone as that user", p.status == 101 and hello.get("user") == "u1" and hello.get("member") == "paid", hello)
    # A room still running the query-only protocol refuses the new upgrade during rollout.
    rollout = login("rollout")
    fault("rollout", "query-only-room")
    old, _ = member("rollout", rollout)
    check("an older room's internal 400 gives the browser 503 without a query fallback", old.status == 503, old.head)
    fault("rollout", "")
    fresh, greeting = member("rollout", rollout)
    check("a fresh handshake succeeds once the room upgrades", fresh.status == 101 and greeting.get("user") == "rollout", greeting)
    fresh.close()
    codes = [Client("/limited/ws").status for _ in range(5)]
    check("limit: the handshakes over the route's limit are answered 429", codes[:3] == [101, 101, 101] and codes[3:] == [429, 429], codes)
    # A route with a room's name in its path has one count, not one for each room: with a brake and with an exact
    # limit, per client and per route. The two brakes use one binding and the exact limits one table, and what is
    # counted at one route is not counted at another. The counts start again with each minute of the clock
    first, second = login("limit-first"), login("limit-second")
    if time.time() % 60 > 45:
        time.sleep(61 - time.time() % 60)
    codes = [Client("/limited/exact/ws").status for _ in range(5)]
    check("exact limit: the handshakes over the route's limit are answered 429", codes == [101, 101, 101, 429, 429], codes)
    for kind in ("brake", "exact"):
        def connects(path, cookie):
            c = Client(f"/limited/{kind}/{path}/ws", headers=[f"Cookie: {cookie}"])
            # An exact limit knows the end of its window, and says it
            return c.status if (c.header("retry-after") is not None) == (c.status == 429 and kind == "exact") else (c.status, c.head)
        codes = [connects(f"per-client/{room}", first) for room in ("a", "b", "c", "d", "a")]
        check(f"{kind}, per_client on a route with {{room}}: one user's handshakes share a count whatever the room is", codes == [101, 101, 101, 429, 429], codes)
        codes = [connects(f"per-client/{room}", second) for room in ("a", "b", "c", "d")]
        check(f"{kind}, per_client on a route with {{room}}: another user has a count of their own", codes == [101, 101, 101, 429], codes)
        codes = [connects(f"per-route/{room}", who) for room, who in (("a", first), ("b", second), ("c", first), ("d", second), ("a", first))]
        check(f"{kind}, per_route on a route with {{room}}: everyone's handshakes share one count whatever the room is", codes == [101, 101, 101, 429, 429], codes)

    # --- The limit of a GET API: 3 a minute for one visitor -------------------------------------------------------
    def asked(path, cookie=None, *more):
        """A GET as a page of the site sends it: the status and the body (of a HEAD with -I, the status alone)."""
        args = ["-o", "/dev/stdout", "-w", "\n%{http_code}", "-H", "sec-fetch-site: same-origin", *more, B + path]
        body, _, status = curl(*args, *(["-H", f"Cookie: {cookie}"] if cookie else [])).rpartition("\n")
        return int(status), body
    paid, free = login("limit-paid"), login("limit-free", member="free")
    # One for a member type (only_for), and one for whoever asks (a path alone)
    for path, members in (("/limited/on-the-path", True), ("/limited/whoever", False)):
        # The count starts again with each minute of the clock: these requests do not start near the end of one
        if time.time() % 60 > 45:
            time.sleep(61 - time.time() % 60)
        if members:
            refused = [asked(path)[0] for _ in range(4)] + [asked(path, free)[0] for _ in range(4)]
            check(f"{path}: a guest gets 401 and another member type 403, also more often than the limit", refused == [401] * 4 + [403] * 4, refused)
        broken = [asked(path + "?q=%zz", paid)[0] for _ in range(4)]
        check(f"{path}: a broken query is a 400, also more often than the limit", broken == [400] * 4, broken)
        got = [asked(path, paid), asked(path, paid, "-I"), asked(path, paid, "-H", "range: bytes=0-0"), asked(path, paid), asked(path, paid, "-I")]
        check(f"{path}: what was refused is not counted, a HEAD and a Range are, and the fourth is a 429", [status for status, _ in got] == [200, 200, 200, 429, 429], got)
        check(f"{path}: the handler ran for the three requests that were let in, and for no other", (got[0][1], got[2][1]) == ("1", "3"), got)
        after = [asked(path)[0], asked(path, free)[0]]
        if members:
            check(f"{path}, over the limit: a guest still gets 401 and another member type 403", after == [401, 403], after)
        else:
            check(f"{path}, over the limit for one user: a guest and another user have counts of their own", after == [200, 200], after)
    # A route with a value in its path has one count, not one for each value. The two routes use the same binding, and
    # what is counted at one is not counted at the other
    paid2 = login("limit-paid2")
    if time.time() % 60 > 45:
        time.sleep(61 - time.time() % 60)
    got = [asked(f"/limited/per-client/{id}", paid) for id in (1, 2, 3, 4, 1)]
    check("per_client on /limited/per-client/{id}: one user's requests share a count whatever the id is", got == [(200, "1"), (200, "2"), (200, "3"), (429, "Too Many Requests"), (429, "Too Many Requests")], got)
    got = [asked(f"/limited/per-client/{id}", paid2)[0] for id in (1, 2, 3, 4)]
    check("per_client on /limited/per-client/{id}: another user has a count of their own", got == [200, 200, 200, 429], got)
    got = [asked(f"/limited/per-route/{id}", who)[0] for id, who in ((1, paid), (2, paid2), (3, paid), (4, paid2), (5, paid), (1, paid))]
    check("per_route on /limited/per-route/{id}: everyone's requests share one count whatever the id is", got == [200, 200, 200, 429, 429, 429], got)

    # --- A member who only listens, and loses access -------------------------------------------------------------
    # A session's cookie with another user's tag in place of its own is not a value the site issued (the MAC is
    # over the tag and the ID): it cannot authenticate, and a logout with it ends nothing.
    own, other = login("tag-own"), login("tag-other")
    mine, _ = member("crossed", own)
    theirs, _ = member("crossed", other)
    name, value = own.split("=", 1)
    other_tag = other.split("=", 1)[1].split(".", 1)[0]
    crossed = f"{name}={other_tag}.{value.split('.', 1)[1]}"
    check("a cookie with a different owner's tag is refused", whoami(crossed) == '"guest"')
    out = logout(crossed)
    # One notice to the room: both connections are in it, and each receives it
    notify("members", "crossed", text="after a logout with a crossed cookie")
    heard = lambda got: isinstance(got, dict) and got.get("kind") == "notice" and got.get("text") == "after a logout with a crossed cookie"
    got, got2 = mine.line(5.0), theirs.line(5.0)
    check("logout with a mismatched tag ends nothing: the session of its ID is still accepted, and its connection receives",
          heard(got) and whoami(own) == '"tag-own (paid)"', (out, got, whoami(own)))
    check("the owner of the supplied tag stays connected", heard(got2), got2)
    out = logout(own)
    ok, got = closed_with(mine, 4401, wait=5.0)
    check("... and the logout with the session's own cookie closes its connection", ok and out.get("closing") == "complete", (out, got))
    theirs.close()

    u2 = login("u2")
    a2, _ = member("a", u2)
    b1, _ = member("b", u1)
    ok, got = hears(a1, "a", "to a")
    got2 = a2.line()
    check("members: a handler's message reaches the members connected to the room", ok and got2 == got[1], (got, got2))
    check("members: ... and no connection in another room", b1.read(0.5) == ("none",))
    ended = logout(u1)
    check("logout: end_with_disconnect answers Complete, with no value for a retry", ended == {"closing": "complete", "retry": None, "operation": None, "error": None}, ended)
    ok_a, got_a = closed_with(a1, 4401)
    ok_b, got_b = closed_with(b1, 4401)
    ok_p, got_p = closed_with(p, 4401)
    check("logout: the session's connections are closed with 4401, in every room and on a route for everyone", ok_a and ok_b and ok_p, (got_a, got_b, got_p))
    ok, got = hears(a2, "a", "after the logout")
    check("logout: another member's connection in the room stays, and receives", ok, got)
    check("logout: the session is no session any more", whoami(u1) == '"guest"', whoami(u1))
    c = Client("/members/a/ws", headers=[f"Cookie: {u1}"])
    check("logout: a handshake with the ended session is answered 401", c.status == 401, c.head)

    u3 = login("u3")
    u3b = login("u3")
    a3, _ = member("a", u3)
    b3, _ = member("b", u3b)
    done = revoke("u3")
    check("revoke_user_with_disconnect answers Complete, with the operation ID Hermet made", done.get("closing") == "complete" and re.fullmatch(r"[0-9a-f-]{36}", done.get("operation") or ""), done)
    ok_a, got_a = closed_with(a3, 4401)
    ok_b, got_b = closed_with(b3, 4401)
    check("revoke_user: the connections of every session of the user are closed with 4401", ok_a and ok_b, (got_a, got_b))
    check("revoke_user: ... and the sessions are no sessions any more", whoami(u3) == '"guest"' and whoami(u3b) == '"guest"')

    # Expiry: the time is read at each send, and the room's alarm closes the connection
    short = login("u4", seconds=3)
    e, _ = member("expiry", short)
    ok, got = hears(e, "expiry", "before the expiry")
    check("expiry: before the time, the connection receives", ok, got)
    ok, got = closed_with(e, 4401)
    check("expiry: at the time, the room's alarm closes the connection with 4401", ok and "expired" in got[2], got)
    # An earlier alarm runs while the next connection waits to be accepted.
    first, greeting = member("overlap-expiry", login("earlier", seconds=3))
    fault("overlap-expiry", "slow-accept:4000")
    later, _ = member("overlap-expiry", login("later", seconds=8))
    first_ok, first_got = closed_with(first, 4401)
    # Answering the first close can deliver that member's departure before the next close.
    later_got = later.line()
    if isinstance(later_got, dict) and later_got.get("kind") == "left" and later_got.get("connection") == greeting["connection"]:
        later_got = later.line()
    later_ok = isinstance(later_got, tuple) and later_got[:2] == ("close", 4401)
    check("expiry: an alarm during acceptance leaves the next connection its own alarm",
          first_ok and later_ok, (first_got, later_got))
    # ... with the alarm held back: nothing is sent after the time, also while the connection is still open
    fault("expiry2", "skip-alarm")
    short = login("u4", seconds=3)
    e, _ = member("expiry2", short)
    other, _ = member("expiry2", u2)
    time.sleep(3.5)
    ok, got = hears(other, "expiry2", "after the expiry")
    still = e.read(1.0)
    check("expiry: a message sent after the time and before the connection is closed reaches the others, and not that connection", ok and still == ("none",), (got, still))
    e.say({"text": "from an expired session"})
    ok, got = closed_with(e, 4401)
    heard = other.read(1.0)
    check("expiry: a message from that connection reaches no callback, and closes it with 4401",
          ok and not (heard[0] == "text" and "from an expired session" in heard[1]), (got, heard))
    other.close()

    # --- The calls of before: end, a login that ends the earlier session, revoke_user ------------------------------
    u5 = login("u5")
    c5, _ = member("a", u5)
    check("end (the call of before) answers as before", logout(u5, with_state=False) == {"closing": None, "retry": None, "operation": None, "error": None})
    ok, got = closed_with(c5, 4401)
    check("end (the call of before) closes the session's connections", ok, got)
    u5 = login("u5")
    c5, _ = member("a", u5)
    u5b = login("u5", cookie=u5)
    ok, got = closed_with(c5, 4401)
    check("a login that ends the earlier session closes that session's connections", ok and whoami(u5) == '"guest"' and whoami(u5b) == '"u5 (paid)"', got)
    c5, _ = member("a", u5b)
    revoke("u5", with_state=False)
    ok, got = closed_with(c5, 4401)
    check("revoke_user (the call of before) closes the connections of the user's sessions", ok, got)

    # --- A login that fails leaves the earlier session; the state of the closing a login answers ------------------
    f1 = login("f1")
    cf, _ = member("fail", f1)
    before = stored_sessions()
    status, out, cookie = login_with("f1", f1, value_key="a b")
    ok, got = hears(cf, "fail", "after a login refused for its values")
    check("a login refused for its values (400) sets no cookie: the earlier session is still accepted and its connection receives",
          status == 400 and cookie is None and whoami(f1) == '"f1 (paid)"' and ok, (status, out, cookie, whoami(f1), got))
    check("... and nothing was written to the session KV", stored_sessions() == before, stored_sessions() ^ before)
    status, out, cookie = login_with("f1", f1, **{"with": True, "value_key": "a b"})
    check("... the same with the call that answers the state of the closing", status == 400 and cookie is None and whoami(f1) == '"f1 (paid)"', (status, out, cookie))
    # The new session cannot be stored. It is written before the earlier session is ended, so nothing has changed:
    # with the earlier session ended first, this login would leave the visitor logged out
    for how, more in (("start", {}), ("start_with_disconnect", {"with": True})):
        status, out, cookie = login_with("f1", f1, marker_fault="save", **more)
        ok, got = hears(cf, "fail", f"after a login whose session could not be stored ({how})")
        check(f"a login whose new session cannot be stored ({how}) fails (500) and sets no cookie: the earlier session is still accepted and its connection receives",
              status == 500 and cookie is None and whoami(f1) == '"f1 (paid)"' and ok, (status, out, cookie, whoami(f1), got))
        check("... and nothing was written to the session KV", stored_sessions() == before, stored_sessions() ^ before)
    # The earlier session's first marker (the one a room reads) cannot be written: nothing of it has changed
    status, out, cookie = login_with("f1", f1, marker_fault="ended-ref")
    ok, got = hears(cf, "fail", "after a login that could not end the earlier session")
    check("a login whose earlier session cannot be ended (the marker a room reads is not written) fails (500) and sets no cookie: the earlier session is still accepted and its connection receives",
          status == 500 and cookie is None and whoami(f1) == '"f1 (paid)"' and ok, (status, out, cookie, whoami(f1), got))
    check("... and the new session is not left in the session KV", stored_sessions() == before, stored_sessions() ^ before)
    # The logout marker cannot be written (the marker a room reads was written before it): the session is accepted
    status, out, cookie = login_with("f1", f1, marker_fault="ended")
    check("a login whose earlier session cannot be ended (the logout marker is not written) fails (500) and sets no cookie: the earlier session is still accepted",
          status == 500 and cookie is None and whoami(f1) == '"f1 (paid)"', (status, out, cookie, whoami(f1)))
    check("... and the new session is not left in the session KV", stored_sessions() == before, stored_sessions() ^ before)
    # The login sent again ends the earlier session and answers the closing of its connections
    f2 = login("f2")
    cf2, _ = member("fail", f2)
    status, out, f2b = login_with("f2", f2, **{"with": True})
    ok, got = closed_with(cf2, 4401)
    check("start_with_disconnect: the login answers the new session's cookie and Complete once the room has closed the earlier session's connection",
          status == 200 and isinstance(out, dict) and out.get("closing") == "complete" and out.get("retry") is None and ok and whoami(f2) == '"guest"' and whoami(f2b) == '"f2 (paid)"', (status, out, got))
    status, out, f3 = login_with("f3", None, **{"with": True})
    check("start_with_disconnect: a login that replaces no session answers Complete", status == 200 and isinstance(out, dict) and out.get("closing") == "complete" and whoami(f3) == '"f3 (paid)"', (status, out))
    # The record does not answer: the login succeeds, and says that the record is not known to have the end
    cf3, _ = member("fail", f3)
    record_fault("f3", "fail:3")
    status, out, f3b = login_with("f3", f3, **{"with": True})
    check("start_with_disconnect: when the record of the user's connections does not answer, the login succeeds and answers Unrecorded with the value to retry with",
          status == 200 and isinstance(out, dict) and out.get("closing") == "unrecorded" and bool(out.get("retry")) and whoami(f3) == '"guest"' and whoami(f3b) == '"f3 (paid)"', (status, out))
    again = retry(out.get("retry")) if isinstance(out, dict) and out.get("retry") else None
    ok, got = closed_with(cf3, 4401)
    check("... retry_session_disconnect with that value closes the earlier session's connection (Complete)", isinstance(again, dict) and again.get("closing") == "complete" and ok, (again, got))

    # --- A handshake and the end of its session that overlap ------------------------------------------------------
    for how in ("logout", "revoke_user"):
        end = (lambda cookie, user: logout(cookie)) if how == "logout" else (lambda cookie, user: revoke(user))
        # The end returns after the registration and before the room asks
        u6 = login("u6")
        c = Later("slow-2500-x", u6)
        time.sleep(1.0)
        ended = end(u6, "u6")
        check(f"overlap, {how}: the end between the registration and the room's question answers Complete (no room has a connection)", ended.get("closing") == "complete", ended)
        check(f"overlap, {how}: ... and the room's question is refused: no connection opens; 401", c.status() == 401, c.client and c.client.head)
        # The room has asked and has not finished accepting when the notice arrives
        fault("slow-room", "slow-accept:2500")
        u6 = login("u6")
        c = Later("slow-room", u6)
        time.sleep(1.2)
        ended = end(u6, "u6")
        check(f"overlap, {how}: the end while the room is accepting answers Complete", ended.get("closing") == "complete", ended)
        check(f"overlap, {how}: ... and the connection is not accepted; 401", c.status() == 401, c.client and c.client.head)
        fault("slow-room", "")

    # --- Rooms a session left -------------------------------------------------------------------------------------
    # The room tells the user's record when a session's last connection in it closes, and the record takes the room
    # out of the session's list: the session's end tells the rooms that are left. A room that can still hold a
    # connection of the session stays in the list, and its connections are closed before the end answers Complete
    # Two tabs in one room: the first tab's close tells the record nothing; the second's does
    cookie = login("tabs")
    first, _ = member("tabs-1", cookie)
    second, _ = member("tabs-1", cookie)
    elsewhere, _ = member("tabs-2", cookie)
    record_counts("tabs")
    first.close()
    time.sleep(1)
    one = settle("tabs", 1, wait=1)
    second.close()
    two = settle("tabs", 1)
    check("two tabs in one room: the close of the first tells the record nothing, the close of the second tells it once",
          one["calls"] == 0 and two["calls"] == 1, (one, two))
    out = logout(cookie)
    ok, got = closed_with(elsewhere, 4401)
    told = record_counts("tabs")
    check("... the logout tells the one room the session is still in, and closes its connection (Complete)",
          out.get("closing") == "complete" and ok and told["notices"] == 1, (out, got, told))
    # Two tabs, and the logout while both are open: the room is told once and closes both
    cookie = login("tabs")
    first, _ = member("tabs-3", cookie)
    second, _ = member("tabs-3", cookie)
    record_counts("tabs")
    out = logout(cookie)
    ok, got = closed_with(first, 4401)
    ok2, got2 = closed_with(second, 4401)
    told = record_counts("tabs")
    time.sleep(1)
    after = record_counts("tabs")
    check("two tabs in one room at the logout: one notice closes both (Complete), and their closes tell the record nothing",
          out.get("closing") == "complete" and ok and ok2 and told["notices"] == 1 and after["calls"] == 0, (out, got, got2, told, after))

    # A reconnect after the room was left: the handshake puts the room back in the list
    cookie = login("again")
    gone, _ = member("again-1", cookie)
    record_counts("again")
    gone.close()
    left = settle("again", 1)
    back, _ = member("again-1", cookie)
    out = logout(cookie)
    ok, got = closed_with(back, 4401)
    told = record_counts("again")
    check("a reconnect to a room the session left: the logout tells the room again and closes the new connection (Complete)",
          left["calls"] == 1 and back.status == 101 and out.get("closing") == "complete" and ok and told["notices"] == 1, (left, out, got, told))

    # Closes that were interrupted: the client's connection is cut without a Close frame, the connection fails
    # (connection-error), and a failure whose attachment could not be cleared (failed-clear, claimed by the close
    # that follows). Each tells the record once that the session left, and the logout tells no room
    for case in ("cut", "connection-error", "failed-clear"):
        user = "cut-" + case
        cookie = login(user)
        leaving, hello = member(user, cookie)
        record_counts(user)
        if case == "cut":
            leaving.sock.close()
        else:
            fault(user, case + ":" + hello["connection"])
            closed_with(leaving, 1011)
        left = settle(user, 1)
        time.sleep(0.5)
        more = record_counts(user)
        out = logout(cookie)
        told = record_counts(user)
        check(f"an interrupted close ({case}): the record is told once that the session left, and the logout tells no room (Complete)",
              left["calls"] == 1 and more["calls"] == 0 and out.get("closing") == "complete" and told["notices"] == 0, (left, more, out, told))

    # A connection being accepted while the session's other connections in the room close: the room says nothing
    # of leaving until it is accepted, and the logout after it closes it
    cookie = login("entering")
    staying, _ = member("entering-1", cookie)
    record_counts("entering")
    fault("entering-1", "slow-accept:3000")
    c = Later("entering-1", cookie)
    time.sleep(1.2)
    fault("entering-1", "")
    quick, _ = member("entering-1", cookie)
    quick.close()
    staying.close()
    status = c.status()
    hello = c.client.line() if status == 101 else None
    meanwhile = settle("entering", 4, wait=2)
    out = logout(cookie)
    ok, got = closed_with(c.client, 4401) if status == 101 else (False, status)
    told = record_counts("entering")
    check("a connection accepted while the session's other connections in the room closed: the record is not told that the session left, and the logout closes it (Complete)",
          status == 101 and meanwhile["calls"] == 4 and out.get("closing") == "complete" and ok and told["notices"] == 1, (status, meanwhile, out, got, told))

    # A user taken out of a room (disconnect_member): the closes tell the record, and the session's logout later
    # tells no room
    cookie = login("taken")
    taken, _ = member("taken-1", cookie)
    record_counts("taken")
    out = disconnect("taken-1", "taken", operation())
    ok, got = closed_with(taken, 4403)
    # The call of disconnect_member, and the room's after the close
    settle("taken", 2)
    out2 = logout(cookie)
    told = record_counts("taken")
    check("disconnect_member: the closes it made take the room out of the session's list, and a later logout tells no room",
          out.get("closing") == "complete" and ok and out2.get("closing") == "complete" and told["notices"] == 0, (out, got, out2, told))

    # A terminal error claims the departure only if it can consume the attachment.
    for case in ("connection-error", "failed-clear"):
        watcher, _ = member(case, login("watcher"))
        leaving, hello = member(case, login("leaving"))
        fault(case, case + ":" + hello["connection"])
        before = lines_for(watcher, 0.5) if case == "failed-clear" else [watcher.line()]
        ok, got = closed_with(leaving, 1011)
        after = [watcher.line()] if case == "failed-clear" else []
        more = lines_for(watcher, 0.5)
        expected = {"kind": "left", "connection": hello["connection"], "user": "leaving"}
        check(f"{case}: exactly one departure, reported by the first event that clears the attachment",
              ok and (before, after) == (([], [expected]) if case == "failed-clear" else ([expected], [])) and not more,
              (before, got, after, more))
        watcher.close()

    # A room upgraded with old attachments still reports the connection's departure.
    watcher, _ = member("rollout", login("watcher"))
    leaving, hello = member("rollout", login("leaving"))
    fault("rollout", "legacy-attachment:" + hello["connection"])
    notify("members", "rollout", text="after rollout")
    ok, got = closed_with(leaving, 4401)
    expected = {"kind": "left", "connection": hello["connection"], "user": "leaving"}
    lines = [watcher.line(), watcher.line()] + lines_for(watcher, 0.5)
    check("a legacy connection closes before delivery and reports exactly one departure",
          ok and lines.count(expected) == 1, (got, lines))
    watcher.close()

    # Permission ends when the room confirms, even while the close handshake is pending.
    for case, code in (("remove", 4403), ("logout", 4401)):
        name = "closing-" + case
        cookie = login(name)
        watcher, _ = member(name, login("watcher"))
        leaving, _ = member(name, cookie)
        out = disconnect(name, name, operation()) if case == "remove" else logout(cookie)
        frame = leaving.read(5.0, answer_close=False)
        leaving.say({"text": "during close"})
        heard = lines_for(watcher, 1.0)
        check(f"{case}: messages stop before the peer answers the close",
              out.get("closing") == "complete" and frame[:2] == ("close", code) and not heard,
              (out, frame, heard))
        leaving.close(code)
        watcher.close()

    # --- A user taken out of one room -----------------------------------------------------------------------------
    u7, u7b, u8 = login("u7"), login("u7"), login("u8")
    a7, _ = member("a", u7)
    a7b, _ = member("a", u7b)
    b7, _ = member("b", u7)
    a8, _ = member("a", u8)
    op = operation()
    out = disconnect("a", "u7", op)
    check("disconnect_member answers Complete", out.get("closing") == "complete", out)
    ok, got = closed_with(a7, 4403)
    ok2, got2 = closed_with(a7b, 4403)
    check("disconnect_member: the user's connections in the room are closed with 4403, for every session of theirs", ok and ok2, (got, got2))
    okb, gotb = hears(b7, "b", "to b")
    ok8, got8 = hears(a8, "a", "to a")
    check("disconnect_member: the user's connection in another room stays open, and another user's in the room", okb and ok8, (gotb, got8))
    check("disconnect_member: the session is still valid", whoami(u7) == '"u7 (paid)"', whoami(u7))
    a7, hello = member("a", u7)
    check("disconnect_member: a later handshake is the function's to decide (here it lets the user in)", a7.status == 101, a7.head)
    out = disconnect("a", "u7", op)
    ok, got = hears(a7, "a", "after the second call")
    check("disconnect_member: a call under the same operation ID closes nothing permitted since", out.get("closing") == "complete" and ok, (out, got))
    out = disconnect("b", "u7", op)
    ok, got = hears(b7, "b", "after the conflict")
    check("disconnect_member: the same operation ID with another room is answered as a conflict, and nothing is closed there", "conflict" in (out.get("error") or "") and ok, (out, got))
    now = int(time.time() * 1000)
    out = disconnect("b", "u7", operation(now + 120_000))
    check("disconnect_member: an operation ID dated more than 60 seconds ahead is answered with an error", "ahead" in (out.get("error") or ""), out)
    out = disconnect("b", "u7", operation(now - 25 * 3600 * 1000))
    check("disconnect_member: an operation ID past its 24 hours is answered with the error that says it has expired", "expired" in (out.get("error") or ""), out)
    out = disconnect("b", "u7", "not-an-id")
    ok, got = hears(b7, "b", "after the errors")
    check("disconnect_member: ... and none of them closes a connection", out.get("error") and ok, (out, got))
    out = disconnect("b", "u7", operation(now + 30_000))
    ok, got = closed_with(b7, 4403)
    check("disconnect_member: an operation ID dated ahead within the 60 seconds is accepted", out.get("closing") == "complete" and ok, (out, got))

    # A handshake and the closing in one room that overlap
    c = Later("slow-2500-y", u7)
    time.sleep(1.0)
    out = disconnect("slow-2500-y", "u7", operation())
    check("overlap, disconnect_member: a registration made before the operation and not used yet is refused at the room's question; 403",
          out.get("closing") == "complete" and c.status() == 403, (out, c.client and c.client.head))
    fault("slow-room", "slow-accept:2500")
    c = Later("slow-room", u7)
    time.sleep(1.2)
    out = disconnect("slow-room", "u7", operation())
    check("overlap, disconnect_member: a registration used before the operation, whose connection reaches the accepting after Complete, is not accepted; 403",
          out.get("closing") == "complete" and c.status() == 403, (out, c.client and c.client.head))
    fault("slow-room", "")

    # The room does not confirm: Pending, and the retry under the same operation ID
    fault("deaf", "lose-notices")
    old, _ = member("deaf", u7)
    op = operation()
    out = disconnect("deaf", "u7", op)
    check("disconnect_member: a room that does not confirm leaves the answer Pending", out.get("closing") == "pending", out)
    new, _ = member("deaf", u7)
    check("disconnect_member: after Pending, the user who is let in again connects", new.status == 101, new.head)
    fault("deaf", "")
    out = disconnect("deaf", "u7", op)
    ok, got = closed_with(old, 4403)
    ok2, got2 = hears(new, "deaf", "after the retry")
    check("disconnect_member: the retry under the same ID closes the connections from before, and the one made since stays open", out.get("closing") == "complete" and ok and ok2, (out, got, got2))
    # The caller never received the first answer
    old, _ = member("lost", u7)
    op = operation()
    disconnect("lost", "u7", op)
    new, _ = member("lost", u7)
    out = disconnect("lost", "u7", op)
    ok, got = closed_with(old, 4403)
    ok2, got2 = hears(new, "lost", "after the lost answer")
    check("disconnect_member: a caller that never received the first answer calls again under the same ID: the number saved then is used", out.get("closing") == "complete" and ok and ok2, (out, got, got2))

    # --- The end of a session whose room does not confirm ---------------------------------------------------------
    fault("deaf2", "lose-notices")
    u9 = login("u9")
    old, _ = member("deaf2", u9)
    old2, _ = member("deaf2", u9)
    ended = logout(u9)
    check("end_with_disconnect: a room that does not confirm leaves the answer Pending, with the value for the retry", ended.get("closing") == "pending" and ended.get("retry"), ended)
    value = ended.get("retry") or ""
    check("end_with_disconnect: the session has ended all the same", whoami(u9) == '"guest"', whoami(u9))
    c = Client("/members/deaf2/ws", headers=[f"Cookie: {u9}"])
    check("end_with_disconnect: no new connection of that session is permitted meanwhile", c.status == 401, c.head)
    name = u9.split("=")[0]
    check("the value for the retry is no session's cookie", whoami(f"{name}={value}") == '"guest"' and u9.split("=")[1] not in value, value)
    u9b = login("u9")
    new, _ = member("deaf2", u9b)
    old2.close()
    again = retry(value)
    check("retry_session_disconnect: one of the session's two connections has closed, and the state stays Pending until the room confirms", again.get("closing") == "pending", again)
    # The logout sent again with the session's own cookie (Issue #308): the record has the end and the room has not
    # confirmed yet. The answer is the record's, with a value for the retry; the retry below uses that value
    resent = logout(u9)
    check("end_with_disconnect sent again while the room still does not confirm: Pending, with a value for the retry, and the session stays ended",
          resent.get("closing") == "pending" and resent.get("retry") and whoami(u9) == '"guest"', resent)
    value = resent.get("retry") or value
    fault("deaf2", "")
    again = retry(value)
    old.read(1.0)  # what the room said of the connection that closed
    ok, got = closed_with(old, 4401)
    ok2, got2 = hears(new, "deaf2", "after the retry")
    check("retry_session_disconnect (with the value of the logout sent again): once the room answers, the closing is Complete and the old session's connection is closed", again.get("closing") == "complete" and ok, (again, got))
    check("retry_session_disconnect: the session made by logging in again is valid, and its connection stays open", ok2 and whoami(u9b) == '"u9 (paid)"', got2)
    check("retry_session_disconnect: text that is not such a value is refused", retry("v1.x").get("error") == "not a value" and retry(u9.split("=")[1]).get("error") == "not a value")

    fault("deaf3", "lose-notices")
    u10 = login("u10")
    old, _ = member("deaf3", u10)
    done = revoke("u10")
    check("revoke_user_with_disconnect: a room that does not confirm leaves the answer Pending; the sessions are revoked", done.get("closing") == "pending" and whoami(u10) == '"guest"', done)
    time.sleep(0.01)
    u10b = login("u10")
    new, _ = member("deaf3", u10b)
    fault("deaf3", "")
    again = revoke("u10", operation=done.get("operation"))
    ok, got = closed_with(old, 4401)
    ok2, got2 = hears(new, "deaf3", "after the retry")
    check("revoke_user_with_disconnect: the retry under the same ID completes the closing", again.get("closing") == "complete" and again.get("operation") == done.get("operation") and ok, (again, got))
    check("revoke_user_with_disconnect: ... the time of the revocation has not moved: the session made since is valid, and its connection stays open", ok2 and whoami(u10b) == '"u10 (paid)"', (got2, whoami(u10b)))
    # A retry under an older ID after a later revocation
    first = done.get("operation")
    second = revoke("u10")
    u10c = login("u10")
    again = revoke("u10", operation=first)
    check("revoke_user_with_disconnect: a retry under an older ID does not undo a later revocation, and ends nothing made since",
          second.get("closing") == "complete" and again.get("closing") == "complete" and whoami(u10b) == '"guest"' and whoami(u10c) == '"u10 (paid)"', (second, again, whoami(u10b), whoami(u10c)))

    # Without a retry by the site: the record's alarm tries the notice again
    for how in ("end", "revoke_user"):
        fault("deaf4", "lose-notices")
        u11 = login("u11")
        old, _ = member("deaf4", u11)
        if how == "end":
            logout(u11, with_state=False)
        else:
            revoke("u11", with_state=False)
        ok, got = hears(old, "deaf4", "the notice was lost")
        check(f"{how} (the call of before), the notice lost: the connection is still open", ok, got)
        fault("deaf4", "")
        ok, got = closed_with(old, 4401, wait=20)
        check(f"{how} (the call of before): the record's alarm tries again, and the connection is closed once the room answers", ok, got)

    # When the record tries again: the call carries the notice once, and the alarm follows 5 seconds later (a tenth
    # either way), then 10 seconds after that. A call is one try: it is not counted twice
    for i, how in enumerate(("end", "revoke_user", "end_with_disconnect")):
        # A room and a user of its own each time: a notice of the round before, tried again later, is not counted
        room, user = f"deaf5{i}", f"u12{i}"
        fault(room, "lose-notices")
        u12 = login(user)
        member(room, u12)
        if how == "revoke_user":
            revoke(user, with_state=False)
        else:
            logout(u12, with_state=how != "end")
        time.sleep(18)
        times = lost(room)
        waits = [round((b - a) / 1000, 1) for a, b in zip(times, times[1:])]
        check(f"{how}: the room is told once by the call, then by the alarm after 5 and after 10 more seconds", len(waits) == 2 and 4.4 <= waits[0] <= 6.5 and 8.9 <= waits[1] <= 12, (times, waits))
        fault(room, "")

    # --- A record that does not answer -------------------------------------------------------------------------
    # Two failures: the call tries three times, and the third is answered
    v1 = login("v1")
    old, _ = member("rec", v1)
    record_fault("v1", "fail:2")
    ended = logout(v1)
    ok, got = closed_with(old, 4401)
    check("the record fails twice: the third try within the call is answered (Complete), and the connection is closed", ended.get("closing") == "complete" and not ended.get("retry") and ok, (ended, got))
    said = dev.said()
    check("... and the log names the tries", "the end of a session was not answered" in said and "try 2 of 3 follows" in said and "try 3 of 3 follows" in said, said[-1500:])

    # Three failures: the session is ended, and the answer says that the record is not known to have it
    v2 = login("v2")
    old, _ = member("rec", v2)
    record_fault("v2", "fail:6")
    ended = logout(v2)
    check("the record fails three times: the session is ended, and the answer is Unrecorded with the value for a retry", ended.get("closing") == "unrecorded" and ended.get("retry") and whoami(v2) == '"guest"', (ended, whoami(v2)))
    ok, got = hears(old, "rec", "nobody told the record")
    check("... the connection is still open: nothing has closed it (the room's own check comes a minute after the handshake)", ok, got)
    again = retry(ended.get("retry") or "")
    check("retry_session_disconnect while the record still fails: Unrecorded again", again.get("closing") == "unrecorded", again)
    again = retry(ended.get("retry") or "")
    ok, got = closed_with(old, 4401)
    check("retry_session_disconnect once the record answers: Complete, and the connection is closed", again.get("closing") == "complete" and ok, (again, got))

    # The call of before: the same, said in the log
    v3 = login("v3")
    old, _ = member("rec", v3)
    record_fault("v3", "fail:3")
    logout(v3, with_state=False)
    ok, got = hears(old, "rec", "end() could not tell the record")
    check("end (the call of before), the record fails three times: the session is ended and the connection stays open", ok and whoami(v3) == '"guest"', (got, whoami(v3)))
    check("... and the log says that the record did not answer, and that nothing is guaranteed to try again", "did not answer to the end of a session in 3 tries" in dev.said() and "not guaranteed that anything tries again" in dev.said(), dev.said()[-1500:])

    # The logout sent again (Issue #308): the ID has its logout marker, and the record is asked all the same. Above,
    # the logout ended the session and did not reach the record, so the record is told now. Before, the logout sent
    # again answered Complete without asking, and the connection stayed open
    again = logout(v3)
    ok, got = closed_with(old, 4401)
    check("the logout sent again after the record did not answer: the record is told now (Complete), and the connection is closed",
          again.get("closing") == "complete" and not again.get("retry") and ok, (again, got))
    # While the record still does not answer, the logout sent again says so, with the value to go on with
    v3b = login("v3b")
    old, _ = member("rec", v3b)
    record_fault("v3b", "fail:6")
    logout(v3b, with_state=False)
    again = logout(v3b)
    check("the logout sent again while the record still does not answer: Unrecorded with the value for a retry, and the session stays ended",
          again.get("closing") == "unrecorded" and again.get("retry") and whoami(v3b) == '"guest"', (again, whoami(v3b)))
    again = retry(again.get("retry") or "")
    ok, got = closed_with(old, 4401)
    check("... retry_session_disconnect with that value once the record answers: Complete, and the connection is closed", again.get("closing") == "complete" and ok, (again, got))
    # Sent once more, the record has the end: it answers the state it has
    again = logout(v3b)
    check("... and the logout sent once more answers Complete, with nothing to retry", again.get("closing") == "complete" and not again.get("retry"), again)

    # An answer that is lost: the record has the end and has told the room; the next try finds that
    v4 = login("v4")
    old, _ = member("rec", v4)
    record_fault("v4", "lose-answer:1")
    ended = logout(v4)
    ok, got = closed_with(old, 4401)
    check("the record's answer is lost once: the next try within the call answers what the first did (Complete)", ended.get("closing") == "complete" and ok, (ended, got))
    v5 = login("v5")
    old, _ = member("rec", v5)
    record_fault("v5", "lose-answer:3")
    ended = logout(v5)
    ok, got = closed_with(old, 4401)
    check("every answer is lost: Unrecorded does not say that nothing was saved (the connection is closed)", ended.get("closing") == "unrecorded" and ok, (ended, got))
    again = retry(ended.get("retry") or "")
    check("... and the retry finds the closing Complete", again.get("closing") == "complete", again)

    # revoke_user_with_disconnect: an error, and the call under the same ID goes on from what was fixed
    v6 = login("v6")
    old, _ = member("rec", v6)
    op = operation()
    record_fault("v6", "fail:3")
    out = revoke("v6", operation=op)
    check("revoke_user_with_disconnect, the record fails three times: an error, and nothing is revoked", isinstance(out, str) and " 500 " in out and whoami(v6) == '"v6 (paid)"', (out, whoami(v6)))
    out = revoke("v6", operation=op)
    ok, got = closed_with(old, 4401)
    check("... the call under the same ID revokes and closes (Complete)", out.get("closing") == "complete" and whoami(v6) == '"guest"' and ok, (out, got))
    v7 = login("v7")
    old, _ = member("rec", v7)
    op = operation()
    record_fault("v7", "lose-answer:3")
    out = revoke("v7", operation=op)
    ok, got = closed_with(old, 4401)
    check("revoke_user_with_disconnect, every answer lost: an error, while the record has fixed the revocation and closed the connection", isinstance(out, str) and " 500 " in out and ok, (out, got))
    v7b = login("v7")
    new, _ = member("rec", v7b)
    out = revoke("v7", operation=op)
    ok, got = hears(new, "rec", "made after the revocation")
    check("... the call under the same ID keeps the time fixed first: a session made since is valid, and its connection stays open",
          out.get("closing") == "complete" and whoami(v7) == '"guest"' and whoami(v7b) == '"v7 (paid)"' and ok, (out, whoami(v7), whoami(v7b), got))

    # disconnect_member: an error, and the call under the same ID closes
    v8 = login("v8")
    old, _ = member("rec", v8)
    op = operation()
    record_fault("v8", "fail:3")
    out = disconnect("rec", "v8", op)
    check("disconnect_member, the record fails three times: the error that says the record could not be called", "could not be called" in (out.get("error") or ""), out)
    out = disconnect("rec", "v8", op)
    ok, got = closed_with(old, 4403)
    check("... the call under the same ID closes (Complete)", out.get("closing") == "complete" and ok, (out, got))

    # --- The room's own check of the session store ------------------------------------------------------------
    # The fault check-every-send makes each send check every member's connection, in place of once a minute
    w1, w2 = login("w1"), login("w2")
    gone, _ = member("chk", w1)
    stays, _ = member("chk", w2)
    fault("chk", "check-every-send")
    ok, got = hears(stays, "chk", "both are members")
    also = gone.line()
    check("the room's check: sessions that have not ended are confirmed, and both connections receive", ok and also.get("text") == "both are members" and checks("chk") == [4], (got, also, checks("chk")))
    record_fault("w1", "fail:3")
    logout(w1, with_state=False)
    ok, got = hears(stays, "chk", "after the logout nobody told the record of")
    closed, was = closed_with(gone, 4401)
    check("the room's check, end (the call of before) whose record failed three times: the next send closes the connection (4401) before anything is sent to it",
          closed and was[2] == "the session has ended" and whoami(w1) == '"guest"', (was, whoami(w1)))
    check("... and the other member receives the message", ok, got)
    check("... the log says that the session store closed it, not a notice", "the session store says their session has ended" in dev.said(), dev.said()[-1500:])

    # revoke_user (the call of before) whose record failed: the call fails and nothing is revoked. A write of the
    # marker beside the record would be outside the order the record keeps
    w3 = login("w3")
    gone, _ = member("chk", w3)
    record_fault("w3", "fail:3")
    out = revoke("w3", with_state=False)
    ok, got = hears(gone, "chk", "after a revocation that failed")
    check("revoke_user (the call of before) whose record failed three times: the call answers 500, the session is still accepted and its connection receives",
          isinstance(out, str) and " 500" in out and ok and whoami(w3) == '"w3 (paid)"', (out, got, whoami(w3)))
    check("... and the log says that the record did not answer and that the call wrote no time", "revoke_user: the record of the user's revocations did not answer in 3 tries" in dev.said() and "this call wrote none" in dev.said(), dev.said()[-1500:])
    # The call again, with a room that loses the record's notice: the user's revocation marker closes, and a session
    # made after the revocation stays
    fault("chk", "lose-notices-and-check-every-send")
    out = revoke("w3", with_state=False)
    w3b = login("w3")
    new, _ = member("chk", w3b)
    ok, got = hears(new, "chk", "after the revocation whose notice the room lost")
    closed, was = closed_with(gone, 4401)
    check("the room's check, revoke_user (the call of before) whose notice the room lost: the next send closes the connection of the revoked session (4401)",
          closed and whoami(w3) == '"guest"' and len(lost("chk")) >= 1, (out, was, whoami(w3), lost("chk")))
    check("... and the connection of a session made after the revocation receives", ok and whoami(w3b) == '"w3 (paid)"', (got, whoami(w3b)))
    fault("chk", "check-every-send")

    # A message from a member whose session has ended reaches no callback
    w4 = login("w4")
    gone, _ = member("chk", w4)
    record_fault("w4", "fail:3")
    logout(w4, with_state=False)
    lines_for(stays, 1.0)
    gone.say({"text": "said after the logout"})
    closed, was = closed_with(gone, 4401)
    got = lines_for(stays, 1.5)
    check("the room's check: a message from a member whose session has ended closes the connection (4401) and reaches no callback (nobody receives it)",
          closed and not any(isinstance(line, dict) and line.get("kind") == "said" for line in got), (was, got))
    stays.say({"text": "said by a member"})
    got = lines_for(new, 1.5)
    check("... and a message from a member whose session is valid reaches the room as before", any(isinstance(line, dict) and line.get("text") == "said by a member" for line in got), got)

    # One key for a session and one for a user: two tabs of one session, and a second session of the same user
    w5 = login("w5")
    tabs = [member("keys", w5)[0], member("keys", w5)[0], member("keys", login("w5"))[0]]
    fault("keys", "check-every-send")
    notify("members", "keys", text="three connections")
    got = [tab.line() for tab in tabs]
    check("the room's check: three connections of two sessions of one user are checked with three keys", checks("keys") == [3] and all(isinstance(g, dict) and g.get("text") == "three connections" for g in got), (checks("keys"), got))

    # A session store that cannot be read: the connection that could not be checked receives nothing and stays open
    w6, w7 = login("w6"), login("w7")
    held, _ = member("unread", w6)
    fine, _ = member("unread", w7)
    fault("unread", "fail-checks-of:w6")
    ok, got = hears(fine, "unread", "one marker cannot be read")
    nothing, was = quiet(held, 1.5)
    check("the room's check, a marker that cannot be read: the member whose session was confirmed receives the message", ok, got)
    check("... the member whose session could not be confirmed receives nothing, and the connection stays open", nothing, was)
    held.say({"text": "said while unconfirmed"})
    nothing, was = quiet(fine, 1.5)
    check("... and a message from that member reaches no callback meanwhile", nothing, was)
    check("... the log says how many connections could not be confirmed", "could not be confirmed in the session store" in dev.said(), dev.said()[-1500:])
    fault("unread", "check-every-send")
    ok, got = hears(held, "unread", "the markers can be read again")
    check("... once the markers can be read again, the connection receives again; what was not sent meanwhile is not sent later", ok, got)
    fine.line()
    fault("unread", "fail-checks")
    notify("members", "unread", text="no marker can be read")
    nothing, was = quiet(held, 1.5)
    nothing2, was2 = quiet(fine, 0.7)
    check("the room's check, no marker can be read: no member receives, and no connection is closed", nothing and nothing2, (was, was2))
    fault("unread", "")
    ok, got = hears(held, "unread", "back to the usual")
    also = fine.line()
    check("... and without the fault both receive again", ok and isinstance(also, dict) and also.get("text") == "back to the usual", (got, also))

    # More keys than one KV operation reads (100): 51 members, each with a session and a user of their own
    crowd = [member("many", login(f"many{i}"))[0] for i in range(51)]
    fault("many", "check-every-send")
    began = time.time()
    notify("members", "many", text="to all 51")
    took = time.time() - began
    got = [client.line() for client in crowd]
    check("the room's check, 102 keys (51 sessions of 51 users): one check reads them in two operations made at once, and every member receives",
          checks("many") == [102] and all(isinstance(g, dict) and g.get("text") == "to all 51" for g in got) and took < 3, (checks("many"), took, [g for g in got if not isinstance(g, dict)][:3]))
    for client in crowd:
        client.close()

    # Attachment deserialization counts: fast path parses once per socket (1 * M for send_to_all, 1 for reply, 1 for
    # websocket_message); due path parses twice (2 * M for send_to_all, 2 for reply, 2 for websocket_message).
    bcast_clients = [member("deser-bcast", login(f"db{i}"))[0] for i in range(5)]
    fault("deser-bcast", "")
    notify("members", "deser-bcast", text="fast broadcast")
    for client in bcast_clients:
        client.line()
    fast_bcast = deserializations("deser-bcast")
    fault("deser-bcast", "check-every-send")
    notify("members", "deser-bcast", text="due broadcast")
    for client in bcast_clients:
        client.line()
    due_bcast = deserializations("deser-bcast")
    check("kept_of count, send_to_all (M=5): 1*M on fast path and 2*M on due path",
          fast_bcast == 5 and due_bcast == 10, (fast_bcast, due_bcast))
    for client in bcast_clients:
        client.close()

    dr_user = login("dr1")
    fault("deser-reply", "")
    dr_fast, _ = member("deser-reply", dr_user)
    fast_reply = deserializations("deser-reply")
    fault("deser-reply", "check-every-send")
    dr_due, _ = member("deser-reply", dr_user)
    due_reply = deserializations("deser-reply")
    check("kept_of count, Connection::reply: 1 on fast path and 2 on due path",
          fast_reply == 1 and due_reply == 2, (fast_reply, due_reply))
    dr_fast.close()
    dr_due.close()

    dm_client, _ = member("deser-msg", login("dm1"))
    fault("deser-msg", "")
    dm_client.say({"text": "count"})
    dm_fast_reply = dm_client.line()
    fast_msg_and_reply = deserializations("deser-msg")
    fault("deser-msg", "check-every-send")
    dm_client.say({"text": "count"})
    dm_due_reply = dm_client.line()
    due_msg_and_reply = deserializations("deser-msg")
    check("kept_of count, websocket_message + reply: 2 (1+1) on fast path and 4 (2+2) on due path",
          isinstance(dm_fast_reply, dict) and isinstance(dm_due_reply, dict) and fast_msg_and_reply == 2 and due_msg_and_reply == 4,
          (dm_fast_reply, dm_due_reply, fast_msg_and_reply, due_msg_and_reply))
    dm_client.close()

    # --- A logout whose markers cannot all be written ----------------------------------------------------------
    # A session the session KV shows: two markers, the one a room reads first. The first one fails: nothing changed
    m1, m2 = login("m1"), login("m2")
    one, _ = member("mark", m1)
    other, _ = member("mark", m2)
    fault("mark", "check-every-send")
    status, out, cleared = logout_with(m1, "ended-ref")
    ok, got = hears(one, "mark", "after a logout that failed at its first marker")
    check("a logout whose marker for the rooms cannot be written fails (500, the cookie is kept), and nothing has changed: the session is accepted and its connection receives",
          status == 500 and cleared is None and whoami(m1) == '"m1 (paid)"' and ok, (status, out, cleared, whoami(m1), got))
    status, out, cleared = logout_with(m1)
    closed, was = closed_with(one, 4401)
    check("... sent again, the logout ends the session and its connection is closed", status == 200 and cleared is not None and closed and whoami(m1) == '"guest"', (status, out, cleared, was, whoami(m1)))
    lines_for(other, 1.0)

    # ... the second one fails: the session is still accepted, and the rooms close its connections
    m3 = login("m3")
    half, _ = member("mark", m3)
    status, out, cleared = logout_with(m3, "ended")
    check("a logout whose logout marker cannot be written, after the marker for the rooms was, fails (500, the cookie is kept), and the session is still accepted",
          status == 500 and cleared is None and whoami(m3) == '"m3 (paid)"', (status, out, cleared, whoami(m3)))
    ok, got = hears(other, "mark", "after a logout that failed at its second marker")
    closed, was = closed_with(half, 4401)
    check("... its connection is closed by the room's check at the next send (4401), and the other member receives", closed and ok, (was, got))
    again, hello = member("mark", m3)
    check("... a new connection of the session is accepted (the Gate still accepts the session) and closed at the room's first check of it (4401)",
          again.status == 101 and isinstance(hello, tuple) and hello[:2] == ("close", 4401), (again.status, hello))
    status, out, cleared = logout_with(m3)
    check("... sent again, the logout writes both markers and ends the session", status == 200 and cleared is not None and whoami(m3) == '"guest"', (status, out, cleared, whoami(m3)))
    lines_for(other, 1.0)

    # An ID the session KV does not show: no logout marker. The record answers: that is where the end is written
    m5 = login("m5")
    seen, _ = member("mark", m5)
    forget(m5)
    ok, got = hears(seen, "mark", "the session KV does not show the session")
    check("(a session the session KV no longer shows: the Gate does not accept it, and its connection is as it was)", whoami(m5) == '"guest"' and ok, (whoami(m5), got))
    status, out, cleared = logout_with(m5, "ended-ref")
    closed, was = closed_with(seen, 4401)
    check("a logout with an ID the session KV does not show, whose record answers: it succeeds with no marker for the rooms written (it could not have been), and the record closes the connection",
          status == 200 and isinstance(out, dict) and out.get("closing") == "complete" and cleared is not None and closed, (status, out, cleared, was))
    lines_for(other, 1.0)

    # ... the record does not answer, and the marker for the rooms cannot be written: the end is written nowhere
    m4 = login("m4")
    kept, _ = member("mark", m4)
    forget(m4)
    record_fault("m4", "fail:3")
    status, out, cleared = logout_with(m4, "ended-ref")
    ok, got = hears(kept, "mark", "after a logout that wrote the end nowhere")
    check("a logout with an ID the session KV does not show, whose record did not answer and whose marker for the rooms cannot be written, fails (500, the cookie is kept): its connection still receives",
          status == 500 and cleared is None and ok, (status, out, cleared, got))
    check("... and the log says that the end is written nowhere", "written nowhere that closes a connection" in dev.said(), dev.said()[-1500:])
    lines_for(other, 1.0)
    record_fault("m4", "fail:3")
    status, out, cleared = logout_with(m4)
    check("... sent again with the record still not answering: the marker for the rooms is written, and the logout succeeds as Unrecorded with the value to go on with",
          status == 200 and isinstance(out, dict) and out.get("closing") == "unrecorded" and out.get("retry") and cleared is not None, (status, out, cleared))
    ok, got = hears(other, "mark", "after the logout that wrote the marker")
    closed, was = closed_with(kept, 4401)
    check("... and the room's check closes the connection at the next send (4401)", closed and ok, (was, got))

    # ... the key cannot be deleted. No logout marker is written for an ID the session KV does not show, so the
    # deletion is the one thing that ends such a session where it exists: without it the logout is not answered as done
    m6 = login("m6")
    forget(m6)
    status, out, cleared = logout_with(m6, "delete")
    check("a logout with an ID the session KV does not show, whose key cannot be deleted, fails (500, the cookie is kept)", status == 500 and cleared is None, (status, out, cleared))
    check("... and the log says that the logout fails because the key could not be deleted", "its key could not be deleted" in dev.said() and "so the logout fails and the cookie is kept" in dev.said(), dev.said()[-1500:])
    remember(m6)
    check("... the session, where the session KV shows it, is still accepted: answering that it had ended would have been wrong", whoami(m6) == '"m6 (paid)"', whoami(m6))
    status, to, cleared = logout_form(m6, "delete")
    check("... a session the session KV shows, whose stored session cannot be deleted: the logout succeeds, because the marker ends it (303 to the top page, the cookie deleted, the session no longer accepted)",
          status == 303 and to == "/" and cleared is not None and "Max-Age=0" in cleared and whoami(m6) == '"guest"', (status, to, cleared, whoami(m6)))
    m7 = login("m7")
    forget(m7)
    status, to, cleared = logout_form(m7, "delete")
    check("... the site's form answers a logout that fails this way with its own page: 303 to the page that says the logout could not be confirmed, and no cookie is deleted",
          status == 303 and to == "/logout-failed" and cleared is None, (status, to, cleared))
    status, out, cleared = logout_with(m7)
    remember(m7)
    check("... sent again, with the key deleted this time, the logout succeeds; and the session is not accepted where the session KV still shows it only through the record (a handshake is refused; 401)",
          status == 200 and cleared is not None and Client("/members/late/ws", headers=[f"Cookie: {m7}"]).status == 401, (status, out, cleared))

    # ... the three together: the record does not answer, the marker for the rooms is written, and then the key
    # cannot be deleted. The logout fails after it has written the marker: unconfirmed, with its side effect kept
    m8 = login("m8")
    kept, _ = member("mark", m8)
    lines_for(other, 1.0)
    forget(m8)
    record_fault("m8", "fail:3")
    status, out, cleared = logout_with(m8, "delete")
    check("a logout with an ID the session KV does not show, whose record did not answer and whose key cannot be deleted, fails (500, the cookie is kept, no state of the closing in the answer)",
          status == 500 and cleared is None and not (isinstance(out, dict) and out.get("closing")), (status, out, cleared))
    remember(m8)
    check("... the session is still accepted where the session KV shows it", whoami(m8) == '"m8 (paid)"', whoami(m8))
    ok, got = hears(other, "mark", "after a logout that failed at the deletion")
    closed, was = closed_with(kept, 4401)
    check("... and the marker for the rooms was written before the failure: the room's check closes the session's connection at the next send (4401), and the other member receives",
          closed and ok, (was, got))
    status, out, cleared = logout_with(m8)
    check("... sent again, the logout ends the session: the cookie is deleted and the session is no longer accepted",
          status == 200 and cleared is not None and whoami(m8) == '"guest"', (status, out, cleared, whoami(m8)))
    lines_for(other, 1.0)

    # --- A logout with an ID the session KV does not show, and a registration of that session ------------------
    # The session exists, and KV does not show it where the logout arrives (forget). Then KV shows it where a
    # handshake arrives (remember): a location that has not seen the logout's deletion yet
    n1 = login("n1")
    forget(n1)
    status, out, cleared = logout_with(n1)
    check("a logout with an ID the session KV does not show, of a session that never connected: it succeeds (Complete), and the record has the end",
          status == 200 and isinstance(out, dict) and out.get("closing") == "complete" and cleared is not None, (status, out, cleared))
    remember(n1)
    c = Client("/members/late/ws", headers=[f"Cookie: {n1}"])
    check("... a handshake of that session that comes after the logout, where KV still shows the session, opens no connection: the Gate accepts the session, and the record refuses the registration; 401",
          whoami(n1) == '"n1 (paid)"' and c.status == 401, (whoami(n1), c.status, c.head))
    again, hello = member("late", login("n1"))
    ok, got = hears(again, "late", "after logging in again")
    check("... and a session the member makes by logging in again connects and receives", again.status == 101 and ok, (again.status, hello, got))

    # ... the handshake and the logout overlap: the registration is made, and the logout comes before the room asks
    n2 = login("n2")
    c = Later("slow-2500-n", n2)
    time.sleep(1.0)
    forget(n2)
    status, out, cleared = logout_with(n2)
    remember(n2)
    check("overlap, a logout with an ID the session KV does not show between the registration and the room's question: Complete, and the room's question is refused (no connection opens; 401)",
          status == 200 and isinstance(out, dict) and out.get("closing") == "complete" and c.status() == 401, (status, out, c.client and c.client.head))
    # ... and while the room is accepting
    fault("slow-room", "slow-accept:2500")
    n2 = login("n2")
    c = Later("slow-room", n2)
    time.sleep(1.2)
    forget(n2)
    status, out, cleared = logout_with(n2)
    remember(n2)
    check("overlap, the same while the room is accepting: Complete, and the connection is not accepted; 401",
          status == 200 and isinstance(out, dict) and out.get("closing") == "complete" and c.status() == 401, (status, out, c.client and c.client.head))
    fault("slow-room", "")
    c = Client("/members/late/ws", headers=[f"Cookie: {n2}"])
    check("... and no later handshake of that session opens a connection either; 401", c.status == 401, (c.status, c.head))

    # A cookie the site did not issue is no session's cookie. Its MAC is checked before anything is read, so a
    # logout with it ends nothing and records nothing: 70 of them under a user's tag (more than a record keeps of
    # ends the session KV did not show) leave the record as it was, and the user's own logout of that kind is
    # recorded after them
    n0 = login("n0")
    stays, _ = member("late", n0)
    answers = [logout_with(made_up(n0, part))[0] for part in (1, 0, 4) for _ in range(70 if part == 1 else 3)]
    check("logouts with a made-up session ID, tag or MAC are answered 200 (there is no session to end)", answers == [200] * 76, answers)
    check("... a made-up cookie is a guest's, and so is the cookie of before (without a MAC)",
          whoami(made_up(n0)) == '"guest"' and whoami(made_up(n0, 4)) == '"guest"' and whoami(n0.rsplit(".", 2)[0]) == '"guest"',
          (whoami(made_up(n0)), whoami(made_up(n0, 4)), whoami(n0.rsplit(".", 2)[0])))
    c = Client("/members/late/ws", headers=[f"Cookie: {made_up(n0, 4)}"])
    check("... and its handshake is a guest's: 401", c.status == 401, (c.status, c.head))
    status, out, cleared = unseen_logout("n0")
    check("... the record kept none of them: a logout of the user's that the session KV does not show is recorded after them (200)",
          status == 200 and cleared is not None, (status, out, cleared))
    ok, got = hears(stays, "late", "after the made-up logouts")
    check("... and the user's own session is as it was: its connection receives", ok and whoami(n0) == '"n0 (paid)"', (got, whoami(n0)))

    # The site's own cookies, where the session KV does not show their sessions: a user's record keeps 64 such
    # ends, and no more
    n3 = login("n3")
    keeps, _ = member("late", n3)
    lines_for(again, 1.0)
    answers = [unseen_logout("n3")[0] for _ in range(64)]
    check("64 logouts of a user's sessions that the session KV does not show are answered 200", answers == [200] * 64, answers)
    status, out, cleared = unseen_logout("n3")
    check("the 65th is answered 429: the record keeps no more, and nothing was written for it", status == 429 and cleared is None, (status, out, cleared))
    check("... the log says why, as a warning", "keeps no more" in dev.said(), dev.said()[-1500:])
    ok, got = hears(keeps, "late", "the record is full of ends the session KV did not show")
    fresh, hello = member("late", n3)
    check("... the user's own session is untouched: its connection receives, and a new handshake of it is accepted", ok and fresh.status == 101 and whoami(n3) == '"n3 (paid)"', (got, fresh.status, whoami(n3)))
    n3b = login("n3")
    forget(n3b)
    status, out, cleared = logout_with(n3b)
    check("... a logout of the user's with an ID the session KV does not show is answered 429 then, and the cookie is kept (the end is not recorded, so it is not answered as ended)",
          status == 429 and cleared is None, (status, out, cleared))
    # The same logout from a site's form (the example of the README and the guide): what the visitor is told
    status, to, cleared = logout_form(n3b)
    check("... the site's form answers it with its own page: 303 to the page that says the logout could not be confirmed, and no cookie is deleted",
          status == 303 and to == "/logout-failed" and cleared is None, (status, to, cleared))
    remember(n3b)
    status, to, cleared = logout_form(n3b, "ended-ref")
    check("... the same for a logout whose marker cannot be written: 303 to that page, no cookie deleted, and the session is still accepted",
          status == 303 and to == "/logout-failed" and cleared is None and whoami(n3b) == '"n3 (paid)"', (status, to, cleared, whoami(n3b)))
    n3c = login("n3")
    status, to, cleared = logout_form(n3c)
    check("... and a logout that succeeds: 303 to the top page with the cookie deleted (Max-Age=0), and the session is no longer accepted",
          status == 303 and to == "/" and cleared is not None and "Max-Age=0" in cleared and whoami(n3c) == '"guest"', (status, to, cleared, whoami(n3c)))
    status, out, cleared = logout_with(n3b)
    check("... sent again once the session KV shows the session, the logout succeeds: the end of a session KV shows is always recorded",
          status == 200 and cleared is not None and whoami(n3b) == '"guest"', (status, out, cleared, whoami(n3b)))
    lines_for(keeps, 1.0)
    status, out, cleared = logout_with(n3)
    closed, was = closed_with(keeps, 4401)
    closed2, was2 = closed_with(fresh, 4401)
    check("... and the logout of the connected session closes its connections as ever (Complete)", status == 200 and isinstance(out, dict) and out.get("closing") == "complete" and closed and closed2, (status, out, was, was2))

    slow.join()
    slow2.join()
    said = dev.said()
    check("the Gate and the rooms say in the log why a connection was refused", "the record refuses it" in said and "the session can no longer be used" in said, said[-1500:])

    # What the stopped mode is started on, further down: members whose records know of a connection in a room. The
    # room "through-deaf" loses its notices, which shows in the stopped mode whether a room was told
    through = {user: login(user) for user in ("t1", "t2", "t3", "t4", "t5")}
    for user, room in (("t1", "through"), ("t2", "through"), ("t3", "through"), ("t4", "through-deaf"), ("t5", "through-deaf2")):
        _, greeting = member(room, through[user])
        check(f"before the stop: {user} is connected in {room}", greeting is not None, greeting)
    fault("through-deaf", "lose-notices")
    fault("through-deaf2", "lose-notices")
    # The stop of hermet dev closes these connections, and their rooms would tell the records that the sessions left.
    # At a deploy the connections are cut without the rooms hearing of it: the records keep the rooms
    for user in through:
        record_fault(user, "ignore-leave:1")

# The stopped mode, on the storage the default mode left: the sessions, the records and the rooms are those of before
# the stop, as they are at a deploy that stops the routes. (The connections themselves do not outlast hermet dev.)
build("stopped")
state = lambda mode: os.path.join(SITE, ".hermet", "dev", mode, "state")
shutil.rmtree(state("stopped"), ignore_errors=True)
shutil.copytree(state("default"), state("stopped"))
with Dev("stopped", fresh=False) as dev:
    check("stopped: a session of before the stop is still one", whoami(through["t1"]) == '"t1 (paid)"', whoami(through["t1"]))
    c = Client("/members/through/ws", headers=[f"Cookie: {through['t1']}"])
    check("stopped: a member's handshake is refused with 503", c.status == 503, c.head)
    # The record is reached and tells the room, which confirms: the answers are those of a mode whose routes are on
    ended = logout(through["t1"])
    check("stopped: end_with_disconnect ends the session, and the room of its connection confirms (Complete)", ended.get("closing") == "complete" and not ended.get("retry") and whoami(through["t1"]) == '"guest"', ended)
    done = revoke("t2")
    check("stopped: revoke_user_with_disconnect revokes the sessions, and the room confirms (Complete)", done.get("closing") == "complete" and whoami(through["t2"]) == '"guest"', done)
    out = disconnect("through", "t3", operation())
    check("stopped: disconnect_member reaches the record and the room (Complete), and the session stays", out.get("closing") == "complete" and whoami(through["t3"]) == '"t3 (paid)"', out)
    # A room that does not confirm: Pending with the value for a retry, as where the routes are on; and the retry
    # goes on once the room answers
    ended = logout(through["t4"])
    check("stopped: a room that loses the notice leaves the closing Pending, with the value for a retry", ended.get("closing") == "pending" and ended.get("retry"), ended)
    # The record goes on by itself in a stopped mode too: its alarm carries the notice again (the first time after 5
    # seconds), which the room's log line shows while the room still loses it
    lost = lambda: len(re.findall(r'the room "through-deaf" of route "members" answered 500 to a notice', dev.said()))
    until = time.time() + 30
    while time.time() < until and lost() < 2:
        time.sleep(0.5)
    check("stopped: the record's alarm carries the notice to the room again by itself", lost() >= 2, lost())
    fault("through-deaf", "")
    again = retry(ended.get("retry") or "")
    check("stopped: the retry goes on with the closing once the room answers (Complete)", again.get("closing") == "complete", again)
    said = dev.said()
    check("stopped: the log says why the handshake was refused", "the WebSocket routes are not on in this mode" in said, said[-1500:])
    # A session started while the routes are stopped, with no connection anywhere: nothing to close
    s1 = login("s1")
    ended = logout(s1)
    check("stopped: the end of a session that has no connection is Complete", ended.get("closing") == "complete" and whoami(s1) == '"guest"', ended)

# The routes taken out of the manifest, in a mode that keeps the two classes: the rooms can still hold connections, so
# the end of a session is told to the record as before. The room "through-deaf2" loses its notices, which is what shows
# that it was told (a session nobody was told of would be answered Complete)
build("stopped", "no-routes")
with Dev("stopped", fresh=False) as dev:
    check("no route in the manifest: a session of before is still one", whoami(through["t5"]) == '"t5 (paid)"', whoami(through["t5"]))
    c = Client("/members/through/ws", headers=[f"Cookie: {through['t5']}"])
    check("no route in the manifest: nothing answers at the route's URL (404)", c.status == 404, c.head)
    ended = logout(through["t5"])
    check("no route in the manifest: the end of a session reaches the record and the room (Pending, as the room loses the notice)", ended.get("closing") == "pending" and ended.get("retry") and whoami(through["t5"]) == '"guest"', ended)
    fault("through-deaf2", "")
    again = retry(ended.get("retry") or "")
    check("no route in the manifest: the retry goes on with the closing once the room answers (Complete)", again.get("closing") == "complete", again)

finish()
