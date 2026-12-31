// Checks of posting, on the sample served by hermet dev with local storage: run it with `sh tests/local.sh`
// (node tests/posting.mjs [base URL]). Not for the public demo: it writes sessions and posts, and the
// posts would wait in the demo's review list. Each run uses new writers (a new random author ID per login).
//  1. Who gets the form: a guest goes to the login page, a sample author (alice) gets 403, a writer gets the empty form
//     from the shared HTML (a HIT the second time)
//  2. The failed path: a title of spaces with a 3,000-character body is not saved (no draft); the form answers 422 with
//     the posting page itself (private, no-store), the form holding the body and the reason; the page's shared HTML,
//     asked for again, is what it was and has none of the text
//  3. The saved path: with the title fixed, 303 to /posts/saved, one draft in the author's CSV
//  4. Owners: a second session with the same name does not see the draft
//  5. Refusals: the form sent by alice or from another site; markup shown as text; a body over the limit (Japanese)
//  6. Limits under concurrent sends: 8 forms at once from one new writer leave exactly 5 drafts
//  7. The login form: its format hint, and a name it does not accept
import assert from "node:assert/strict";
import { test } from "node:test";
import { baseUrl, count, excludes, includes, unescape } from "../../../scripts/site-test.mjs";
import { fromCache, site, split } from "./site.mjs";

const { send, login, post, csvRows } = site(baseUrl("http://127.0.0.1:8790"));
const saved = (answer) => assert.deepEqual([answer.status, answer.headers.location], [303, "/posts/saved"]);

const [writer, sameName, alice] = [await login("mika"), await login("mika"), await login("alice")];

// 1. Who gets the form
await test("a guest is sent to the login page", async () => {
  const { status, headers } = await send("/posts/new");
  assert.equal(status, 302);
  assert.match(headers.location, /^\/login\?next=/);
});
await test("a sample author (alice) gets 403 on the page", async () => assert.equal((await send("/posts/new", { jar: alice })).status, 403));
await send("/posts/new", { jar: writer });
const form = await send("/posts/new", { jar: writer });
await test("a writer gets the empty form from the shared HTML (a HIT), with the header Island showing the name and New post", () => {
  const { shared, patches } = split(form);
  assert.equal(form.status, 200);
  fromCache(form);
  includes(shared, 'name="title" value=""');
  includes(patches.header, "<strong>mika</strong>", 'href="/posts/new"');
});

// 2. The failed path: a title of spaces, a body of 3,000 characters (Japanese and ASCII, with a line break)
const BODY = "本文です。Body text.\n".repeat(200).slice(0, 3000);
assert.equal(BODY.length, 3000);
const failed = await post(writer, "   ", BODY);
const page = split(failed);
await test("a title of spaces: 422 with a page, private and no-store, not a redirect", () => {
  assert.equal(failed.status, 422);
  assert.equal(failed.headers["content-type"], "text/html; charset=utf-8");
  assert.equal(failed.headers["cache-control"], "private, no-store");
  assert.equal(failed.headers.location, undefined);
  includes(page.shared, "<h1>New post</h1>");
});
await test("nothing was saved: the author has no draft", async () => assert.deepEqual(await csvRows(writer), []));
await test("the page has the whole body in the form, the title as it was sent, and the reason under the title", () => {
  const kept = page.shared.match(/<textarea[^>]*>(.*?)<\/textarea>/s);
  assert.equal(unescape(kept[1]).trim(), BODY.trim());
  includes(page.shared, 'name="title" value="   "', "spaces alone do not count", "Not saved yet", 'name="summary" value="A summary."');
  includes(page.shared.split('name="summary"')[0], 'aria-invalid="true"');
});
await test("the layout's header Island comes with it, for this writer", () => includes(page.patches.header, "<strong>mika</strong>"));
await test("/posts/new is still the same shared HTML (the empty form), with none of the text", async () => {
  const again = await send("/posts/new", { jar: writer });
  assert.equal(split(again).shared, split(form).shared);
  fromCache(again);
  excludes(again.body, "本文です");
});

// 3. The saved path
await test("with the title fixed: 303 to /posts/saved", async () => saved(await post(writer, "Notes on caching", BODY)));
await test("one post in the author's CSV, submitted for review", async () => {
  const rows = await csvRows(writer);
  assert.equal(rows.length, 1);
  includes(rows[0], ",Notes on caching,submitted,,");
});
await test("the page that held the refused input is no route any more", async () => {
  assert.equal((await send("/posts/new/correction", { jar: writer })).status, 404);
});

// 4. Owners
await test("the other session with the same name has no draft", async () => assert.deepEqual(await csvRows(sameName), []));

// 5. Refusals and text
await test("the form sent by a sample author is refused with 403 by the Gate (only_for), and her posts are unchanged", async () => {
  const before = await csvRows(alice);
  assert.equal((await post(alice, "From alice", "text")).status, 403);
  assert.deepEqual(await csvRows(alice), before);
});
await test("the form sent from another site: 403", async () => {
  assert.equal((await post(writer, "Cross-site", "text", { headers: { origin: "https://example.com" } })).status, 403);
  assert.equal((await csvRows(writer)).length, 1);
});
await test("the form sent without a session: sent to the login page by the Gate (only_for), nothing saved", async () => {
  const { status, headers } = await post(undefined, "No session", "text");
  assert.equal(status, 303);
  assert.match(headers.location, /^\/login\?next=/);
});
await test("markup typed into the fields comes back as text (the value, the textarea)", async () => {
  const answer = await post(writer, "<script>alert(1)</script>", "</textarea><script>alert(2)</script>", { summary: "   " });
  assert.equal(answer.status, 422);
  const { shared } = split(answer);
  includes(shared, 'value="&lt;script&gt;alert(1)&lt;/script&gt;"', "&lt;/textarea&gt;&lt;script&gt;alert(2)");
  excludes(shared, "<script>alert");
});
await test("a body of 5,001 Japanese characters is not saved; the reason names the limit and the text is kept", async () => {
  const answer = await post(writer, "Long body", "あ".repeat(5001));
  assert.equal(answer.status, 422);
  const { shared } = split(answer);
  includes(shared, "at most 5000 characters");
  assert.equal(count(shared, "あ"), 5001);
  assert.equal((await csvRows(writer)).length, 1);
});
await test("a body of exactly 5,000 Japanese characters is saved", async () => {
  saved(await post(writer, "At the limit", "あ".repeat(5000)));
  assert.equal((await csvRows(writer)).length, 2);
});
await test("a tag that is not a tag is not repaired: not saved, the reason under Tags", async () => {
  const answer = await post(writer, "Bad tags", "text", { tags: "cache, Get API" });
  assert.equal(answer.status, 422);
  includes(split(answer).shared, "lowercase letters, digits and hyphens", 'value="cache, Get API"');
});

// 6. The limit of 5 drafts per author, with 8 forms sent at once by a new writer
const racer = await login("racer");
const answers = await Promise.all(Array.from({ length: 8 }, (_, i) => post(racer, `Race ${i}`, "b", { summary: "s", tags: "" })));
const full = answers.filter((answer) => answer.status === 422);
await test("8 forms at once: exactly 5 drafts (303 to /posts/saved), the other 3 answered 422", async () => {
  assert.equal((await csvRows(racer)).length, 5);
  assert.equal(answers.filter((answer) => answer.status === 303 && answer.headers.location === "/posts/saved").length, 5);
  assert.equal(full.length, 3);
});
await test("each of the 3 shows the limit as the reason, with the text that was not saved", () => {
  assert.equal(full.length, 3);
  for (const { body } of full) includes(body, "already have 5 drafts", 'value="Race ');
});

// 7. Login format hints and inline 422 feedback on invalid names
await test("GET /login exposes format hint, title, aria-describedby, and no error markup", async () => {
  const answer = await send("/login");
  assert.equal(answer.status, 200);
  const { shared } = split(answer);
  includes(shared, 'id="login-name-hint"', 'aria-describedby="login-name-hint"', 'aria-invalid="false"', 'title="Use 1 to 32 ASCII');
  excludes(shared, 'id="login-name-error"');
});
for (const [name, next, kept] of [["alice smith", "/tags/cache", "/tags/cache"], ["太郎", "/posts/new", "/posts/new"], ["<script>x</script>", "//evil.example/x", ""]]) {
  await test(`POST /login invalid name (${name}): 422 with format guidance, preserved safe next, and no session cookie`, async () => {
    const answer = await send("/login", { form: { name, next } });
    assert.equal(answer.status, 422);
    assert.equal(answer.headers["cache-control"], "private, no-store");
    assert.equal(answer.cookies.size, 0);
    const { shared } = split(answer);
    includes(shared, 'aria-invalid="true"', 'aria-describedby="login-name-error login-name-hint"', 'id="login-name-error"', "1 to 32 ASCII", `name="next" value="${kept}"`);
    excludes(shared, "<script>x</script>");
  });
}
