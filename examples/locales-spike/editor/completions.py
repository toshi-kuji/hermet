#!/usr/bin/env python3
"""Asks rust-analyzer what it offers at a few places of this site (EXPERIMENT, #302): the completion after `ctx.`,
`Lang::` and so on, as an editor shows it. Run from the repository's root: python3 examples/locales-spike/editor/completions.py
Each probe adds one line to a file in memory only (the files on disk are not changed)."""
import json, os, subprocess, sys, threading, queue, time

ROOT = os.getcwd()
SITE = os.path.join(ROOT, "examples/locales-spike")

# (title, file, the line after which the probe is added, the probe: completion is asked at its end)
PROBES = [
    ("_ctx. in a load that takes context::BundledPage (no language)", "src/pages/status.rs", "pub async fn plain(_ctx: context::BundledPage) -> Result<StatusView> {", "    _ctx."),
    ("ctx. in a load that takes context::BundledPage<Lang>", "src/pages/home.rs", "    let lang = ctx.locale();", "    ctx."),
    ("ctx. in a load that takes context::Page<Lang>", "src/pages/article.rs", "    let lang = ctx.locale();", "    ctx."),
    ("ctx. in a load that takes context::MemberPage<Lang>", "src/pages/account.rs", "    let lang = ctx.locale();", "    ctx."),
    ("ctx. in a Server Island that takes context::ServerIsland<Lang>", "src/pages/home.rs", "    let who = if ctx.session().is_some() { \"member\" } else { \"guest\" };", "    ctx."),
    ("ctx. in a Server Island that takes context::ServerIsland<context::WithQuery<Lang>>", "src/pages/home.rs", "    let Some(sort) = ctx.query().get(\"sort\") else { return Ok(None) };", "    ctx."),
    ("Lang::", "src/pages/home.rs", "    let lang = ctx.locale();", "    Lang::"),
    ("lang. (a value of Lang)", "src/pages/home.rs", "    let lang = ctx.locale();", "    lang."),
    ("context::", "src/pages/home.rs", "    let lang = ctx.locale();", "    context::"),
    ("App::new(…).locales::<Lang>(). in the manifest", "src/manifest.rs", "    crate::cases::reach();", "    App::new(hermet::generated!()).locales::<Lang>()."),
    ("Page::at(\"/\", pages::home::load). in the manifest", "src/manifest.rs", "    crate::cases::reach();", "    Page::at(\"/\", pages::home::load)."),
    ("ctx.lo (typing the start of locale) on context::BundledPage (no language)", "src/pages/status.rs", "pub async fn plain(_ctx: context::BundledPage) -> Result<StatusView> {", "    _ctx.lo"),
]

proc = subprocess.Popen(["rust-analyzer"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, cwd=ROOT)
inbox = queue.Queue()

def reader():
    while True:
        headers = {}
        while True:
            line = proc.stdout.readline()
            if not line:
                return
            line = line.decode().strip()
            if not line:
                break
            k, v = line.split(":", 1)
            headers[k.lower()] = v.strip()
        body = proc.stdout.read(int(headers["content-length"]))
        inbox.put(json.loads(body))

threading.Thread(target=reader, daemon=True).start()
next_id = [0]

def send(msg):
    data = json.dumps(msg).encode()
    proc.stdin.write(b"Content-Length: %d\r\n\r\n" % len(data) + data)
    proc.stdin.flush()

def notify(method, params):
    send({"jsonrpc": "2.0", "method": method, "params": params})

state = {"quiescent": False}

def handle(msg):
    # Requests from the server (configuration, progress tokens): answered with nothing
    if "id" in msg and "method" in msg:
        result = [None] * len(msg["params"].get("items", [])) if msg["method"] == "workspace/configuration" else None
        send({"jsonrpc": "2.0", "id": msg["id"], "result": result})
    elif msg.get("method") == "experimental/serverStatus":
        state["quiescent"] = bool(msg["params"].get("quiescent")) and msg["params"].get("health") != "error"
        if msg["params"].get("message"):
            print("server status:", msg["params"]["health"], msg["params"]["message"][:3000], file=sys.stderr)

def request(method, params, timeout=600):
    next_id[0] += 1
    rid = next_id[0]
    send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params})
    end = time.time() + timeout
    while time.time() < end:
        try:
            msg = inbox.get(timeout=1)
        except queue.Empty:
            continue
        if msg.get("id") == rid and "method" not in msg:
            return msg.get("result")
        handle(msg)
    raise TimeoutError(method)

def uri(path):
    return "file://" + path

request("initialize", {
    "processId": os.getpid(),
    "rootUri": uri(ROOT),
    "capabilities": {"experimental": {"serverStatusNotification": True}, "textDocument": {"completion": {"completionItem": {"snippetSupport": False}}}},
    "initializationOptions": {"linkedProjects": [os.path.join(SITE, "Cargo.toml")], "cargo": {"buildScripts": {"enable": True}, "targetDir": True, "sysrootSrc": os.path.join(subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True).stdout.strip(), "lib/rustlib/src/rust/library")}, "procMacro": {"enable": True}, "checkOnSave": False, "cachePriming": {"enable": False}},
})
notify("initialized", {})

end = time.time() + 1500
while not state["quiescent"] and time.time() < end:
    try:
        handle(inbox.get(timeout=1))
    except queue.Empty:
        pass
print("ready" if state["quiescent"] else "NOT READY", file=sys.stderr)
# The status can turn quiet once before the build scripts and the proc macros are loaded: wait for it to stay quiet
quiet_since = time.time()
while time.time() - quiet_since < 20:
    try:
        handle(inbox.get(timeout=1))
        if not state["quiescent"]:
            quiet_since = time.time()
    except queue.Empty:
        pass

# rust-analyzer does not always manage to read the standard library when it starts (seen in this container: its own
# call of `cargo metadata` for the library fails on some starts). Without it, it knows no `Option`, and it offers
# methods without reading their bounds. This says which start it was: exit code 3 asks for another start
def library_read():
    path = os.path.join(SITE, "src/lang.rs")
    text = open(path).read() + "\nfn probe(v: Option<u8>) {\n    v.\n}\n"
    line = text.split("\n").index("    v.")
    notify("textDocument/didOpen", {"textDocument": {"uri": uri(path), "languageId": "rust", "version": 1, "text": text}})
    labels = []
    for attempt in range(6):
        result = request("textDocument/completion", {"textDocument": {"uri": uri(path)}, "position": {"line": line, "character": 6}})
        items = result["items"] if isinstance(result, dict) else (result or [])
        labels = [i["label"] for i in items]
        if any(l.startswith("is_some") for l in labels):
            break
        time.sleep(10)
    notify("textDocument/didClose", {"textDocument": {"uri": uri(path)}})
    return any(l.startswith("is_some") for l in labels)

if not library_read():
    print("the standard library was not read on this start", file=sys.stderr)
    proc.kill()
    sys.exit(3)

KINDS = {2: "method", 3: "function", 4: "constructor", 5: "field", 6: "variable", 7: "struct", 8: "trait", 9: "module", 13: "enum", 14: "keyword", 15: "snippet", 20: "variant", 21: "const", 22: "struct", 25: "type parameter"}
opened = {}
for title, rel, after, probe in PROBES:
    if os.environ.get("ONLY") and os.environ["ONLY"] not in title:
        continue
    path = os.path.join(SITE, rel)
    lines = open(path).read().split("\n")
    at = lines.index(after) + 1
    text = "\n".join(lines[:at] + [probe] + lines[at:])
    if rel in opened:
        opened[rel] += 1
        notify("textDocument/didChange", {"textDocument": {"uri": uri(path), "version": opened[rel]}, "contentChanges": [{"text": text}]})
    else:
        opened[rel] = 1
        notify("textDocument/didOpen", {"textDocument": {"uri": uri(path), "languageId": "rust", "version": 1, "text": text}})
    # rust-analyzer answers before it has read every crate, and such an answer lists methods without reading their
    # bounds. So each place is asked until the answer has no type it does not know ({unknown}) and is the same three
    # times in a row, 10 seconds apart
    same, before = 0, None
    for attempt in range(int(os.environ.get("TRIES", "60"))):
        result = request("textDocument/completion", {"textDocument": {"uri": uri(path)}, "position": {"line": at, "character": len(probe)}})
        items = result["items"] if isinstance(result, dict) else (result or [])
        now = sorted(i["label"] for i in items)
        same = same + 1 if (items and now == before and "{unknown}" not in json.dumps(items)) else 0
        before = now
        print(f"{title}: {len(items)} candidates, the same {same} time(s)", file=sys.stderr)
        if same >= 2:
            break
        end = time.time() + 10
        while time.time() < end:
            try:
                handle(inbox.get(timeout=1))
            except queue.Empty:
                pass
    print(f"## {title}\n")
    shown = [i for i in items if i.get("kind") not in (14, 15)]
    # What the type itself has first; the methods of traits every type has (clone, into, …) are left out of the record
    for item in sorted(shown, key=lambda i: i.get("sortText", i["label"])):
        detail = item.get("detail") or (item.get("labelDetails") or {}).get("detail") or ""
        label = item["label"]
        if "(as " in label or "(use " in label:
            continue
        print(f"- `{label}` ({KINDS.get(item.get('kind'), item.get('kind'))}) {detail}")
    print()
request("shutdown", None, timeout=20)
notify("exit", None)
