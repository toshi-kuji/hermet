#!/usr/bin/env python3
# The WebSocket routes of this test site, on hermet dev (no Node.js, no Wrangler; nothing reaches Cloudflare):
#   python3 tests/rooms.py
# It builds the default mode (the routes are on) and the stopped mode with hermet build and starts hermet dev on
# each, on port 8805 (HERMET names the hermet executable; default: hermet on PATH). The client is written here, on a
# plain socket, so that a test chooses each header of a handshake and each frame it sends:
#  - which handshakes the Gate lets through (an Origin that is the site's), and what the others are answered
#  - the rooms: who receives what, what a callback reads, the room's storage
#  - the messages that do not fit (size, binary, not JSON, not the type) and the Close code of each
#  - a handler's send to a room, and what it is refused for
#  - a mode whose routes are stopped
import base64, json, os, re, signal, socket, struct, subprocess, sys, tempfile, time, urllib.parse
PORT = 8805
HOST = f"127.0.0.1:{PORT}"
B = f"http://{HOST}"
HERMET = os.environ.get("HERMET", "hermet")
SITE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
LARGEST = 65536
ng = 0
def check(name, ok, extra=""):
    global ng
    ng += not ok
    print(("OK  " if ok else "NG  ") + name + ((" | " + str(extra)[:600]) if extra != "" and not ok else ""))
def curl(*args):
    return subprocess.run(["curl", "-s", "--noproxy", "*", *args], capture_output=True).stdout.decode("utf-8")

class Dev:
    """One run of hermet dev on the build in place: started for a mode, stopped when the block ends."""
    def __init__(self, mode):
        self.mode = mode
    def __enter__(self):
        self.log = tempfile.NamedTemporaryFile(mode="w+", suffix=".log")
        self.process = subprocess.Popen([HERMET, "dev", "--no-build", "--no-watch", "--fresh", "--mode", self.mode, "--port", str(PORT)], cwd=SITE, stdout=self.log, stderr=subprocess.STDOUT)
        end = time.time() + 180
        while time.time() < end and self.process.poll() is None:
            if re.search(r"(?m)^Ready", self.said()) and curl("-o", "/dev/null", "-w", "%{http_code}", B + "/classes") == "200":
                return self
            time.sleep(0.5)
        print("hermet dev did not start:\n" + self.said()[-3000:])
        self.__exit__()
        sys.exit(1)
    def said(self):
        self.log.seek(0)
        return self.log.read()
    def __exit__(self, *_):
        if self.process.poll() is None:
            self.process.send_signal(signal.SIGTERM)
            self.process.wait(timeout=60)
        self.log.close()

def build(mode):
    run = subprocess.run([HERMET, "build", "--mode", mode], cwd=SITE, capture_output=True)
    if run.returncode != 0:
        print(f"hermet build --mode {mode} failed:\n" + (run.stdout + run.stderr).decode("utf-8")[-3000:])
        sys.exit(1)

class Client:
    """A WebSocket client on a plain socket. `status` is the status of the handshake's answer; with 101 the socket is open."""
    def __init__(self, path, origin=B, headers=(), upgrade=True):
        self.sock = socket.create_connection(("127.0.0.1", PORT), timeout=20)
        lines = [f"GET {path} HTTP/1.1", f"Host: {HOST}"]
        if upgrade:
            lines += ["Upgrade: websocket", "Connection: Upgrade", "Sec-WebSocket-Version: 13", "Sec-WebSocket-Key: " + base64.b64encode(os.urandom(16)).decode()]
        if origin is not None:
            lines.append(f"Origin: {origin}")
        lines += list(headers)
        self.sock.sendall(("\r\n".join(lines) + "\r\n\r\n").encode("utf-8"))
        self.buffer = b""
        while b"\r\n\r\n" not in self.buffer:
            got = self.sock.recv(65536)
            if not got:
                break
            self.buffer += got
        head, _, self.buffer = self.buffer.partition(b"\r\n\r\n")
        self.head = head.decode("latin-1")
        self.status = int(self.head.split(" ", 2)[1]) if self.head else 0
        if self.status != 101:
            self.sock.close()
    def header(self, name):
        found = re.search(rf"(?im)^{re.escape(name)}:\s*(.*?)\s*$", self.head)
        return found.group(1) if found else None
    def frame(self, opcode, payload):
        mask = os.urandom(4)
        n = len(payload)
        head = bytes([0x80 | opcode]) + (bytes([0x80 | n]) if n < 126 else bytes([0x80 | 126]) + struct.pack(">H", n) if n < 65536 else bytes([0x80 | 127]) + struct.pack(">Q", n))
        self.sock.sendall(head + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(payload)))
    def say(self, value):
        """Sends a value as JSON text."""
        self.text(json.dumps(value, ensure_ascii=False))
    def text(self, text):
        self.frame(0x1, text.encode("utf-8"))
    def binary(self, payload):
        self.frame(0x2, payload)
    def take(self, n):
        while len(self.buffer) < n:
            got = self.sock.recv(1 << 20)
            if not got:
                raise EOFError
            self.buffer += got
        out, self.buffer = self.buffer[:n], self.buffer[n:]
        return out
    def read(self, wait=10.0):
        """The next message: ("text", str), ("close", code, reason), ("none",) when nothing came in time, or ("gone",)."""
        self.sock.settimeout(wait)
        parts, kind = [], None
        try:
            while True:
                first, second = self.take(2)
                opcode, n = first & 0x0F, second & 0x7F
                if n == 126:
                    n = struct.unpack(">H", self.take(2))[0]
                elif n == 127:
                    n = struct.unpack(">Q", self.take(8))[0]
                payload = self.take(n)
                if opcode == 0x8:
                    code = struct.unpack(">H", payload[:2])[0] if len(payload) >= 2 else 1005
                    # The close is answered, as a browser does
                    try:
                        self.frame(0x8, payload[:2])
                    except OSError:
                        pass
                    return ("close", code, payload[2:].decode("utf-8", "replace"))
                if opcode == 0x9:
                    self.frame(0xA, payload)
                    continue
                if opcode == 0xA:
                    continue
                kind = kind or opcode
                parts.append(payload)
                if first & 0x80:
                    data = b"".join(parts)
                    return ("text", data.decode("utf-8")) if kind == 0x1 else ("binary", data)
        except socket.timeout:
            return ("none",)
        except (EOFError, OSError):
            return ("gone",)
    def line(self, wait=10.0):
        """The next message as JSON, or the message as read() gave it when it is not text."""
        got = self.read(wait)
        return json.loads(got[1]) if got[0] == "text" else got
    def close(self, code=1000):
        try:
            self.frame(0x8, struct.pack(">H", code))
            self.read(2.0)
        except OSError:
            pass
        self.sock.close()

def enter(room, **kw):
    """Connects to a room of the route "rooms" and reads the greeting its callback sends."""
    client = Client(f"/rooms/{urllib.parse.quote(room)}/ws", **kw)
    hello = client.line() if client.status == 101 else None
    return client, hello

def notify(route, room, **what):
    """A handler's send to a room, through POST /notify. Returns what the send answered."""
    body = json.dumps({"route": route, "room": room, **what})
    out = curl("-X", "POST", B + "/notify", "-H", f"Origin: {B}", "-H", "content-type: application/json", "--data-binary", body)
    try:
        return json.loads(out)
    except ValueError:
        return out

def quiet(client, wait=0.7):
    """Whether nothing arrives at the client for a while."""
    got = client.read(wait)
    return got == ("none",), got

build("default")
with Dev("default") as dev:
    # --- The handshake -------------------------------------------------------------------------------------------
    c = Client("/rooms/a/ws")
    check("handshake: the site's Origin and no Sec-Fetch-Site (what Chromium sends) is let through", c.status == 101, c.head)
    hello = c.line()
    check("handshake: the connection's callback reads the route's ID, the room's name, the connection's ID and the route's value",
          isinstance(hello, dict) and hello.get("kind") == "hello" and hello.get("route") == "rooms" and hello.get("room") == "a" and re.fullmatch(r"[0-9a-f]{32}", hello.get("connection", "")) and hello.get("room_param") == "a", hello)
    c.close()
    for name, kw, status in [
        ("the Origin of another site", dict(origin="https://evil.example"), 403),
        ("no Origin", dict(origin=None), 403),
        ("Origin: null", dict(origin="null"), 403),
        ("the site's host under another scheme", dict(origin=f"https://{HOST}"), 403),
        ("the site's Origin with Sec-Fetch-Site: cross-site", dict(headers=["Sec-Fetch-Site: cross-site"]), 403),
        ("the site's Origin with Sec-Fetch-Site: same-site", dict(headers=["Sec-Fetch-Site: same-site"]), 403),
        ("no Origin with Sec-Fetch-Site: same-origin", dict(origin=None, headers=["Sec-Fetch-Site: same-origin"]), 403),
    ]:
        c = Client("/rooms/a/ws", **kw)
        check(f"handshake: {name} is refused with {status}", c.status == status, c.head)
    c = Client("/rooms/a/ws", headers=["Sec-Fetch-Site: same-origin"])
    check("handshake: the site's Origin with Sec-Fetch-Site: same-origin is let through", c.status == 101, c.head)
    c.close()
    c = Client("/rooms/a/ws", upgrade=False)
    check("handshake: a plain GET of the route's URL is answered 426", c.status == 426, c.head)
    c = Client("/rooms/closed/ws")
    check("handshake: a refusal of the site's function is the answer (403), and no connection opens", c.status == 403, c.head)
    c = Client("/rooms/api/ws")
    check("handshake: a GET API at a path the route's pattern matches keeps the path (200, no connection)", c.status == 200, c.head)
    c = Client("/rooms/" + "x" * 513 + "/ws")
    check("handshake: a room name over 512 bytes is answered 404", c.status == 404, c.head)
    c, hello = enter("x" * 512)
    check("handshake: a room name of 512 bytes is a room", c.status == 101 and hello.get("room") == "x" * 512, c.head)
    c.close()
    out = curl("-o", "/dev/null", "-w", "%{http_code}", "-X", "POST", B + "/rooms/a/ws", "-H", f"Origin: {B}")
    check("handshake: a POST to the route's URL is not a handshake", out in ("404", "405"), out)

    # What the room is told about the connection is what the Gate wrote: a browser that sends the same names sets nothing
    c, hello = enter("a", headers=["x-hermet-connection: forged", "Cookie: kept=forged"])
    c2 = Client("/rooms/a/ws?kept=%7B%22id%22%3A%22forged%22%2C%22params%22%3A%5B%5B%22room%22%2C%22other%22%5D%5D%7D")
    hello2 = c2.line() if c2.status == 101 else None
    check("what the room learns of a connection cannot be set by the browser (a query named as the Gate's, a header)",
          hello and hello2 and hello2.get("connection") != "forged" and hello2.get("room_param") == "a" and hello2.get("room") == "a" and hello2.get("kept") is None and hello.get("kept") is None, (hello, hello2))
    c.close(); c2.close()

    # --- Rooms ---------------------------------------------------------------------------------------------------
    a1, h1 = enter("lobby")
    a2, h2 = enter("lobby")
    b1, h3 = enter("other")
    check("rooms: each connection has an ID of its own", len({h1["connection"], h2["connection"], h3["connection"]}) == 3, (h1, h2, h3))
    a1.say({"text": "hello"})
    got1, got2 = a1.line(), a2.line()
    want = {"kind": "said", "from": h1["connection"], "text": "hello"}
    check("rooms: a message to the room reaches every connection of the room, the sender's included", got1 == want and got2 == want, (got1, got2))
    ok, got = quiet(b1)
    check("rooms: another room receives none of it", ok, got)
    a1.say({"text": "count"}); n1 = a1.line()
    a2.say({"text": "count"}); n2 = a2.line()
    b1.say({"text": "count"}); n3 = b1.line()
    check("rooms: a room's storage is the room's own (the count goes 1, 2 in one room and 1 in the other)", (n1, n2, n3) == ({"kind": "count", "count": 1}, {"kind": "count", "count": 2}, {"kind": "count", "count": 1}), (n1, n2, n3))
    ok, got = quiet(a2)
    check("rooms: an answer to the sender reaches no other connection", ok, got)
    a1.say({"text": "keys"}); keys = a1.line()
    check("rooms: the storage lists the site's keys alone, under the names the site gave", keys == {"kind": "refused", "why": "count"}, keys)
    a1.say({"text": "fail"})
    a1.say({"text": "after"})
    got = a1.line()
    check("rooms: a callback that answers an error leaves the connection open", got == {"kind": "said", "from": h1["connection"], "text": "after"}, got)
    a2.line()
    a2.close()
    got = a1.line()
    check("rooms: a connection that closes is told to the room, with its ID", got == {"kind": "left", "connection": h2["connection"]}, got)
    b1.close()

    # Room names with a ":" and in Japanese are rooms of their own
    names = ["a:b", "a", "b", "部屋", "部", "5:rooms"]
    clients = [enter(name) for name in names]
    check("room names: a name with ':' and a name in Japanese reach the callback as they were given", [h and h.get("room") for _, h in clients] == names, [h for _, h in clients])
    clients[0][0].say({"text": "to a:b"})
    clients[3][0].say({"text": "to 部屋"})
    firsts = [c.read(1.0) for c, _ in clients]
    check("room names: each is its own room (a message to 'a:b' and one to '部屋' reach those two alone)",
          [f[0] for f in firsts] == ["text", "none", "none", "text", "none", "none"] and json.loads(firsts[0][1])["text"] == "to a:b" and json.loads(firsts[3][1])["text"] == "to 部屋", firsts)
    for c, _ in clients:
        c.close()

    # Two routes with a room of the same name
    t = Client("/text/ws")
    check("two routes: the second route's handshake is let through", t.status == 101, t.head)
    l, _ = enter("lobby")
    a1.say({"text": "to rooms/lobby"})
    got_l = l.line()
    ok, got = quiet(t)
    check("two routes: a message to the room 'lobby' of one route does not reach the room 'lobby' of the other", got_l.get("text") == "to rooms/lobby" and ok, (got_l, got))
    a1.line()
    t.text('"hi"')
    got = t.read()
    check("a route whose messages are a String: it travels as a JSON string each way", got == ("text", '"you said: hi"'), got)
    t.text("hi")
    got = t.read()
    check("a route whose messages are a String: text that is not a JSON string closes the connection with 1008", got[:2] == ("close", 1008), got)
    l.close()

    # --- Messages from a browser that do not fit -------------------------------------------------------------------
    def closes(send, name, code):
        c, h = enter("fit")
        watcher, _ = enter("fit")
        send(c)
        got = c.read()
        # No callback was called: the room heard nothing but the connection closing
        heard = watcher.line(3.0)
        check(f"a message that does not fit: {name} closes the connection with {code}, and no callback of a message is called",
              got[:2] == ("close", code) and isinstance(heard, dict) and heard == {"kind": "left", "connection": h["connection"]}, (got, heard))
        watcher.close()
    def text_of(n, fill="a"):
        """{"text":"…"} of exactly n bytes of UTF-8."""
        body = n - len('{"text":""}')
        unit = len(fill.encode("utf-8"))
        return '{"text":"' + fill * (body // unit) + "a" * (body % unit) + '"}'
    closes(lambda c: c.text(text_of(LARGEST + 1)), "one byte over the largest size", 1009)
    closes(lambda c: c.text(text_of(LARGEST + 1, "あ")), "one byte over the largest size, in Japanese", 1009)
    closes(lambda c: c.text(" " * (LARGEST - 12) + '{"text":"hi"}'), "a small value with whitespace up to one byte over", 1009)
    closes(lambda c: c.binary(b'{"text":"hi"}'), "a binary message", 1003)
    closes(lambda c: c.text("hello"), "text that is not JSON", 1008)
    closes(lambda c: c.text('{"text":1}'), "JSON that is not a value of the route's type", 1008)
    closes(lambda c: c.text('"hello"'), "JSON of another type", 1008)
    for name, fill in [("in ASCII", "a"), ("in Japanese (bytes are counted, not characters)", "あ")]:
        c, h = enter("fit")
        text = text_of(LARGEST, fill)
        c.text(text)
        got = c.line()
        # The callback answers a long text with the number of bytes of the text it was given
        check(f"the largest size from a browser: a message of exactly 65,536 bytes {name} reaches the callback",
              len(text.encode("utf-8")) == LARGEST and got == {"kind": "count", "count": LARGEST - len('{"text":""}')}, str(got)[:200])
        c.close()

    # --- Messages from the room ----------------------------------------------------------------------------------
    s1, _ = enter("sizes")
    s2, _ = enter("sizes")
    s1.say({"text": "largest"})
    got1, got2 = s1.read(), s2.read()
    check("the largest size from the room: a message of exactly 65,536 bytes is sent to the room",
          got1[0] == "text" and got2[0] == "text" and len(got1[1].encode("utf-8")) == LARGEST and got1[1] == got2[1], (got1[0], len(got1[1]) if got1[0] == "text" else got1))
    s1.say({"text": "over"})
    got1 = s1.line()
    ok, got2 = quiet(s2)
    want = "the message is 65537 bytes as JSON, and a message is at most 65536 bytes"
    check("the largest size from the room: one byte over is sent to no one, and the callback is answered with the sizes",
          got1 == {"kind": "refused", "why": f"{want} / {want}"} and ok, (got1, got2))
    s1.say({"text": "still here"})
    check("the largest size from the room: the connections stay open", s1.line().get("text") == "still here" and s2.line().get("text") == "still here")

    # --- A handler sends to a room ---------------------------------------------------------------------------------
    o1, _ = enter("elsewhere")
    sent = notify("rooms", "sizes", text="from a form")
    got1, got2 = s1.line(), s2.line()
    ok, got3 = quiet(o1)
    check("a handler's send: the connections of the room receive it, and another room does not",
          sent == {"result": "sent", "actual_bytes": None, "max_bytes": None} and got1 == {"kind": "notice", "text": "from a form", "saved": 1} and got1 == got2 and ok, (sent, got1, got2, got3))
    sent = notify("rooms", "nobody-here", text="kept")
    sent2 = notify("rooms", "nobody-here", text="kept too")
    n, hello = enter("nobody-here")
    sent3 = notify("rooms", "nobody-here", text="third")
    got = n.line()
    check("a handler's send: a room with no connection succeeds, and what its callback saved is there",
          sent.get("result") == "sent" and sent2.get("result") == "sent" and got == {"kind": "notice", "text": "third", "saved": 3}, (sent, sent2, sent3, got))
    n.close()
    for name, japanese in [("in ASCII", False), ("in Japanese", True)]:
        sent = notify("rooms", "sizes", bytes=LARGEST, japanese=japanese)
        got = s1.line(); s2.read()
        # The callback passes a long text on as the number of bytes of the text it was given
        check(f"the largest size from a handler: a message of exactly 65,536 bytes {name} reaches the room's callback",
              sent.get("result") == "sent" and got == {"kind": "count", "count": LARGEST - len('{"text":""}')}, (sent, got))
        sent = notify("rooms", "sizes", bytes=LARGEST + 1, japanese=japanese)
        ok, got = quiet(s1)
        check(f"the largest size from a handler: one byte over {name} is answered with the actual size and the largest, and the room is not called",
              sent == {"result": "too large", "actual_bytes": LARGEST + 1, "max_bytes": LARGEST} and ok, (sent, got))
    sent = notify("nowhere", "sizes", text="x")
    check("a handler's send with a constant that is not registered as a route is answered with an error", sent.get("result") == "not registered", sent)
    sent = notify("text", "lobby", text="x")
    check("a handler's send to a route with no callback for handlers is answered with an error", sent.get("result") == "no callback", sent)
    sent = notify("rooms", "x" * 513, text="x")
    check("a handler's send to a room name over 512 bytes is answered with an error", sent.get("result") == "room name too long", sent)
    sent = notify("rooms", "sizes", text="fail")
    ok, got = quiet(s1)
    check("a handler's send whose callback answers an error is answered with that, and nothing is sent", sent.get("result") == "callback failed" and ok, (sent, got))
    for c in (s1, s2, o1, a1, t):
        c.close()
    # The bindings to the two classes are Hermet's: the site's code is not given them, so only Hermet calls a room
    out = curl(B + "/bindings")
    refusal = "a binding of the WebSocket routes is Hermet's and cannot be used here (a handler sends to a room with Deps::room)"
    check("the site's code is not given Hermet's bindings to the two classes", out == json.dumps([refusal, refusal], separators=(",", ":")), out)
    errors = [line for line in dev.said().splitlines() if "panicked" in line or "unreachable" in line.lower()]
    check("the Worker did not panic", errors == [], errors)

# --- A mode whose routes are stopped (WebSockets::DisabledKeepData) -----------------------------------------------------
build("stopped")
with Dev("stopped") as dev:
    c = Client("/rooms/a/ws")
    check("stopped: a handshake is refused with 503", c.status == 503, c.head)
    c = Client("/rooms/a/ws", origin="https://evil.example")
    check("stopped: a handshake from another site is still answered 403", c.status == 403, c.head)
    sent = notify("rooms", "a", text="x")
    check("stopped: a handler's send is refused", isinstance(sent, dict) and sent.get("result") == "stopped", sent)
    check("stopped: the Gate says in its log what refused the handshake", "the WebSocket routes are not on in this mode" in dev.said(), dev.said()[-1500:])

print("NG: %d" % ng if ng else "all OK")
sys.exit(1 if ng else 0)
