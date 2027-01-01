// The three APIs of this sample on hermet dev (ProgramApi, Issue #609): who is let in, what a browser gets, what each
// route declares (request headers, status codes, body limit), and what the site's code cannot answer.
//   sh ../../scripts/with-hermet-dev.sh 8815 / default node tests/local.mjs 8815
// with STATUS_TOKEN=status-new and STATUS_TOKEN_OLD=status-old in .dev.vars.
import assert from "node:assert/strict";
import { test } from "node:test";
import { client } from "../../../scripts/site-test.mjs";

const send = client(`http://127.0.0.1:${Number(process.argv[2])}`);
const [ANN, BEN] = ["key-of-ann-0123456789abcdef", "key-of-ben-0123456789abcdef"];
const KIB = 1024;

/** A call as a program makes it: JSON, and the token. A `body` that is an object is written as JSON. */
function call(path, { body = "{}", method = "POST", token, chunked, headers } = {}) {
  return send(path, {
    method, chunked, body: typeof body === "string" ? body : JSON.stringify(body),
    headers: { "content-type": "application/json", authorization: token && `Bearer ${token}`, ...headers },
  });
}

/** A refusal, or an answer that says nothing more: the status, nothing in the body, not cached, and these headers. */
const bare = (name, path, options, status, headers = {}) => test(name, async () => {
  const answer = await call(path, options);
  assert.deepEqual([answer.status, answer.body, answer.headers["cache-control"], answer.headers["content-type"]], [status, "", "no-store", undefined]);
  for (const [header, value] of Object.entries(headers)) assert.equal(answer.headers[header], value, header);
});

// Who is let in
await bare("no token", "/api/jobs", {}, 401, { "www-authenticate": 'Bearer realm="api"' });
await bare("a token no customer has", "/api/jobs", { token: "wrong" }, 401, { "www-authenticate": 'Bearer realm="api", error="invalid_token"' });
await bare("another scheme", "/api/jobs", { headers: { authorization: "Basic YTpi" } }, 401);
await bare("no token, where the token is a secret", "/api/status", {}, 401);
await bare("a wrong token, where the token is a secret", "/api/status", { token: "status-ne" }, 401);
await bare("a customer's key at another route", "/api/status", { token: ANN }, 401);
await bare("who may call is decided before the type and the size", "/api/jobs", { body: "x".repeat(300_000), headers: { "content-type": "text/plain" } }, 401);

// A browser
for (const [name, headers] of [
  ["a page of another site", { "sec-fetch-site": "cross-site", origin: "https://other.example" }],
  ["a page of this site", { "sec-fetch-site": "same-origin" }],
  ["another Origin alone", { origin: "https://other.example" }],
  ["Origin: null", { origin: "null" }],
]) {
  await bare(`${name}, with a right token`, "/api/jobs", { token: ANN, headers }, 403, { "access-control-allow-origin": undefined });
  await bare(`${name}, where anyone may call`, "/mcp", { headers }, 403);
}
await test("a preflight is not answered", async () => {
  const { status, headers } = await call("/api/jobs", { body: "", method: "OPTIONS", headers: { origin: "https://other.example", "access-control-request-method": "POST" } });
  assert.deepEqual([status, headers["access-control-allow-origin"]], [405, undefined]);
});

// The method, the type, the size
await bare("PUT", "/api/jobs", { method: "PUT", token: ANN }, 405, { allow: "POST" });
for (const method of ["GET", "HEAD"]) await bare(method, "/api/jobs", { body: "", method, token: ANN }, 405, { allow: "POST" });
await bare("a type that is not JSON", "/api/jobs", { token: ANN, headers: { "content-type": "text/plain" } }, 415);
await bare("no type", "/api/jobs", { token: ANN, headers: { "content-type": undefined } }, 415);

const job = (size) => `{"text":"${"x".repeat(size - 11)}"}`;
const key = (name) => ({ "idempotency-key": name });
await test("a body of the declared limit", async () => {
  assert.equal((await call("/api/jobs", { body: job(256 * KIB), token: ANN, headers: key("big") })).status, 202);
});
await bare("a body over the declared limit", "/api/jobs", { body: job(256 * KIB + 1), token: ANN, headers: key("over") }, 413);
await bare("the same, without Content-Length", "/api/jobs", { body: job(256 * KIB + 1), token: ANN, chunked: true, headers: key("over") }, 413);
await test("64 KiB where none is declared", async () => {
  assert.equal((await call("/mcp", { body: `"${"x".repeat(64 * KIB - 2)}"` })).status, 400);
});
await bare("over 64 KiB where none is declared", "/mcp", { body: `"${"x".repeat(64 * KIB - 1)}"` }, 413);

// A JSON API: 202 without a body, and errors as JSON
const errorCode = ({ body }) => JSON.parse(body).error.code;
await bare("a job", "/api/jobs", { body: { text: "one" }, token: ANN, headers: key("k1") }, 202, { "x-content-type-options": "nosniff", "set-cookie": undefined });
await bare("the same job again", "/api/jobs", { body: { text: "one" }, token: ANN, headers: { "Idempotency-Key": "k1" } }, 202);
await test("another job under the same key", async () => {
  const answer = await call("/api/jobs", { body: { text: "two" }, token: ANN, headers: key("k1") });
  assert.deepEqual([answer.status, answer.headers["content-type"], answer.headers["cache-control"], errorCode(answer)], [409, "application/json", "no-store", "key_used"]);
});
await bare("the caller is who the token says", "/api/jobs", { body: { text: "two" }, token: BEN, headers: key("k1") }, 202);
await test("without the header", async () => assert.equal(errorCode(await call("/api/jobs", { body: { text: "one" }, token: ANN })), "no_idempotency_key"));
await test("a body that is not a job", async () => assert.equal(errorCode(await call("/api/jobs", { body: "{", token: ANN, headers: key("k2") })), "not_a_job"));

// One token in a secret, the old one beside it, and a count per token: three calls a minute
await test("the token of the secret", async () => {
  const { status, body } = await call("/api/status", { token: "status-new" });
  assert.equal(status, 200);
  assert.deepEqual(JSON.parse(body), { jobs: 3 });
});
await test("the scheme in lower case", async () => assert.equal((await call("/api/status", { headers: { authorization: "bearer status-new" } })).status, 200));
await test("a third call", async () => assert.equal((await call("/api/status", { token: "status-new" })).status, 200));
await bare("past the limit", "/api/status", { token: "status-new" }, 429);
await test("the old token, which is another client", async () => assert.equal((await call("/api/status", { token: "status-old" })).status, 200));

// MCP
const VERSION = "io.modelcontextprotocol/protocolVersion";

/** `id` and `jsonrpc` are left out of the message when they are null. */
async function mcp(method, { params = {}, id = 1, version = "2026-07-28", jsonrpc = "2.0", headers = {} } = {}) {
  const message = { ...(jsonrpc !== null && { jsonrpc }), method, params: { ...params, _meta: { [VERSION]: version } }, ...(id !== null && { id }) };
  const { status, body } = await call("/mcp", { body: message, headers: { "mcp-protocol-version": version, "mcp-method": method, ...headers } });
  return { status, message: body ? JSON.parse(body) : null };
}
const add = { name: "add", arguments: { a: 2, b: 3 } };

await test("server/discover", async () => assert.deepEqual((await mcp("server/discover")).message.result.supportedVersions, ["2026-07-28"]));
await test("tools/list", async () => assert.deepEqual((await mcp("tools/list")).message.result.tools.map((tool) => tool.name), ["add"]));
await test("tools/call", async () => {
  const { status, message } = await mcp("tools/call", { params: add, id: "x", headers: { "mcp-name": "add" } });
  assert.deepEqual([status, message.id, message.result.content[0].text], [200, "x", "5"]);
});
await test("a notification", async () => assert.deepEqual(await mcp("notifications/cancelled", { id: null }), { status: 202, message: null }));
await test("a header that differs from the body", async () => {
  const { status, message } = await mcp("tools/list", { headers: { "mcp-method": "tools/call" } });
  assert.deepEqual([status, message.error.code, message.error.data.header], [400, -32020, "mcp-method"]);
});
await test("a header that is not there", async () => {
  const { status, message } = await mcp("tools/call", { params: { name: "add" } });
  assert.deepEqual([status, message.error.code, message.error.data.header], [400, -32020, "mcp-name"]);
});
await test("another version", async () => {
  const { status, message } = await mcp("tools/list", { version: "2020-01-01" });
  assert.deepEqual([status, message.error.code], [400, -32022]);
});
for (const jsonrpc of [null, "1.0"]) {
  await test(`jsonrpc ${jsonrpc}`, async () => {
    const { status, message } = await mcp("tools/call", { params: add, jsonrpc, headers: { "mcp-name": "add" } });
    assert.deepEqual([status, message.id, message.error.code], [400, 1, -32600]);
  });
}
await test("a method it does not have", async () => {
  const { status, message } = await mcp("prompts/list");
  assert.deepEqual([status, message.error.code], [404, -32601]);
});
