// The counter sample served by hermet dev (nothing reaches Cloudflare):
//   hermet build && sh ../../scripts/with-hermet-dev.sh 8802 / default node tests/local.mjs
// (node tests/local.mjs [base URL]; default http://127.0.0.1:8802). Run it on fresh local storage (--fresh, as the
// script above does).
//  1. Fresh storage: the page shows 0. The number is not in the page's own HTML (which is cached and shared): the
//     Server Island adds it to each response
//  2. The form: 303 to /, and the page shows 1
//  3. 20 forms sent at the same moment to the one object: every one is counted (the object takes them in order)
//  4. A POST from another site: 403, and the number stays
import assert from "node:assert/strict";
import { test } from "node:test";
import { baseUrl, client, excludes, includes } from "../../../scripts/site-test.mjs";
import { shownIn } from "./shown.mjs";

const send = client(baseUrl("http://127.0.0.1:8802"));
const add = (headers) => send("/", { form: {}, headers });
const page = async () => (await send("/")).body;
const shown = async () => shownIn(await page());

// 1. Fresh storage
const html = await page();
await test("fresh local storage: the page shows 0", () => assert.equal(shownIn(html), 0));
await test("the page's own HTML holds the placeholder, not the number", () => {
  const shared = html.split('data-island="count"')[1]?.split("</div>")[0];
  includes(shared, "…");
  excludes(shared, "Count:");
});

// 2. The form
await test("the form: 303 to /", async () => {
  const { status, headers } = await add();
  assert.deepEqual([status, headers.location], [303, "/"]);
});
await test("the page shows 1", async () => assert.equal(await shown(), 1));

// 3. Requests at the same moment
await test("20 forms at once: each answered 303", async () => {
  const answers = await Promise.all(Array.from({ length: 20 }, () => add()));
  assert.deepEqual(answers.map((answer) => answer.status), Array(20).fill(303));
});
await test("every one of them is counted: the page shows 21", async () => assert.equal(await shown(), 21));

// 4. Another site
await test("another site: 403, and the number stays", async () => {
  const { status } = await add({ origin: "https://other.example" });
  assert.deepEqual([status, await shown()], [403, 21]);
});
