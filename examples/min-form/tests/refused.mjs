// The form's answer to an input it does not accept, on the sample served by hermet dev:
//   hermet build && sh ../../scripts/with-hermet-dev.sh 8791 / default node tests/refused.mjs
// (node tests/refused.mjs [base URL]; default http://127.0.0.1:8791). The form stores nothing, so this writes nothing.
//  1. A name of spaces: 422 with the contact page itself (private, no-store, the site's CSP), the same <head> as the
//     page's GET; the note, the reason under the name, the name field marked invalid and naming its hint and its reason,
//     the message kept. Both fields empty: a reason under each
//  2. What was typed comes back as text: markup and quotes in the name and the message are escaped
//  3. A message over the limit: 422, the reason under the message, every character kept
//  4. An accepted input: 303 to /thanks. From another site: 403, whatever the input
//  5. The files of public/ under their own names (answered by Static Assets, before the Worker): /favicon.svg with the
//     SVG rule, /robots.txt and /.well-known/security.txt as text, all with nosniff and no long cache; the page's CSP allows the icon (img-src 'self')
import assert from "node:assert/strict";
import { test } from "node:test";
import { baseUrl, client, count, excludes, includes, unescape } from "../../../scripts/site-test.mjs";

const send = client(baseUrl("http://127.0.0.1:8791"));
const headOf = (page) => page.split("</head>")[0];
const field = (page, pattern) => {
  const found = page.match(pattern);
  return found && unescape(found[1]);
};
const TEXTAREA = /<textarea[^>]*>(.*?)<\/textarea>/s;

const empty = await send("/");
await test("the contact page: 200, the empty form; each field names its hint and no reason", () => {
  assert.equal(empty.status, 200);
  includes(empty.body, 'name="name" value=""', 'aria-describedby="name-hint"', 'aria-describedby="message-hint"', '<p class="field-hint" id="name-hint">');
  excludes(empty.body, "Not sent yet", 'class="field-error"');
});

// 1. A name of spaces (the browser's required lets it through)
const spaces = await send("/", { form: { name: "   ", message: "Hello\nsecond line" } });
await test("a name of spaces: 422 with a page, private and no-store, with the site's CSP, not a redirect", () => {
  assert.equal(spaces.status, 422);
  assert.equal(spaces.headers["content-type"], "text/html; charset=utf-8");
  assert.equal(spaces.headers["cache-control"], "private, no-store");
  assert.ok(spaces.headers["content-security-policy"]);
  assert.equal(spaces.headers.location, undefined);
});
await test("the page is the contact page: the same <head> as its GET, a whole document", () => {
  assert.equal(headOf(spaces.body), headOf(empty.body));
  assert.match(spaces.body, /<\/html>\s*$/);
});
await test("the note, and the reason under the name", () => {
  includes(spaces.body, 'role="alert"', "Not sent yet", '<p class="field-error" id="name-error">Enter your name');
});
await test("the name field is marked invalid and names its reason; the message is not marked", () => {
  assert.match(spaces.body, /<input id="name"[^>]*aria-invalid="true"[^>]*aria-describedby="name-hint name-error"/);
  assert.match(spaces.body, /<textarea id="message"[^>]*aria-invalid="false"[^>]*aria-describedby="message-hint"/);
  excludes(spaces.body, 'id="message-error"');
});
await test("the message is kept, both lines", () => assert.equal(field(spaces.body, TEXTAREA), "Hello\nsecond line"));

const both = await send("/", { form: { name: "   ", message: "  " } });
await test("both fields empty: each has its reason, under its own ID", () => {
  assert.equal(both.status, 422);
  includes(both.body, '<p class="field-error" id="name-error">Enter your name', '<p class="field-error" id="message-error">Enter a message', 'aria-describedby="message-hint message-error"');
});

// 2. What was typed comes back as text
await test("markup in the name is escaped in the value and is the same text when read back", async () => {
  const name = '"><script>alert(1)</script>';
  const { status, body } = await send("/", { form: { name, message: "   " } });
  assert.equal(status, 422);
  excludes(body, "<script>alert(1)");
  assert.equal(field(body, /<input id="name" name="name" value="([^"]*)"/), name);
});
await test("markup in the message is escaped in the textarea and is the same text when read back", async () => {
  const message = "</textarea><script>alert(2)</script> & \"quotes\" 'single' <b>";
  const { status, body } = await send("/", { form: { name: "   ", message } });
  assert.equal(status, 422);
  excludes(body, "<script>alert(2)");
  assert.equal(count(body, "</textarea>"), 1);
  assert.equal(field(body, TEXTAREA), message);
});

// 3. Over the limit
await test("a message of 2,001 characters: 422, the reason under the message, every character kept", async () => {
  const { status, body } = await send("/", { form: { name: "Ada", message: "あ".repeat(2001) } });
  assert.equal(status, 422);
  includes(body, '<p class="field-error" id="message-error">The message is too long', 'value="Ada"');
  assert.equal(count(body, "あ"), 2001);
});

// 4. Accepted, and another site
await test("an accepted input: 303 to /thanks", async () => {
  const { status, headers } = await send("/", { form: { name: "Ada", message: "Hello" } });
  assert.deepEqual([status, headers.location], [303, "/thanks"]);
});
await test("from another site: 403, before the input is looked at", async () => {
  const { status, body } = await send("/", { form: { name: "", message: "" }, headers: { origin: "https://example.com" } });
  assert.equal(status, 403);
  excludes(body, "Not sent yet");
});

// 5. The files of public/
const notCachedLong = (headers) => assert.doesNotMatch(headers["cache-control"] ?? "", /immutable/);
await test("the page's CSP allows the icon from this site", async () => {
  const { headers, body } = await send("/");
  includes(headers["content-security-policy"], "img-src 'self'");
  includes(body, '<link rel="icon" href="/favicon.svg"');
});
await test("/favicon.svg: the file, as SVG, with the SVG rule (CSP with sandbox) and nosniff, no long cache", async () => {
  const { status, headers, body } = await send("/favicon.svg");
  assert.equal(status, 200);
  assert.match(body, /^<svg /);
  assert.equal(headers["content-type"], "image/svg+xml");
  assert.equal(headers["content-security-policy"], "default-src 'none'; style-src 'unsafe-inline'; sandbox");
  assert.equal(headers["x-content-type-options"], "nosniff");
  notCachedLong(headers);
});
await test("/robots.txt: the file, as text, with nosniff, no long cache", async () => {
  const { status, headers, body } = await send("/robots.txt");
  assert.deepEqual([status, body], [200, "User-agent: *\nAllow: /\n"]);
  assert.match(headers["content-type"], /^text\/plain/);
  assert.equal(headers["x-content-type-options"], "nosniff");
  notCachedLong(headers);
});
await test("/.well-known/security.txt: a file under the one folder whose name may start with a dot", async () => {
  const { status, headers, body } = await send("/.well-known/security.txt");
  assert.equal(status, 200);
  assert.match(body, /^Contact: /);
  assert.match(headers["content-type"], /^text\/plain/);
  assert.equal(headers["x-content-type-options"], "nosniff");
});
await test("a POST to a file's URL is not accepted", async () => {
  const { status } = await send("/robots.txt", { form: { x: "1" } });
  assert.ok([403, 404, 405].includes(status), `${status}`);
});
