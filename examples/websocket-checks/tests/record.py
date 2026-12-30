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
#  - both: a revocation from a Gate of the version before, whose own write of the marker arrives after a later
#    revocation's: the record writes the latest time once more 5 seconds later
#  - default: a record that answers as a version built without the rooms (a test fault), beside the Gate and the
#    rooms of the version that has them: it takes no registration of a connection, and the handshake answers 503
#  - record, started on the storage the default mode left (the rooms deleted, the record kept): a revocation that
#    was pending for a room answers complete, and the record tries no room
#  - unsaid (no routes, no record): the call writes the marker itself, and a call again under the same operation ID
#    leaves a marker from the time in the ID on; an ID past its 24 hours, or ahead of the clock at all, is refused
# The faults of the record's writes come from hermet's feature test-faults (Cargo.toml).
import json, os, re, shutil, threading, time, urllib.parse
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
def revoke(user, with_state=False, operation=None, as_before=None):
    """Revokes a user's sessions. Returns the status and the answer. `as_before`: as a Gate of 0.11.0 does, which
    writes the marker itself, so many milliseconds after the record answered."""
    return post("/revoke", {"user": user, "with": with_state, **({"operation": operation} if operation else {}), **({"as_before_after_ms": as_before} if as_before is not None else {})})[:2]
def member(room, cookie):
    """Connects to a room of the members' route with a session's cookie and reads the greeting."""
    client = Client(f"/members/{urllib.parse.quote(room)}/ws", headers=[f"Cookie: {cookie}"])
    return client, (client.line() if client.status == 101 else None)
def closed_with(client, code, wait=10.0):
    """Whether the next thing the client receives is a Close of this code."""
    got = client.read(wait)
    return got[:2] == ("close", code), got
def fault(room, what):
    return post("/fault", {"room": room, "fault": what})[:2]
def state(mode):
    return os.path.join(SITE, ".hermet", "dev", mode, "state")
def record_fault(user, what):
    return post("/record-fault", {"user": user, "fault": what})[:2]
def operation(at_ms=None):
    """A new operation ID: Hermet's own, or a UUIDv7 of a chosen time."""
    if at_ms is None:
        return json.loads(curl(B + "/operation"))
    h = "%012x" % at_ms + "7" + os.urandom(2).hex()[:3] + "8" + os.urandom(8).hex()[:15]
    return f"{h[:8]}-{h[8:12]}-{h[12:16]}-{h[16:20]}-{h[20:]}"
def keys(mode, prefix):
    """The keys of the local session KV under a prefix (through the admin port of hermet dev)."""
    return [key["name"] for key in json.loads(session_kv(mode, "?prefix=" + urllib.parse.quote(prefix)))["keys"]]
def marker(mode, cookie):
    """The time of revocation the session store holds for a cookie's user (Unix milliseconds), or None."""
    tag = cookie.split("=", 1)[1].split(".")[0]
    key = f"revoked:{tag}"
    return int(session_kv(mode, urllib.parse.quote(key))) if key in keys(mode, key) else None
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
    status, answer = revoke(u("i"), with_state=True, operation=operation(int(time.time() * 1000) + 30 * 1000))
    check("an operation ID 30 seconds ahead is taken: the record keeps the operation and its time", status == 200 and answer.get("closing") == "complete", (status, answer))

    print(f"== {mode}: a Gate of the version before, which writes the marker itself (two versions during a deploy)")
    # That Gate's own write reaches the store 1.5 seconds after the record answered it. A revocation from a Gate
    # of this version comes meanwhile, and the record writes its time
    first_session = login(u("h"))
    old = Call(u("h"), as_before=1500)
    time.sleep(0.5)
    between = login(u("h"))
    time.sleep(0.3)
    status, answer = revoke(u("h"))
    check("this version's revocation answers 200, and the session made between the two is refused", status == 200 and whoami(between) == "guest", (status, answer, whoami(between)))
    old.join()
    check("the earlier Gate's write arrives after it: the store holds the earlier time, and that session is accepted again", old.status == 200 and whoami(between).startswith(u("h")) and whoami(first_session) == "guest", (old.status, old.answer, whoami(between), whoami(first_session)))
    done, after = until(lambda: whoami(between) == "guest", 12)
    check("the record writes the latest time once more, 5 seconds after the earlier Gate's revocation, though the store took the record's own write meanwhile", done and 1.5 < after < 6, (done, after))

build("default")
with Dev("default") as dev:
    check("default: the Worker has the two classes", classes() == "exported", classes())
    with_the_record("default", 1)
    print("== default: a slow KV write does not delay closing an active room connection")
    slow_cookie = login("slow-kv-room")
    slow_client, _ = member("slow-room", slow_cookie)
    check("connected to room before revocation", slow_client.status == 101, slow_client.status)
    record_fault("slow-kv-room", "store-slow-2000:1")
    began = time.time()
    slow_call = Call("slow-kv-room", with_state=True)
    closed, got = closed_with(slow_client, 4401, wait=1.5)
    closed_after = time.time() - began
    slow_call.join()
    call_after = slow_call.ended - began
    check(
        "the room connection closes (4401) before the 2 s KV write finishes",
        closed and closed_after < 1.5 and slow_call.status == 200 and slow_call.answer.get("closing") == "complete" and call_after >= 1.8,
        (closed, got, round(closed_after, 3), slow_call.status, slow_call.answer, round(call_after, 3)),
    )
    print("== default: a record of a version built without the rooms, beside rooms that run (a deploy that adds WebSocket routes to a site that had the record alone)")
    # The user's record answers as the earlier version's, which has the record's class alone; the Gate and the rooms
    # are the later version's
    record_fault("n-1", "without-rooms:1")
    early = login("n-1")
    client, greeting = member("added", early)
    check("that record takes no registration: the handshake is refused (503), and no connection opens", client.status == 503, (client.status, greeting))
    status, answer = revoke("n-1", with_state=True)
    left_open = client.status == 101 and client.read(3.0)[0] == "none"
    check("its revocation answers complete with no connection left open", status == 200 and answer.get("closing") == "complete" and not left_open and whoami(early) == "guest", (status, answer, "a connection stays open" if left_open else "none open"))
    # The object then runs the later version
    record_fault("n-1", "without-rooms:0")
    later = login("n-1")
    client, greeting = member("added", later)
    status, answer = revoke("n-1", with_state=True)
    closed, got = closed_with(client, 4401) if client.status == 101 else (False, client.status)
    check("the record of the later version registers the connection, and the revocation closes it (4401) and answers complete", closed and status == 200 and answer.get("closing") == "complete", (got, status, answer))

    print("== default: what the record keeps of rooms, for the mode that keeps the record without them")
    kept = login("k-1")
    member("left", kept)
    fault("left", "lose-notices")
    kept_operation = operation()
    status, answer = revoke("k-1", with_state=True, operation=kept_operation)
    kept_time = marker("default", kept)
    check("a revocation whose room loses the record's notice is pending", status == 200 and answer.get("closing") == "pending" and kept_time is not None, (status, answer, kept_time))
    joined = login("m-1")
    check("a second user's session is in a room, with nothing to confirm", member("other", joined)[0].status == 101)

# The rooms deleted and the record kept (WebSockets::DeleteData with RevocationRecord::Enabled, at a deploy): the mode
# with the record alone is started on the storage the default mode left
build("record", "no-routes")
shutil.rmtree(state("record"), ignore_errors=True)
shutil.copytree(state("default"), state("record"))
with Dev("record", fresh=False) as dev:
    print("== record, on the storage of the mode with the routes: the rooms are gone, and the record stays")
    check("the site's code has the record's class alone", classes() == "record", classes())
    status, answer = revoke("k-1", with_state=True, operation=kept_operation)
    check("the revocation that was pending answers complete under its ID, with its time kept", status == 200 and answer.get("closing") == "complete" and marker("record", kept) == kept_time, (status, answer, kept_time, marker("record", kept)))
    status, answer = revoke("m-1", with_state=True)
    check("a revocation of the user whose session was in a room answers complete, and the session is refused", status == 200 and answer.get("closing") == "complete" and whoami(joined) == "guest", (status, answer, whoami(joined)))
    time.sleep(7)
    check("the record tries no room: nothing in the log of a room that could not be told", "could not be told" not in dev.said() and "WebSocket record:" not in dev.said(), dev.said()[-1500:])

with Dev("record") as dev:
    print("== record: the record alone")
    check("the site's code has the record's class alone", classes() == "record", classes())
    check("hermet dev says so", "Record of revocations: on (RevocationRecord::Enabled)" in dev.said() and "WebSocket routes:" not in dev.said(), dev.said()[-1500:])
    with_the_record("record", 2)
    print("== record: a logout has no room to tell")
    cookie = login("f-2")
    status, answer, _ = post("/logout", {"with": True}, cookie)
    check("a logout answers complete, with nothing to go on with", status == 200 and answer.get("closing") == "complete" and not answer.get("retry"), (status, answer))
    check("the session is refused and the room marker is available across deployments", whoami(cookie) == "guest" and len(keys("record", "ended-ref:")) == 1 and len(keys("record", "ended:")) == 1, (whoami(cookie), keys("record", "ended-ref:"), keys("record", "ended:")))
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
    # Nothing keeps the operation here. A call writes the time it is made at, and a call again leaves a marker from
    # the ID's time on: with an ID ahead of the first call, that call's marker would be before the ID's time, and the
    # call again would write a new one, ending a session started between the two
    for seconds in (30, 120):
        status, answer = revoke("c-3", with_state=True, operation=operation(now + seconds * 1000))
        check(f"an ID {seconds} seconds ahead is refused, and nothing is revoked", status == 200 and "ahead" in (answer.get("error") or "") and whoami(cookie).startswith("c-3") and marker("unsaid", cookie) is None, (status, answer, marker("unsaid", cookie)))
    # An ID made before another revocation's marker: the marker is from the ID's time on, and stays
    old = operation(now - 3600 * 1000)
    status, answer = revoke("c-3")
    at = marker("unsaid", cookie)
    time.sleep(1.1)
    relogin = login("c-3")
    status2, answer2 = revoke("c-3", with_state=True, operation=old)
    check("an ID from before a later revocation's marker leaves that marker", (status, status2) == (200, 200) and marker("unsaid", cookie) == at and whoami(relogin).startswith("c-3"), (status, status2, answer2, at, marker("unsaid", cookie)))

finish()
