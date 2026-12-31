// The request limits of a sample, on fresh local storage. Run in the folder of the shop, the law or the knowledge base:
//   sh ../../scripts/with-hermet-dev.sh 8788 /products default node ../../scripts/check-sample-limits.mjs
import assert from "node:assert/strict";
import path from "node:path";
import { test } from "node:test";
import { Jar, client, seconds } from "./site-test.mjs";

const site = path.basename(process.cwd());
const port = { shop: 8788, law: 8789, "knowledge-base": 8790 }[site];
if (!port) throw new Error(`run this in the folder of the shop, the law or the knowledge base, not ${site}`);
const send = client(`http://127.0.0.1:${port}`);
const minute = () => Math.floor(seconds() / 60);
const get = (ip, at) => send(at, { headers: { "sec-fetch-site": "same-origin", "cf-connecting-ip": ip }, timeout: 10_000 });
const post = (ip, at, form, jar) => send(at, { form, jar, headers: { "sec-fetch-site": "same-origin", "cf-connecting-ip": ip }, timeout: 10_000 });
const statuses = async (times, one) => {
  const found = [];
  for (let i = 0; i < times; i++) found.push((await one()).status);
  return found;
};

// The local binding resets at the start of each minute. Retry with fresh clients if
// that happens during a run. Use invalid input for forms to avoid writing data.
let logins, refused, accepted, signedIn, searches, favorites, jar;
for (let attempt = 0; attempt < 2; attempt++) {
  const started = minute();
  const ip = `192.0.2.${attempt + 1}`;
  jar = new Jar();
  logins = await statuses(30, () => post(ip, "/login", {}));
  refused = await post(ip, "/login", { name: "reader" });
  accepted = await post(`192.0.2.${attempt + 3}`, "/login", { name: `reader${attempt}` }, jar);
  signedIn = await post(ip, "/login", { name: "reader" }, jar);
  if (site === "knowledge-base") searches = await statuses(61, () => get(ip, "/api/search?q=cache"));
  if (site === "law") {
    favorites = await statuses(60, () => post(ip, "/favorites/toggle", {}, jar));
    // A logged-in reader has the same counter even after changing IP.
    favorites.push((await post("192.0.2.10", "/favorites/toggle", { slug: "kenpo", num: "1" }, jar)).status);
  }
  if (started === minute()) break;
}

await test(`${site}: 30 logins from one IP, and then 429 without a cookie`, () => {
  assert.deepEqual(logins, Array(30).fill(422));
  assert.equal(refused.status, 429);
  assert.equal(refused.cookies.size, 0);
});
await test(`${site}: another IP logs in`, () => {
  assert.equal(accepted.status, 303);
  assert.ok(accepted.cookies.size > 0);
});
await test(`${site}: signed in as a new user, the refused IP is still refused`, () => {
  assert.equal(signedIn.status, 429);
  assert.equal(signedIn.cookies.size, 0);
});
if (site === "knowledge-base") {
  await test("60 searches from one IP, and then 429", () => assert.deepEqual(searches, [...Array(60).fill(200), 429]));
}
if (site === "law") {
  await test("60 changes to favorites by one reader, and then 429", () => assert.deepEqual(favorites, [...Array(60).fill(400), 429]));
}
