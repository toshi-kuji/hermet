"""The photo wall on hermet dev (Form::upload, Issue #610): a file goes to R2 as it was sent, what is refused leaves
nothing there, and what the browser says of a file is not believed.
Usage: python3 tests/local.py <port>, in the sample's folder"""
import http.client
import json
import os
import subprocess
import sys

PORT = int(sys.argv[1])
MIB = 1024 * 1024
PNG = b"\x89PNG\r\n\x1a\n"
BOUNDARY = "----WebKitFormBoundaryAbCdEf0123456789"
failed = 0
client = 0


def check(name, got, want):
    global failed
    print(("OK  " if got == want else "NG  ") + name + ("" if got == want else f": got {got!r}, want {want!r}"))
    failed += got != want


def field(name, value):
    return f'--{BOUNDARY}\r\nContent-Disposition: form-data; name="{name}"\r\n\r\n{value}\r\n'.encode()


def file(content, name="a.png", type="image/png", field="photo"):
    return f'--{BOUNDARY}\r\nContent-Disposition: form-data; name="{field}"; filename="{name}"\r\nContent-Type: {type}\r\n\r\n'.encode() + content + b"\r\n"


END = f"--{BOUNDARY}--\r\n".encode()


def send(body, chunked=False, ip=None, **headers):
    """(status, body) of POST /. Every call is another client unless ip says who: the form has a limit per client"""
    global client
    client += 1
    sent = {"content-type": f"multipart/form-data; boundary={BOUNDARY}", "sec-fetch-site": "same-origin", "cf-connecting-ip": ip or f"192.0.2.{client}"}
    sent.update({k.replace("_", "-"): v for k, v in headers.items()})
    c = http.client.HTTPConnection("127.0.0.1", PORT, timeout=60)
    c.request("POST", "/", iter([body]) if chunked else body, sent, encode_chunked=chunked)
    r = c.getresponse()
    answer = (r.status, r.read().decode())
    c.close()
    return answer


def dev(*args):
    return subprocess.run([os.environ.get("HERMET", "hermet"), "dev", *args], capture_output=True, check=True).stdout


def rows():

    out = json.loads(dev("d1", "DB", "SELECT id, caption, type FROM photos ORDER BY rowid"))
    while isinstance(out, list) and out and "results" in out[0]:
        out = out[0]["results"]
    return out["results"] if isinstance(out, dict) else out


def objects():
    return sorted(o["key"] for o in json.loads(dev("r2", "PHOTOS", "list"))["objects"])


def get(path):
    c = http.client.HTTPConnection("127.0.0.1", PORT, timeout=60)
    c.request("GET", path)
    r = c.getresponse()
    answer = (r.status, r.getheader("content-type"), r.read())
    c.close()
    return answer


# What is stored is what was sent, whatever is in it, and as the kind its bytes say
contents = {
    "small": PNG + b"x",
    "line ends": PNG + b"\r\n--" * 5000 + f"\r\n--{BOUNDARY[:-1]}".encode() + b"\r\n",
    "ten mebibytes": PNG + os.urandom(10 * MIB - len(PNG)),
}
for caption, content in contents.items():
    check(f"{caption}: sent", send(field("caption", caption) + file(content, name="../x.html", type="text/html") + END)[0], 303)
    row = rows()[-1]
    check(f"{caption}: the row", (row["caption"], row["type"]), (caption, "image/png"))
    check(f"{caption}: the file, shown by the site", get(f"/photos/{row['id']}") == (200, "image/png", content), True)
stored = objects()
check("one object for each photo", stored, sorted(f"photos/{r['id']}" for r in rows()))


def refused(name, answer, status, says=""):
    check(name, (answer[0], says in answer[1]), (status, True))
    check(f"{name}: nothing is stored", (objects(), len(rows())), (stored, len(stored)))


# The page again, with what was typed
refused("no file chosen", send(field("caption", "kept") + file(b"", name="", type="application/octet-stream") + END), 422, "Choose a photo.")
refused("no file field", send(field("caption", "kept") + END), 422, 'value="kept"')
refused("a caption that is refused", send(field("caption", " ") + file(PNG) + END), 422, "Write a caption")
refused("another kind of file", send(field("caption", "c") + file(b"<script>") + END), 422, "PNG, JPEG or WebP")
refused("one byte over the limit", send(field("caption", "c") + file(PNG + b"x" * (10 * MIB - len(PNG) + 1)) + END), 422, "too large")
# Stored, and then the row is refused (a caption that is there already): Hermet deletes the object
refused("a later step that fails", send(field("caption", "small") + file(PNG + b"y" * MIB) + END), 500)
# The file is the last field
refused("a field after a short file", send(file(PNG) + field("caption", "c") + END), 400)
refused("a field after a long file", send(field("caption", "c") + file(PNG + b"x" * MIB) + field("more", "") + END), 400)
# The same answer when the handler refuses the form and stores nothing, wherever in the body the field is
for name, content in {"short": PNG, "long": PNG + b"x" * MIB, "too large": PNG + b"x" * (11 * MIB)}.items():
    refused(f"no caption, and a field after a {name} file", send(field("caption", "") + file(content) + field("more", "") + END), 400)
    refused(f"no caption, and a {name} file", send(field("caption", "") + file(content) + END), 422, "Write a caption")
# The rest of a file over twice the limit is not read: this client may be cut off while it sends, before it gets an answer
try:
    status = send(field("caption", "") + file(PNG + b"x" * (20 * MIB)) + field("more", "") + END)[0]
except OSError:
    status = 422
refused("a field after a file over twice the limit", (status, ""), 422)
refused("a file in another field", send(field("caption", "c") + file(PNG, field="other") + END), 400)
refused("no closing line", send(field("caption", "c") + file(PNG + b"x" * MIB)), 400)
# The limit of the fields, one byte under and over it, with a file and without one
frame = len(field("caption", ""))
for name, rest, counted in [("a file", file(PNG) + END, len(file(b"")) - 2), ("no file field", END, len(END) - 2)]:
    room = 64 * 1024 - frame - counted
    refused(f"fields of 64 KiB, and {name}", send(field("caption", "c" * room) + rest), 422, "Write a caption")
    for more in (1, 60_000):
        refused(f"fields {more} over 64 KiB, and {name}", send(field("caption", "c" * (room + more)) + rest), 413)
# Refused before the body is read
photo = field("caption", "c") + file(PNG) + END
refused("from another site", send(photo, sec_fetch_site="cross-site"), 403)
refused("a form without enctype", send(b"caption=c&photo=a.png", content_type="application/x-www-form-urlencoded"), 415)
refused("no boundary", send(photo, content_type="multipart/form-data"), 400)
refused("no Content-Length", send(photo, chunked=True), 411)
for _ in range(10):
    send(field("caption", "") + END, ip="198.51.100.1")
refused("past the limit of a client", send(photo, ip="198.51.100.1"), 429)

print("all passed" if failed == 0 else f"{failed} failed")
sys.exit(failed != 0)
