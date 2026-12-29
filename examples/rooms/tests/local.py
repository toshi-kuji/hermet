#!/usr/bin/env python3
# The rooms sample served by hermet dev (no Node.js, no Wrangler; nothing reaches Cloudflare):
#   hermet build && sh ../../scripts/with-hermet-dev.sh 8807 / default python3 tests/local.py
# (python3 tests/local.py [port]; default 8807). Run it on fresh local storage (--fresh, as the script above does).
# The WebSocket client is the one of examples/websocket-checks (tests/ws.py there): written on a plain socket, so
# that a test chooses each header of a handshake.
#  1. The pages: a room's page has the room's name and nothing that was said; a name the site does not allow is 404
#  2. The handshake: from a page of the site, 101; from another site, 403; a name the site does not allow, 404; a
#     plain GET of the route's URL, 426
#  3. Two visitors in the lobby and one in the garden: a word reaches the lobby, sender included, and not the garden
#  4. A message that is not one of the five words closes the connection with 1008
#  5. The form: 303 back to the room, and the bell reaches the room's visitors over their connections; a form sent
#     from another site is refused (403), and so is a room name the site does not allow (400)
#  6. A visitor who comes later is told the words the room kept and how often its bell was rung
#  7. A visitor leaves: the room is told
import os, re, subprocess, sys, time
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "websocket-checks", "tests"))
import ws
from ws import Client, check, curl, finish

ws.PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8807
ws.HOST = f"127.0.0.1:{ws.PORT}"
B = f"http://{ws.HOST}"

def enter(room, origin=B):
    """Connects to a room: the client, and the first message (what the room kept)."""
    client = Client(f"/rooms/{room}/ws", origin=origin)
    return client, (client.line() if client.status == 101 else None)
def post(room, origin=B, headers=()):
    out = curl(*headers, "-D", "-", "-o", "/dev/null", "-w", "__S__%{http_code}", "-H", "origin: " + origin, "-H", "content-type: application/x-www-form-urlencoded", "--data", "room=" + room, B + "/bell")
    head, status = out.rsplit("__S__", 1)
    return int(status), {k.lower(): v.strip() for k, v in re.findall(r"(?m)^([A-Za-z-]+): (.*)$", head)}
def status(path):
    return curl("-o", "/dev/null", "-w", "%{http_code}", B + path)

# 1. The pages
html = curl(B + "/rooms/lobby")
check("the room's page has the room's name for its Client Island", 'data-room="lobby"' in html and "<x-room" in html, html[:300])
check("... and nothing that was said: the list is empty in the page's HTML", re.search(r"<ol[^>]*data-lines[^>]*></ol>", html) is not None)
check("a room name the site does not allow: the page is 404", status("/rooms/Lobby") == "404" and status("/rooms/" + "a" * 33) == "404")

# 2. The handshake
a, before_a = enter("lobby")
check("a handshake from a page of the site: 101, and the room says what it kept (nothing yet)", a.status == 101 and before_a == {"kind": "before", "said": [], "bells": 0}, before_a)
joined_a = a.line()
check("the room is told that a visitor came, the visitor included", joined_a.get("kind") == "joined" and re.fullmatch(r"visitor [0-9a-f]{4}", joined_a.get("who", "")) is not None, joined_a)
who_a = joined_a["who"]
other = Client("/rooms/lobby/ws", origin="https://other.example")
check("a handshake from another site: 403", other.status == 403, other.head)
check("a handshake for a room name the site does not allow: 404", Client("/rooms/Lobby/ws", origin=B).status == 404)
check("a plain GET of the route's URL: 426", status("/rooms/lobby/ws") == "426", status("/rooms/lobby/ws"))

# 3. Two visitors in the lobby, one in the garden
b, _ = enter("lobby")
who_b = b.line()["who"]
check("the first visitor is told that the second came", a.line() == {"kind": "joined", "who": who_b})
g, _ = enter("garden")
g.line()
a.say({"word": "hello"})
said = {"kind": "said", "who": who_a, "word": "hello"}
check("a word reaches the room: the other visitor and the sender", b.line() == said and a.line() == said)
check("... and not the visitor of another room", g.read(0.7) == ("none",))

# 4. Not one of the five words
c, _ = enter("garden")
c.line(); g.line()
c.say({"word": "anything else"})
got = c.read()
check("a message that is not one of the words closes the connection with 1008", got[:2] == ("close", 1008), got)
left = g.line()
check("... no visitor received it; the room is told that the visitor left", left.get("kind") == "left", left)

# 5. The form
s, h = post("lobby")
check("the form: 303 back to the room's page", s == 303 and h.get("location") == "/rooms/lobby", f"{s} {h.get('location')}")
bell = {"kind": "bell", "bells": 1}
check("the bell reaches the room's visitors over their connections", a.line() == bell and b.line() == bell)
check("... and not the visitor of another room", g.read(0.7) == ("none",))
s, _ = post("lobby", origin="https://other.example")
check("the form sent from another site: 403, and no bell rings", s == 403 and a.read(0.7) == ("none",), s)
s, _ = post("Lobby")
check("the form with a room name the site does not allow: 400", s == 400, s)

# 6. A visitor who comes later
late, before = enter("lobby")
check("a visitor who comes later is told the words the room kept and its bell's count", before == {"kind": "before", "said": [{"who": who_a, "word": "hello"}], "bells": 1}, before)
who_late = late.line()["who"]
a.line(); b.line()

# 7. A visitor leaves
late.close()
gone = {"kind": "left", "who": who_late}
check("a visitor leaves: the room is told", a.line() == gone and b.line() == gone)

for client in (a, b, g):
    client.close()
# Each room has its own capacity. Wait for the departure broadcast before reconnecting.
visitors = [enter("full")[0] for _ in range(8)]
for visitor in visitors:
    visitor.line()
extra, _ = enter("full")
check("a full room returns 429", all(c.status == 101 for c in visitors) and extra.status == 429)
extra.sock.close()
elsewhere, _ = enter("elsewhere")
check("another room can still open", elsewhere.status == 101)
elsewhere.close()
visitors[0].close()
check("a place is released", visitors[-1].line()["kind"] == "left")
again, _ = enter("full")
check("a visitor can reconnect", again.status == 101)
for visitor in visitors[1:] + [again]:
    visitor.close()

# A minute boundary during the exchange starts a new count. Try a fresh room then.
for attempt in range(2):
    room = f"words-{attempt}"
    sender, _ = enter(room)
    sender_id = sender.line()["who"]
    peer, _ = enter(room)
    peer_id = peer.line()["who"]
    assert sender.line() == {"kind": "joined", "who": peer_id}
    minute = int(time.time()) // 60
    for _ in range(30):
        sender.say({"word": "hello"})
        said = {"kind": "said", "word": "hello", "who": sender_id}
        assert sender.line() == peer.line() == said
    sender.say({"word": "hello"})
    result = sender.read()
    sender.sock.close()
    if int(time.time()) // 60 == minute:
        break
    peer.close()
check("the thirty-first message closes the sender", result[:2] == ("close", 1008), result)
check("the other visitor sees the departure instead of the extra message", peer.line() == {"kind": "left", "who": sender_id})
peer.say({"word": "thanks"})
check("the other visitor can still send and receive", peer.line() == {"kind": "said", "word": "thanks", "who": peer_id})
peer.close()

# 8. Two independent per-IP counters. Invalid names reach the handler without
# opening a room. A valid name after the limit must be refused before dispatch.
for attempt in range(2):
    ip = f"cf-connecting-ip: 192.0.2.{attempt + 1}"
    minute = int(time.time()) // 60
    bells = [post("Lobby", headers=("-H", ip))[0] for _ in range(30)]
    bells.append(post("limited", headers=("-H", ip))[0])
    connections = []
    for room in ["Lobby"] * 30 + ["limited"]:
        client = Client(f"/rooms/{room}/ws", origin=B, headers=[ip])
        connections.append(client.status)
        client.sock.close()
    if int(time.time()) // 60 == minute:
        break
check("the bell form limits one IP across rooms", bells == [400] * 30 + [429], bells)
check("the handshake has its own limit across rooms", connections == [404] * 30 + [429], connections)
finish()
