"""The three APIs of this sample on hermet dev (ProgramApi, Issue #609): who is let in, what a browser gets, what each
route declares (request headers, status codes, body limit), and what the site's code cannot answer.
Usage: python3 tests/local.py <port>, with STATUS_TOKEN=status-new and STATUS_TOKEN_OLD=status-old in .dev.vars"""
import http.client
import json
import sys

PORT = int(sys.argv[1])
ANN, BEN = "key-of-ann-0123456789abcdef", "key-of-ben-0123456789abcdef"
failed = 0


def check(name, got, want):
    global failed
    print(("OK  " if got == want else "NG  ") + name + ("" if got == want else f": got {got!r}, want {want!r}"))
    failed += got != want


def call(path, body=b"{}", method="POST", token=None, chunked=False, **headers):
    """(status, headers in lower case, body). A keyword content_type is the header content-type"""
    sent = {"content-type": "application/json"}
    if token is not None:
        sent["authorization"] = f"Bearer {token}"
    sent.update({k.replace("_", "-"): v for k, v in headers.items()})
    data = body if isinstance(body, bytes) else json.dumps(body).encode()
    c = http.client.HTTPConnection("127.0.0.1", PORT, timeout=30)
    c.request(method, path, iter([data[i:i + 65536] for i in range(0, len(data), 65536)]) if chunked else data, {k: v for k, v in sent.items() if v is not None}, encode_chunked=chunked)
    r = c.getresponse()
    answer = (r.status, {k.lower(): v for k, v in r.getheaders()}, r.read())
    c.close()
    return answer


def bare(name, answer, status, **headers):
    """A refusal: the status code, nothing in the body, not cached, and these headers"""
    code, got, body = answer
    check(name, (code, body, got.get("cache-control"), got.get("content-type")), (status, b"", "no-store", None))
    for k, v in headers.items():
        check(f"{name}: {k}", got.get(k.replace("_", "-")), v)


# Who is let in
bare("no token", call("/api/jobs"), 401, www_authenticate='Bearer realm="api"')
bare("a token no customer has", call("/api/jobs", token="wrong"), 401, www_authenticate='Bearer realm="api", error="invalid_token"')
bare("another scheme", call("/api/jobs", authorization="Basic YTpi"), 401)
bare("no token, where the token is a secret", call("/api/status"), 401)
bare("a wrong token, where the token is a secret", call("/api/status", token="status-ne"), 401)
bare("a customer's key at another route", call("/api/status", token=ANN), 401)
bare("who may call is decided before the type and the size", call("/api/jobs", b"x" * 300_000, content_type="text/plain"), 401)

# A browser
for name, headers in [("a page of another site", {"sec_fetch_site": "cross-site", "origin": "https://other.example"}), ("a page of this site", {"sec_fetch_site": "same-origin"}),
                      ("another Origin alone", {"origin": "https://other.example"}), ("Origin: null", {"origin": "null"})]:
    bare(f"{name}, with a right token", call("/api/jobs", token=ANN, **headers), 403, access_control_allow_origin=None)
    bare(f"{name}, where anyone may call", call("/mcp", **headers), 403)
status, headers, _ = call("/api/jobs", b"", "OPTIONS", origin="https://other.example", access_control_request_method="POST")
check("a preflight is not answered", (status, headers.get("access-control-allow-origin")), (405, None))

# The method, the type, the size
bare("PUT", call("/api/jobs", method="PUT", token=ANN), 405, allow="POST")
status, headers, _ = call("/api/jobs", None or b"", "GET", token=ANN)
check("GET", (status, headers.get("allow")), (405, "POST"))
bare("a type that is not JSON", call("/api/jobs", token=ANN, content_type="text/plain"), 415)
bare("no type", call("/api/jobs", token=ANN, content_type=None), 415)


def job(size):
    return b'{"text":"' + b"x" * (size - 11) + b'"}'


KIB = 1024
check("a body of the declared limit", call("/api/jobs", job(256 * KIB), token=ANN, idempotency_key="big")[0], 202)
bare("a body over the declared limit", call("/api/jobs", job(256 * KIB + 1), token=ANN, idempotency_key="over"), 413)
bare("the same, without Content-Length", call("/api/jobs", job(256 * KIB + 1), token=ANN, chunked=True, idempotency_key="over"), 413)
check("64 KiB where none is declared", call("/mcp", b'"' + b"x" * (64 * KIB - 2) + b'"')[0], 400)
bare("over 64 KiB where none is declared", call("/mcp", b'"' + b"x" * (64 * KIB - 1) + b'"'), 413)

# A JSON API: 202 without a body, and errors as JSON
bare("a job", call("/api/jobs", {"text": "one"}, token=ANN, idempotency_key="k1"), 202, x_content_type_options="nosniff", set_cookie=None)
bare("the same job again", call("/api/jobs", {"text": "one"}, token=ANN, Idempotency_Key="k1"), 202)
status, headers, body = call("/api/jobs", {"text": "two"}, token=ANN, idempotency_key="k1")
check("another job under the same key", (status, headers["content-type"], headers["cache-control"], json.loads(body)["error"]["code"]), (409, "application/json", "no-store", "key_used"))
bare("the caller is who the token says", call("/api/jobs", {"text": "two"}, token=BEN, idempotency_key="k1"), 202)
check("without the header", json.loads(call("/api/jobs", {"text": "one"}, token=ANN)[2])["error"]["code"], "no_idempotency_key")
check("a body that is not a job", json.loads(call("/api/jobs", b"{", token=ANN, idempotency_key="k2")[2])["error"]["code"], "not_a_job")

# One token in a secret, the old one beside it, and a count per token: three calls a minute
status, _, body = call("/api/status", token="status-new")
check("the token of the secret", (status, json.loads(body)), (200, {"jobs": 3}))
check("the scheme in lower case", call("/api/status", authorization="bearer status-new")[0], 200)
check("a third call", call("/api/status", token="status-new")[0], 200)
bare("past the limit", call("/api/status", token="status-new"), 429)
check("the old token, which is another client", call("/api/status", token="status-old")[0], 200)

# MCP
META = {"io.modelcontextprotocol/protocolVersion": "2026-07-28"}


def mcp(method, params=None, id=1, version="2026-07-28", jsonrpc="2.0", **headers):
    message = {**({} if jsonrpc is None else {"jsonrpc": jsonrpc}), "method": method, "params": {**(params or {}), "_meta": {"io.modelcontextprotocol/protocolVersion": version}}}
    if id is not None:
        message["id"] = id
    status, _, body = call("/mcp", message, **{"mcp_protocol_version": version, "mcp_method": method, **headers})
    return status, json.loads(body) if body else None


check("server/discover", mcp("server/discover")[1]["result"]["supportedVersions"], ["2026-07-28"])
check("tools/list", [t["name"] for t in mcp("tools/list")[1]["result"]["tools"]], ["add"])
status, body = mcp("tools/call", {"name": "add", "arguments": {"a": 2, "b": 3}}, id="x", mcp_name="add")
check("tools/call", (status, body["id"], body["result"]["content"][0]["text"]), (200, "x", "5"))
check("a notification", mcp("notifications/cancelled", id=None), (202, None))
status, body = mcp("tools/list", mcp_method="tools/call")
check("a header that differs from the body", (status, body["error"]["code"], body["error"]["data"]["header"]), (400, -32020, "mcp-method"))
status, body = mcp("tools/call", {"name": "add"})
check("a header that is not there", (status, body["error"]["code"], body["error"]["data"]["header"]), (400, -32020, "mcp-name"))
status, body = mcp("tools/list", version="2020-01-01")
check("another version", (status, body["error"]["code"]), (400, -32022))
for jsonrpc in (None, "1.0"):
    status, body = mcp("tools/call", {"name": "add", "arguments": {"a": 2, "b": 3}}, jsonrpc=jsonrpc, mcp_name="add")
    check(f"jsonrpc {jsonrpc}", (status, body["id"], body["error"]["code"]), (400, 1, -32600))
status, body = mcp("prompts/list")
check("a method it does not have", (status, body["error"]["code"]), (404, -32601))

print(f"{failed} failed" if failed else "all passed")
sys.exit(1 if failed else 0)
