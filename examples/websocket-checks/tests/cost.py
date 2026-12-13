#!/usr/bin/env python3
# What a user's record of WebSocket connections is asked and what it writes, counted on hermet dev (no Node.js, no
# Wrangler; nothing reaches Cloudflare):
#   python3 tests/cost.py
# It builds the default mode with hermet build and starts hermet dev on it, on port 8805 (HERMET names the hermet
# executable; default: hermet on PATH). For each step it prints what the record of one user did: the calls it
# answered, its writes of the record (one row), its writes of the alarm (billed as one row each), the runs of its
# alarm, and the size of the record as stored afterwards. A save whose text is what is stored writes no row; the
# last column of the table counts two rows for every save, which is what a record costs that writes itself and its
# alarm each time. The counts come from hermet's feature test-faults
# (Cargo.toml); they are the object's own, in memory, so each is read right after its step.
#  - handshakes: the alarm is written when the record is made, and not again for a connection that needs no earlier time
#  - logouts: of a session with a connection, of a session without one, and of a session the session KV does not
#    show (the first, and the same one sent again: the record is called and writes nothing)
#  - a cookie the site did not issue (a made-up ID, tag or MAC, and the value of before without a MAC): its logout
#    and its handshake reach no record, also of a user who has none yet
# The numbers in the README ("What the record costs") are the ones this prints.
import json, os, random, re, time, urllib.parse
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
def logout(cookie):
    return post("/logout", {"with": True}, cookie)[0]
def forget(cookie):
    """Deletes the stored session of a cookie and nothing else: the session KV no longer shows it."""
    return post("/forget", {}, cookie)[0]
def whoami(cookie):
    return json.loads(curl(B + "/whoami", "-H", f"Cookie: {cookie}"))
def member(room, cookie):
    """Connects to a room of the members' route with a session's cookie and reads the greeting."""
    client = Client(f"/members/{urllib.parse.quote(room)}/ws", headers=[f"Cookie: {cookie}"])
    return client, (client.line() if client.status == 101 else None)
def made_up(cookie, part):
    """A session's cookie with one part made up (0: the user tag, 1: the session ID, 3: the MAC)."""
    name, value = cookie.split("=", 1)
    parts = value.split(".")
    parts[part] = "".join(random.choice("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_") for _ in range(22))
    return name + "=" + ".".join(parts)
def counts(user):
    """What the user's record did since this was last asked, and the size of the record as stored now."""
    return json.loads(post("/record-counts", {"user": user})[1])
def keys(prefix=""):
    """The keys of the local session KV under a prefix (through the admin port of hermet dev)."""
    with open(os.path.join(SITE, ".hermet", "dev", "default", "admin.json")) as f:
        admin = json.load(f)
    listed = curl(f"http://127.0.0.1:{admin['port']}/kv/SESSIONS/?prefix=" + urllib.parse.quote(prefix), "-H", f"x-hermet-dev-token: {admin['token']}")
    return [key["name"] for key in json.loads(listed)["keys"]]

rows = []
def step(name, user, expect=None):
    """Reads the record's counts after a step, prints them, and checks the ones the step is about."""
    got = counts(user)
    rows.append((name, got))
    wrong = {key: (got[key], value) for key, value in (expect or {}).items() if got[key] != value}
    check(f"{name}: {got['calls']} calls, {got['record_writes']} writes of the record, {got['alarm_writes']} of the alarm, {got['alarm_runs']} runs of the alarm, {got['stored_bytes']} bytes stored",
          not wrong, f"(got, expected): {wrong}")
    return got

build("default")
with Dev("default") as dev:
    user = "cost-1"
    counts(user)

    # --- Handshakes ------------------------------------------------------------------------------------------------
    cookie = login(user)
    step("a login (no connection yet)", user, {"calls": 0, "record_writes": 0, "alarm_writes": 0})
    first, hello = member("one", cookie)
    check("(the first handshake opens a connection)", first.status == 101, first.status)
    step("the user's first handshake: the record is made, and its alarm is set", user, {"calls": 2, "record_writes": 2, "alarm_writes": 1})
    again = [member("one", cookie)[0] for _ in range(4)]
    check("(four more handshakes of the session, to the same room)", [c.status for c in again] == [101] * 4, [c.status for c in again])
    step("four more handshakes to the same room: no write of the alarm", user, {"calls": 8, "record_writes": 8, "alarm_writes": 0})
    others = [member(room, cookie)[0] for room in ("two", "three", "four")]
    check("(handshakes to three other rooms)", [c.status for c in others] == [101] * 3, [c.status for c in others])
    step("handshakes to three other rooms: no write of the alarm", user, {"calls": 6, "record_writes": 6, "alarm_writes": 0})
    second = login(user)
    extra, _ = member("one", second)
    step("a handshake of a second session of the user's (a session that ends later): no write of the alarm", user, {"calls": 2, "record_writes": 2, "alarm_writes": 0})

    # --- Logouts ---------------------------------------------------------------------------------------------------
    status = logout(cookie)
    # The end is saved with an alarm for the notices before a room hears of it, and saved again with the rooms'
    # confirmations, which moves the alarm on: no alarm is left to run for nothing
    step("the logout of a session with connections in four rooms: one call, and the four rooms are told from it", user, {"calls": 1, "record_writes": 2, "alarm_writes": 2})
    time.sleep(7)
    step("... and 7 seconds later: no alarm has run for a notice that was confirmed", user, {"calls": 0, "record_writes": 0, "alarm_writes": 0, "alarm_runs": 0})
    status = logout(cookie)
    step("the same logout sent again (the session KV shows its logout marker): the record is not called", user, {"calls": 0, "record_writes": 0, "alarm_writes": 0})
    idle = login(user)
    status = logout(idle)
    step("the logout of a session that opened no connection", user, {"calls": 1, "record_writes": 1, "alarm_writes": 0})

    unseen = login(user)
    forget(unseen)
    before = keys("")
    status = logout(unseen)
    kept = step("the logout of a session the session KV does not show: the record keeps its end", user, {"calls": 1, "record_writes": 1, "alarm_writes": 0})
    check("... answered 200, and it leaves no key in the session KV", status == 200 and keys("") == before, (status, sorted(set(keys("")) ^ set(before))))
    statuses = [logout(unseen) for _ in range(5)]
    repeated = step("the same logout sent five more times: five calls, and nothing is written", user, {"calls": 5, "saves": 5, "record_writes": 0, "alarm_writes": 0})
    check("... each answered 200, and the record holds one end for them", statuses == [200] * 5 and repeated["stored_bytes"] == kept["stored_bytes"], (statuses, repeated, kept))

    # --- A cookie the site did not issue -----------------------------------------------------------------------------
    extra.close()
    live = login(user)
    stays, _ = member("one", live)
    counts(user)
    before = keys("")
    forged = [made_up(live, 1) for _ in range(10)] + [made_up(live, 3) for _ in range(5)] + [live.rsplit(".", 2)[0]]
    statuses = [logout(value) for value in forged]
    check("(logouts with a made-up ID or MAC under the user's tag, and with the value of before without a MAC, are answered 200: there is no session to end)", statuses == [200] * len(forged), statuses)
    handshakes = [Client("/members/one/ws", headers=[f"Cookie: {value}"]).status for value in forged[:3] + forged[-1:]]
    check("(their handshakes are a guest's: 401)", handshakes == [401] * 4, handshakes)
    step("16 logouts and 4 handshakes with cookies the site did not issue: the user's record is not called", user, {"calls": 0, "record_writes": 0, "alarm_writes": 0})
    check("... and the session KV is as it was: nothing written, nothing deleted", keys("") == before, sorted(set(keys("")) ^ set(before)))
    # A made-up tag names a record nobody has: the logout makes none
    stranger = "cost-stranger"
    elsewhere = login(stranger)
    name, value = live.split("=", 1)
    crossed = name + "=" + ".".join([elsewhere.split("=", 1)[1].split(".")[0]] + value.split(".")[1:])
    counts(stranger)
    statuses = [logout(crossed) for _ in range(5)] + [logout(made_up(live, 0)) for _ in range(5)]
    step("10 logouts with another user's tag or a made-up tag: that user's record is not called, and none is made", stranger, {"calls": 0, "record_writes": 0, "alarm_writes": 0, "stored_bytes": 0})
    check("... each answered 200, and the user's own session is as it was", statuses == [200] * 10 and whoami(live) == f"{user} (paid)", (statuses, whoami(live)))

    print()
    print("step | calls | writes of the record | writes of the alarm | rows written | rows written when every save wrote the record and set the alarm | bytes stored")
    for name, got in rows:
        print(f"{name} | {got['calls']} | {got['record_writes']} | {got['alarm_writes']} | {got['record_writes'] + got['alarm_writes']} | {2 * got['saves']} | {got['stored_bytes']}")
    print()
finish()
