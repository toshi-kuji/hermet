#!/usr/bin/env python3
# The revocation of a user's sessions and the record that orders it, on hermet dev (no Node.js, no Wrangler; nothing
# reaches Cloudflare):
#   python3 tests/record.py
# It builds three modes with hermet build and starts hermet dev on each, on port 8805 (HERMET names the hermet
# executable; default: hermet on PATH):
#  - default (WebSocket routes, so the Worker has the record) and record (no routes, Worker::revocation_record): the
#    record writes the user's time of revocation to the session store. Two revocations that overlap leave the later
#    time, also when the earlier one's write ends last; a write that fails or that KV refuses for its rate fails the
#    call and is done again by the record's alarm; a call again under the same operation ID keeps the first time
#  - record alone: what the Worker exports and binds, and a logout that leaves nothing for a room
#  - unsaid (no routes, no record): the call writes the marker itself, and a call again under the same operation ID
#    leaves a marker from the time in the ID on; an ID past its time or ahead of it is refused
# The faults of the record's writes come from hermet's feature test-faults (Cargo.toml).
import json, os, re, threading, time, urllib.parse
from ws import *

def post(path, body, cookie=None):
    """A POST of JSON from a page of the site. Returns the status, the answer's JSON (or its text) and the cookie it sets."""
    args = ["-X", "POST", B + path, "-D", "-", "-H", f"Origin: {B}", "-H", "content-type: application/json", "--data-binary", json.dumps(body)]
    if cookie:
        args += ["-H", f"Cookie: {cookie}"]
    head, _, text = curl(*args).partition("\r\n\r\n")
    found = re.search(r"(?im)^set-cookie:\s*([^;\r\n]*)", head)
    try:
        answer = json.loads(text)
    except ValueError:
        answer = text
    return int(head.split()[1]), answer, (found.group(1) if found else None)
def login(user):
    return post("/login", {"user": user})[2]
def whoami(cookie):
    """Who the site takes a cookie's visitor for: "guest", or the user and the member type."""
    return json.loads(curl(B + "/whoami", "-H", f"Cookie: {cookie}"))
def classes():
    return json.loads(curl(B + "/classes"))
def revoke(user, with_state=False, operation=None):
    """Revokes a user's sessions. Returns the status and the answer."""
    return post("/revoke", {"user": user, "with": with_state, **({"operation": operation} if operation else {})})[:2]
def record_fault(user, what):
    return post("/record-fault", {"user": user, "fault": what})[:2]
def operation(at_ms=None):
    """A new operation ID: Hermet's own, or a UUIDv7 of a chosen time."""
    if at_ms is None:
        return json.loads(curl(B + "/operation"))
    h = "%012x" % at_ms + "7" + os.urandom(2).hex()[:3] + "8" + os.urandom(8).hex()[:15]
    return f"{h[:8]}-{h[8:12]}-{h[12:16]}-{h[16:20]}-{h[20:]}"
def kv(mode, path):
    with open(os.path.join(SITE, ".hermet", "dev", mode, "admin.json")) as f:
        admin = json.load(f)
    return curl(f"http://127.0.0.1:{admin['port']}/kv/SESSIONS/{path}", "-H", f"x-hermet-dev-token: {admin['token']}")
def keys(mode, prefix):
    """The keys of the local session KV under a prefix (through the admin port of hermet dev)."""
    return [key["name"] for key in json.loads(kv(mode, "?prefix=" + urllib.parse.quote(prefix)))["keys"]]
def marker(mode, cookie):
    """The time of revocation the session store holds for a cookie's user (Unix milliseconds), or None."""
    tag = cookie.split("=", 1)[1].split(".")[0]
    key = f"revoked:{tag}"
    return int(kv(mode, urllib.parse.quote(key))) if key in keys(mode, key) else None
def until(what, seconds):
    """Waits until what() is true. Returns whether it became true, and after how long."""
    began = time.time()
    while time.time() - began < seconds:
        if what():
            return True, time.time() - began
        time.sleep(0.2)
    return False, seconds
class Call(threading.Thread):
    """A revocation run beside the test: its answer, and when it began and ended."""
    def __init__(self, user, **more):
        super().__init__()
        self.user, self.more = user, more
        self.start()
    def run(self):
        self.began = time.time()
        self.status, self.answer = revoke(self.user, **self.more)
        self.ended = time.time()

def with_the_record(mode, n):
    """What holds wherever the Worker has the record: with the WebSocket routes, and with the record alone."""
    u = lambda name: f"{name}-{n}"
    print(f"== {mode}: the record writes the time of revocation")
    cookie = login(u("a"))
    before = int(time.time() * 1000)
    check("a session is accepted, and no marker is there", whoami(cookie).startswith(u("a")) and marker(mode, cookie) is None, whoami(cookie))
    status, answer = revoke(u("a"))
    at = marker(mode, cookie)
    check("revoke_user answers 200, and the session store holds the time", status == 200 and at is not None and before - 5000 <= at <= int(time.time() * 1000) + 5000, (status, answer, at, before))
    check("the session is refused", whoami(cookie) == "guest", whoami(cookie))
    again = login(u("a"))
    check("a session made after it is accepted", whoami(again).startswith(u("a")), whoami(again))

    print(f"== {mode}: two revocations that overlap leave the later time")
    # The first one's write to the session store waits 2 seconds. The second revocation comes meanwhile, after a
    # session made between the two: that session is from before the second time, and after the first
    first_session = login(u("b"))
    record_fault(u("b"), "store-slow-2000:1")
    one = Call(u("b"))
    time.sleep(0.5)
    between = login(u("b"))
    time.sleep(0.3)
    two = Call(u("b"))
    one.join()
    two.join()
    check("both answer 200", (one.status, two.status) == (200, 200), (one.status, one.answer, two.status, two.answer))
    check("the second write waited for the first to end", two.began < one.ended <= two.ended + 0.05 and two.ended - two.began > 0.8, (one.began, one.ended, two.began, two.ended))
    check("the session made between the two is refused: the store holds the later time", whoami(between) == "guest" and whoami(first_session) == "guest", (whoami(between), whoami(first_session)))
    time.sleep(3)
    check("... and still is once nothing is under way", whoami(between) == "guest", whoami(between))

    print(f"== {mode}: a write to the session store that fails")
    cookie = login(u("c"))
    record_fault(u("c"), "store-fail:1")
    status, answer = revoke(u("c"))
    check("the call answers 500, and the session is still accepted", status == 500 and whoami(cookie).startswith(u("c")) and marker(mode, cookie) is None, (status, answer, whoami(cookie)))
    done, after = until(lambda: whoami(cookie) == "guest", 10)
    check("the record's alarm writes the time without another call (from 2 seconds on)", done and 1.0 < after < 8, (done, after))
    cookie = login(u("d"))
    record_fault(u("d"), "store-limit:1")
    status, answer = revoke(u("d"))
    check("refused for KV's rate: the call answers 429, and the session is still accepted", status == 429 and whoami(cookie).startswith(u("d")), (status, answer, whoami(cookie)))
    done, after = until(lambda: whoami(cookie) == "guest", 10)
    check("... and the alarm writes the time", done, (done, after))
    cookie = login(u("f"))
    record_fault(u("f"), "store-limit:5")
    statuses = [revoke(u("f"))[0] for _ in range(5)]
    done, after = until(lambda: whoami(cookie) == "guest", 15)
    check("five calls refused one after another answer 429 each, and the alarm writes 2 seconds after the last (the wait does not grow with each call)", statuses == [429] * 5 and done and after < 6, (statuses, done, after))

    print(f"== {mode}: a call again under the same operation ID keeps the first time")
    cookie = login(u("e"))
    op = operation()
    record_fault(u("e"), "store-fail:1")
    status, answer = revoke(u("e"), with_state=True, operation=op)
    check("the first call's write fails: 500", status == 500, (status, answer))
    relogin = login(u("e"))
    status, answer = revoke(u("e"), with_state=True, operation=op)
    check("the call again answers complete under the same ID", status == 200 and answer.get("closing") == "complete" and answer.get("operation") == op, (status, answer))
    check("the earlier session is refused, and the one made since is accepted", whoami(cookie) == "guest" and whoami(relogin).startswith(u("e")), (whoami(cookie), whoami(relogin)))
    first_time = marker(mode, cookie)
    status, answer = revoke(u("e"), with_state=True, operation=op)
    check("a third call writes nothing: the time in the store is the same", status == 200 and marker(mode, cookie) == first_time and whoami(relogin).startswith(u("e")), (status, answer, first_time, marker(mode, cookie)))
    # A later revocation, then the old ID again: the later time stays
    status, answer = revoke(u("e"))
    later = marker(mode, cookie)
    status2, answer2 = revoke(u("e"), with_state=True, operation=op)
    check("a call under the old ID after a later revocation leaves the later time", status == 200 and status2 == 200 and later > first_time and marker(mode, cookie) == later and whoami(relogin) == "guest", (status, status2, first_time, later, marker(mode, cookie)))

build("default")
with Dev("default") as dev:
    check("default: the Worker has the two classes", classes() == "exported", classes())
    with_the_record("default", 1)

build("record", "no-routes")
with Dev("record") as dev:
    print("== record: the record alone")
    check("the site's code has the record's class alone", classes() == "record", classes())
    check("hermet dev says so", "Record of revocations: on (RevocationRecord::Enabled)" in dev.said() and "WebSocket routes:" not in dev.said(), dev.said()[-1500:])
    with_the_record("record", 2)
    print("== record: a logout has no room to tell")
    cookie = login("f-2")
    status, answer, _ = post("/logout", {"with": True}, cookie)
    check("a logout answers complete, with nothing to go on with", status == 200 and answer.get("closing") == "complete" and not answer.get("retry"), (status, answer))
    check("the session is refused, and no marker for a room is written", whoami(cookie) == "guest" and keys("record", "ended-ref:") == [] and len(keys("record", "ended:")) == 1, (whoami(cookie), keys("record", "ended-ref:"), keys("record", "ended:")))
    cookie = login("g-2")
    status, answer = revoke("g-2", with_state=True)
    check("revoke_user_with_disconnect answers complete", status == 200 and answer.get("closing") == "complete" and whoami(cookie) == "guest", (status, answer))

build("unsaid", "no-routes")
with Dev("unsaid") as dev:
    print("== unsaid: no record")
    check("the site's code has neither class", classes() == "none", classes())
    cookie = login("a-3")
    status, answer = revoke("a-3")
    check("revoke_user writes the marker itself", status == 200 and whoami(cookie) == "guest" and marker("unsaid", cookie) is not None, (status, answer))
    cookie = login("b-3")
    op = operation()
    status, answer = revoke("b-3", with_state=True, operation=op)
    first_time = marker("unsaid", cookie)
    check("revoke_user_with_disconnect answers complete and writes the marker", status == 200 and answer.get("closing") == "complete" and answer.get("operation") == op and whoami(cookie) == "guest" and first_time is not None, (status, answer, first_time))
    relogin = login("b-3")
    status, answer = revoke("b-3", with_state=True, operation=op)
    check("a call again under the same ID leaves the marker: the session made since is accepted", status == 200 and marker("unsaid", cookie) == first_time and whoami(relogin).startswith("b-3"), (status, answer, first_time, marker("unsaid", cookie), whoami(relogin)))
    time.sleep(1.1)
    status, answer = revoke("b-3", with_state=True, operation=operation())
    check("a call under a new ID is a new revocation", status == 200 and marker("unsaid", cookie) > first_time and whoami(relogin) == "guest", (status, answer, first_time, marker("unsaid", cookie)))
    now = int(time.time() * 1000)
    cookie = login("c-3")
    status, answer = revoke("c-3", with_state=True, operation=operation(now - 25 * 3600 * 1000))
    check("an ID past its 24 hours is refused, and nothing is revoked", status == 200 and "expired" in (answer.get("error") or "") and whoami(cookie).startswith("c-3") and marker("unsaid", cookie) is None, (status, answer))
    status, answer = revoke("c-3", with_state=True, operation=operation(now + 120 * 1000))
    check("an ID more than 60 seconds ahead is refused", status == 200 and "ahead" in (answer.get("error") or "") and whoami(cookie).startswith("c-3"), (status, answer))
    # An ID made before another revocation's marker: the marker is from the ID's time on, and stays
    old = operation(now - 3600 * 1000)
    status, answer = revoke("c-3")
    at = marker("unsaid", cookie)
    time.sleep(1.1)
    relogin = login("c-3")
    status2, answer2 = revoke("c-3", with_state=True, operation=old)
    check("an ID from before a later revocation's marker leaves that marker", (status, status2) == (200, 200) and marker("unsaid", cookie) == at and whoami(relogin).startswith("c-3"), (status, status2, answer2, at, marker("unsaid", cookie)))

finish()
