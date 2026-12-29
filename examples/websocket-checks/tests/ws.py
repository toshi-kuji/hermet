# What the tests of this site share (tests/rooms.py, tests/members.py): hermet build and hermet dev on port 8805, and
# a WebSocket client written on a plain socket, so that a test chooses each header of a handshake and each frame it
# sends. HERMET names the hermet executable (default: hermet on PATH).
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

def session_kv(mode, path):
    """Read the local session KV over the management connection for this run."""
    import http.client, ssl
    with open(os.path.join(SITE, ".hermet", "dev", mode, "admin.json")) as f:
        admin = json.load(f)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.load_verify_locations(cadata=admin["certificate"])
    conn = http.client.HTTPSConnection("127.0.0.1", admin["port"], context=context, timeout=5)
    try:
        conn.request("GET", "/kv/SESSIONS/" + path, headers={"x-hermet-dev-token": admin["token"]})
        response = conn.getresponse()
        if response.status != 200:
            raise RuntimeError(f"session KV returned HTTP {response.status}")
        return response.read().decode()
    finally:
        conn.close()

class Dev:
    """One run of hermet dev on the build in place: started for a mode, stopped when the block ends."""
    def __init__(self, mode, fresh=True):
        # fresh=False: on the local storage that is in place for the mode (`.hermet/dev/<mode>/state`)
        self.mode, self.fresh = mode, fresh
    def __enter__(self):
        self.log = tempfile.NamedTemporaryFile(mode="w+", suffix=".log")
        self.process = subprocess.Popen([HERMET, "dev", "--no-build", "--no-watch", *(["--fresh"] if self.fresh else []), "--mode", self.mode, "--port", str(PORT)], cwd=SITE, stdout=self.log, stderr=subprocess.STDOUT)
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
        # The connections a test left open are closed first, so that the server has nothing to wait for
        for sock in Client.opened:
            try:
                sock.close()
            except OSError:
                pass
        Client.opened.clear()
        if self.process.poll() is None:
            self.process.send_signal(signal.SIGTERM)
            self.process.wait(timeout=60)
        self.log.close()

def build(mode, shape=None):
    """One hermet build of the mode. `shape`: the code in another shape (WEBSOCKET_CHECKS; src/lib.rs has the words)."""
    env = dict(os.environ)
    env.pop("WEBSOCKET_CHECKS", None)
    if shape:
        env["WEBSOCKET_CHECKS"] = shape
    run = subprocess.run([HERMET, "build", "--mode", mode], cwd=SITE, capture_output=True, env=env)
    if run.returncode != 0:
        print(f"hermet build --mode {mode} failed:\n" + (run.stdout + run.stderr).decode("utf-8")[-3000:])
        sys.exit(1)

class Client:
    """A WebSocket client on a plain socket. `status` is the status of the handshake's answer; with 101 the socket is open."""
    opened = []
    def __init__(self, path, origin=B, headers=(), upgrade=True, timeout=20):
        self.sock = socket.create_connection(("127.0.0.1", PORT), timeout=timeout)
        Client.opened.append(self.sock)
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
    def read(self, wait=10.0, *, answer_close=True):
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
                    # Normally answer as a browser does. A test can hold the handshake open.
                    if answer_close:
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

def finish():
    """Says how the checks went, and ends the test with it."""
    print("NG: %d" % ng if ng else "all OK")
    sys.exit(1 if ng else 0)
