// Who may call an API, in a running Worker: the path of a POST API and of a GET API says it (`logged_in(…)`, `only_for(…)`).
// The checks build served by hermet dev with local storage.
//   hermet build --mode local-checks && KB_MODE=local-checks sh tests/local.sh node tests/only-for.mjs
// The build has two APIs for the editor alone and one that counts how often their handlers ran
// (src/api/only_for_check.rs). For each API: a guest gets 401, a writer and a sample author 403, the editor 200; a
// refused request leaves the count as it was (the Gate answered; the handler was not called); a guest whose request is
// also malformed (wrong content type, a body over the limit, an undecodable query) still gets 401, so who may call is
// decided before the body and the query are looked at; HEAD on the GET API follows GET; another site gets 403 first.
// The POST API at logged_in(…) lets in any logged-in user, in the same order of checks.
// The GET APIs that answer a text and a file: the same statuses in the same order, for a part of the file
// (Range) and for HEAD too, and never cached. (Their limit is in examples/websocket-checks/tests/members.mjs.) A handler that
// returns None: null with 200 for JSON, 404 for a text and a file.
// Also in this build: an API whose handler returns Reject::Invalid (a form's answer, with a page) answers a bare 422.
import assert from "node:assert/strict";
import { test } from "node:test";
import { baseUrl, excludes } from "../../../scripts/site-test.mjs";
import { SAME, site } from "./site.mjs";

const base = baseUrl(process.env.KB_BASE ?? "http://127.0.0.1:8790");
const { send, login } = site(base);
const JSON_TYPE = { origin: base, "content-type": "application/json" };
const TEXT_TYPE = { origin: base, "content-type": "text/plain" };
const OTHER_SITE = { origin: "https://example.com", "content-type": "application/json" };
const post = (path, headers, body, jar) => send(path, { method: "POST", headers, body, jar });
const get = (path, headers, jar, method = "GET") => send(path, { method, headers, jar });

/** How often the handlers ran: the APIs for the editor, and the ones for a user who is logged in. */
async function counts() {
  const { status, body } = await get("/checks/only-for/calls", SAME);
  assert.equal(status, 200, "/checks/only-for/calls");
  return JSON.parse(body);
}
const calls = async () => {
  const { post, get } = await counts();
  return { post, get };
};
const ran = async () => (await counts()).logged_in;

/** The answer to one request has this status. */
const answers = (name, status, ask) => test(name, async () => assert.equal((await ask()).status, status));

const [POST, GET] = ["/checks/only-for/post", "/checks/only-for/get"];
const [writer, alice, editor] = [await login("only-for-writer"), await login("alice"), await login(process.env.KB_EDITOR ?? "local-editor")];
const LARGE = "x".repeat(2_000_000);
const start = await calls();

// The POST API
await answers("POST API, guest: 401", 401, () => post(POST, JSON_TYPE, "{}"));
await answers("POST API, a writer: 403", 403, () => post(POST, JSON_TYPE, "{}", writer));
await answers("POST API, a sample author: 403", 403, () => post(POST, JSON_TYPE, "{}", alice));
await answers("POST API, guest with the wrong content type: 401 (not 415)", 401, () => post(POST, TEXT_TYPE, "x"));
await answers("POST API, guest with a 2 MB body: 401 (not 413)", 401, () => post(POST, JSON_TYPE, LARGE));
await answers("POST API, a writer with the wrong content type: 403 (not 415)", 403, () => post(POST, TEXT_TYPE, "x", writer));
await answers("POST API, the editor's cookie from another site: 403 (the Origin check comes first)", 403, () => post(POST, OTHER_SITE, "{}", editor));
await test("POST API: none of the refused requests called the handler", async () => assert.deepEqual(await calls(), start));
const once = { post: start.post + 1, get: start.get };
await test("POST API, the editor: 200, and the handler ran once", async () => {
  assert.equal((await post(POST, JSON_TYPE, "{}", editor)).status, 200);
  assert.deepEqual(await calls(), once);
});
await test("POST API, the editor with the wrong content type: 415 (the body's checks come after who may call)", async () => {
  assert.equal((await post(POST, TEXT_TYPE, "x", editor)).status, 415);
  assert.deepEqual(await calls(), once);
});

// The POST API for any logged-in user (logged_in(…))
const MINE = "/checks/logged-in/post";
const before = await ran();
await answers("POST logged_in, guest: 401", 401, () => post(MINE, JSON_TYPE, "{}"));
await answers("POST logged_in, guest with the wrong content type: 401 (not 415)", 401, () => post(MINE, TEXT_TYPE, "x"));
await answers("POST logged_in, guest with a 2 MB body: 401 (not 413)", 401, () => post(MINE, JSON_TYPE, LARGE));
await answers("POST logged_in, a writer's cookie from another site: 403", 403, () => post(MINE, OTHER_SITE, "{}", writer));
await test("POST logged_in: none of the refused requests called the handler", async () => assert.equal(await ran(), before));
// The editor's ID is fixed; a writer's is made at login (src/api/auth.rs), and its form is never the editor's
for (const [who, jar, own] of [["a writer", writer, /^w-[0-9a-f]{32}$/], ["the editor", editor, /^editor$/]]) {
  await test(`POST logged_in, ${who}: 200 with their own ID`, async () => {
    const { status, body } = await post(MINE, JSON_TYPE, "{}", jar);
    assert.equal(status, 200);
    assert.match(JSON.parse(body), own);
  });
}
await test("POST logged_in: the handler ran twice", async () => assert.equal(await ran(), before + 2));

// The GET API
const mid = await calls();
await answers("GET API, guest: 401", 401, () => get(GET, SAME));
await answers("GET API, a writer: 403", 403, () => get(GET, SAME, writer));
await answers("GET API, a sample author: 403", 403, () => get(GET, SAME, alice));
await answers("GET API, guest with an undecodable query: 401 (not 400)", 401, () => get(`${GET}?x=%zz`, SAME));
await answers("HEAD on the GET API, guest: 401", 401, () => get(GET, SAME, undefined, "HEAD"));
await answers("HEAD on the GET API, a writer: 403", 403, () => get(GET, SAME, writer, "HEAD"));
await answers("GET API, the editor's cookie from another site: 403", 403, () => get(GET, { "sec-fetch-site": "cross-site" }, editor));
await test("GET API: none of the refused requests called the handler", async () => assert.deepEqual(await calls(), mid));
await test("GET API, the editor: 200, private and no-store, and the handler ran once", async () => {
  const { status, headers } = await get(GET, SAME, editor);
  assert.deepEqual([status, headers["cache-control"]], [200, "private, no-store"]);
  assert.deepEqual(await calls(), { post: mid.post, get: mid.get + 1 });
});
await test("HEAD on the GET API, the editor: 200 with no body", async () => {
  const { status, body } = await get(GET, SAME, editor, "HEAD");
  assert.deepEqual([status, body], [200, ""]);
});
const jsonNull = ({ status, body, headers }) => {
  assert.deepEqual([status, body], [200, "null"]);
  assert.match(headers["content-type"], /^application\/json/);
};
await test("GET API, the editor, Text::json of None: null with 200", async () => jsonNull(await get(`${GET}?none=1`, SAME, editor)));

// The GET APIs whose path says who gets the answer
const notCached = ({ headers }) => {
  assert.equal(headers["cache-control"], "private, no-store");
  assert.equal(headers["x-content-type-options"], "nosniff");
  assert.equal(headers["content-security-policy"], "default-src 'none'; sandbox");
};
const refusedAndNotCached = (name, status, ask) => test(name, async () => {
  const answer = await ask();
  assert.equal(answer.status, status);
  notCached(answer);
});
const PART = { ...SAME, range: "bytes=2-4" };
for (const kind of ["text", "file"]) {
  const [mine, theirs] = [`/checks/logged-in/a/${kind}`, `/checks/editor/a/${kind}`];
  const start = await ran();
  for (const method of ["GET", "HEAD"]) {
    for (const [headers, asked] of [[SAME, ""], [PART, " with a Range"]]) {
      for (const path of [mine, theirs]) {
        await refusedAndNotCached(`${method} ${path}${asked}, guest: 401, not cached`, 401, () => get(path, headers, undefined, method));
      }
      for (const [who, jar] of [["a writer", writer], ["a sample author", alice]]) {
        await refusedAndNotCached(`${method} ${theirs}${asked}, ${who}: 403, not cached`, 403, () => get(theirs, headers, jar, method));
      }
    }
  }
  for (const path of [mine, theirs]) {
    await answers(`${path}, guest with an undecodable query: 401 (not 400)`, 401, () => get(`${path}?q=%zz`, SAME));
    await answers(`${path}, the editor with an undecodable query: 400`, 400, () => get(`${path}?q=%zz`, SAME, editor));
    await answers(`${path}, the editor's cookie from another site: 403`, 403, () => get(path, { "sec-fetch-site": "cross-site" }, editor));
  }
  await answers(`${theirs}, a writer with an undecodable query: 403 (not 400)`, 403, () => get(`${theirs}?q=%zz`, SAME, writer));
  await test(`${kind}: none of the refused requests called the handler`, async () => assert.equal(await ran(), start));
  for (const [path, who, jar] of [[mine, "a writer", writer], [mine, "the editor", editor], [theirs, "the editor", editor]]) {
    await test(`${path}, ${who}: 200, not cached, and the handler ran once`, async () => {
      const before = await ran();
      const answer = await get(`${path}?q=x%20y`, SAME, jar);
      assert.equal(answer.status, 200);
      if (kind === "text") {
        const [id, ...rest] = JSON.parse(answer.body);
        assert.notEqual(id, "");
        assert.deepEqual(rest, ["a", "x y"]);
      } else {
        assert.equal(answer.body, "0123456789");
      }
      notCached(answer);
      assert.equal(await ran(), before + 1);
    });
    await test(`HEAD ${path}, ${who}: 200 with the same headers and no body`, async () => {
      const answer = await get(path, SAME, jar, "HEAD");
      assert.deepEqual([answer.status, answer.body], [200, ""]);
      notCached(answer);
    });
    await refusedAndNotCached(`${path}, ${who}, a handler that returns None: 404, not cached`, 404, () => get(`${path}?none=1`, SAME, jar));
    if (kind === "file") {
      await test(`${path}, ${who}, a Range: 206 with that part, not cached`, async () => {
        const answer = await get(path, PART, jar);
        assert.deepEqual([answer.status, answer.body, answer.headers["content-range"]], [206, "234", "bytes 2-4/10"]);
        notCached(answer);
      });
      await test(`HEAD ${path}, ${who}, a Range: it is for GET alone, so 200 with the whole length, no body, not cached`, async () => {
        const answer = await get(path, PART, jar, "HEAD");
        assert.deepEqual([answer.status, answer.body, answer.headers["content-range"], answer.headers["content-length"]], [200, "", undefined, "10"]);
        notCached(answer);
      });
      await refusedAndNotCached(`${path}, ${who}, a Range past the end: 416, not cached`, 416, () => get(path, { ...SAME, range: "bytes=20-" }, jar));
      await test(`${path}, ${who}, a Range with If-Range: 200 with the whole file`, async () => {
        const { status, body } = await get(path, { ...PART, "if-range": '"old"' }, jar);
        assert.deepEqual([status, body], [200, "0123456789"]);
      });
    } else {
      await test(`${path}, ${who}, a Range: 200, a text is sent whole`, async () => {
        const { status, headers } = await get(path, PART, jar);
        assert.deepEqual([status, headers["content-range"]], [200, undefined]);
      });
    }
  }
}

// None: a value of JSON at a path alone, no such text or file at a path with who gets it
await test("a handler that returns None at a path alone: 200 with null", async () => jsonNull(await get("/checks/none/json", SAME)));
for (const kind of ["Text", "File"]) {
  await test(`a handler that returns None::<${kind}> at shared(…): 404`, async () => {
    const { status, body } = await get(`/checks/none/${kind.toLowerCase()}`);
    assert.equal(status, 404);
    assert.notEqual(body, "null");
  });
}

// Reject::Invalid is a form's answer. From an API it is a bare 422: the page the handler made is not sent
await test("an API whose handler returns Reject::Invalid: 422, plain text, none of the page's HTML", async () => {
  const { status, headers, body } = await post("/checks/invalid-from-api", JSON_TYPE, "{}");
  assert.equal(status, 422);
  assert.match(headers["content-type"], /^text\/plain/);
  assert.equal(headers["cache-control"], "no-store");
  excludes(body, "<", "must not come back");
});
