// The contact form on the sample served by hermet dev (nothing is sent, nothing reaches Cloudflare):
//   hermet build --mode local && sh ../../scripts/with-hermet-dev.sh 8794 / local node tests/local.mjs
// (node tests/local.mjs [base URL]; default http://127.0.0.1:8794). hermet dev keeps each email as a file under
// .hermet/dev/local/mail/MAIL/, which this reads. Run it on fresh local storage (--fresh, as the script above does).
//  1. An accepted input: 303 to /thanks, and one email kept: from and to the configured addresses, the fixed subject,
//     the visitor's text in the body only (a line break in the name does not start a line there), no html
//  2. An input that is not accepted: 422 with the page, and no email
//  3. From another site: 403, and no email
//  4. The limit: 20 emails in the window; the next accepted input gets 429 with Retry-After (1 to 3600) and no email,
//     and an input that is not accepted still gets its 422 there
//  5. The brake (Rate Limiting, 30 a minute for one client; hermet dev counts exactly): past it the answer is 429 without
//     Retry-After, before the body is read: an input that is not accepted, 422 until then, gets the 429
import assert from "node:assert/strict";
import path from "node:path";
import { test } from "node:test";
import { baseUrl, client, includes, mailsIn, retryWithinAnHour } from "../../../scripts/site-test.mjs";

const send = client(baseUrl("http://127.0.0.1:8794"));
const post = (form, headers) => send("/", { form, headers });
const mails = () => mailsIn(path.join(import.meta.dirname, "../.hermet/dev/local/mail/MAIL"));

await test("fresh local storage: no email kept yet", () => assert.equal(mails().length, 0));

// 1. An accepted input
const accepted = await post({ name: "Ada\r\nBcc: someone@example.com", message: "Hello\nsecond line" });
await test("accepted: 303 to /thanks", () => assert.deepEqual([accepted.status, accepted.headers.location], [303, "/thanks"]));
await test("accepted: one email kept", () => assert.equal(mails().length, 1));
const mail = mails()[0] ?? {};
await test("the email: from and to are the configured addresses", () => {
  assert.deepEqual(mail.from, { email: "contact@example.com" });
  assert.deepEqual(mail.to, [{ email: "owner@example.com" }]);
});
await test("the email: the subject is the site's own", () => assert.equal(mail.subject, "New message from the contact form"));
await test("the email: the visitor's text is in the body, the name on one line", () => {
  assert.equal(mail.text, "Name: Ada Bcc: someone@example.com\n\nHello\nsecond line\n");
  for (const name of ["html", "cc", "bcc"]) assert.ok(!(name in mail), name);
});
await test("the email: marked as not sent", () => assert.deepEqual([mail.sent, mail.binding], [false, "MAIL"]));

// 2. An input that is not accepted uses nothing
await test("not accepted: 422 with the page, no email", async () => {
  const { status, body } = await post({ name: "   ", message: "Hello" });
  assert.equal(status, 422);
  includes(body, "Not sent.");
  assert.equal(mails().length, 1);
});

// 3. From another site
await test("another site: 403, no email", async () => {
  const { status } = await post({ name: "Ada", message: "Hello" }, { origin: "https://other.example" });
  assert.deepEqual([status, mails().length], [403, 1]);
});

// 4. The limit
await test("up to 20 emails in the window: each 303", async () => {
  const statuses = [];
  for (let i = 2; i <= 20; i++) statuses.push((await post({ name: "Ada", message: `Message ${i}` })).status);
  assert.deepEqual(statuses, Array(19).fill(303));
  assert.equal(mails().length, 20);
});
const over = await post({ name: "Ada", message: "One too many" });
await test("the 21st: 429 with Retry-After, no email", () => {
  assert.equal(over.status, 429);
  retryWithinAnHour(over.headers);
  assert.equal(mails().length, 20);
});
await test("the 429: no-store, plain text", () => {
  assert.equal(over.headers["cache-control"], "no-store");
  assert.match(over.headers["content-type"], /^text\/plain/);
  assert.equal(over.body.trim(), "Too Many Requests");
});
await test("at the limit: 429 again, still 20 emails", async () => {
  const { status } = await post({ name: "Ada", message: "Again" });
  assert.deepEqual([status, mails().length], [429, 20]);
});
await test("at the limit: an input that is not accepted is still 422", async () => {
  assert.equal((await post({ name: "", message: "Hello" })).status, 422);
});

// 5. The brake. Every POST from this site above was counted (24 of them). The ones here are inputs that are not accepted:
// each gets its 422 until the brake's 429, which comes before the body is read. The check is made on that same answer.
// A minute may end during the run and start the brake's count again, so the loop is long enough for a full count of its own
let braked;
for (let i = 0; i < 70; i++) {
  braked = await post({ name: "", message: `Flood ${i}` });
  if (braked.status !== 422) break;
}
await test("the brake: 422 for an input that is not accepted, until the brake's 429", () => assert.equal(braked.status, 429));
await test("the brake's 429: no Retry-After, plain text, the body was not read, still 20 emails", () => {
  assert.equal(braked.status, 429);
  assert.equal(braked.headers["retry-after"], undefined);
  assert.equal(braked.body.trim(), "Too Many Requests");
  assert.equal(mails().length, 20);
});
