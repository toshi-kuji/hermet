// When the configured TTL is shortened, do earlier sessions also expire at the new length? (plan 7.3)
// The shop's setting is 7 days. The test writes "a session created 8 days ago under a 30-day setting" (its stored expiry is still 22 days away) directly to KV
// and checks that it is refused. If it were accepted, it would outlive the revocation marker (which expires with the current 7-day TTL) and come back to life after revocation.
//
// It also checks that a session from an earlier version, without the protection version (v), is refused even before it expires (plan 7.3).
//
// Usage: node tests/session-ttl.mjs [http://127.0.0.1:8788] (writes to the KV of the running hermet dev locally, or the production KV for a production URL)
import { execFileSync } from "node:child_process";
import { openStore } from "./store.mjs";

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");
const kv = openStore(base).kv;
function curl(args) {
  const out = execFileSync("curl", ["-sS", "-i", ...args], { encoding: "utf8" }).replace(/^HTTP\/[\d.]+ 200 Connection established\r\n(?:.*\r\n)*?\r\n/i, "");
  const head = out.slice(0, out.indexOf("\r\n\r\n"));
  return { status: Number(head.split(" ")[1]), cookie: (head.match(/^set-cookie: (__Host-hermet-session=[^;]+)/im) || [])[1] };
}

const login = () => curl(["-X", "POST", base + "/login", "-H", "content-type: application/x-www-form-urlencoded", "-H", "sec-fetch-site: same-origin", "--data", `name=ttl-${Date.now().toString(36)}&next=%2Fabout`]).cookie;
const cookie = login();
const id = cookie.split("=")[1].split(".")[1];
const members = (c = cookie) => curl([base + "/members", "-H", `cookie: ${c}`]).status;
const fresh = members();

// Turn it into a session created 8 days ago under a 30-day setting
const stored = JSON.parse(kv.get(`session:${id}`));
const day = 24 * 3600;
const now = Math.floor(Date.now() / 1000);
stored.created = (now - 8 * day) * 1000;
stored.expires = now + 22 * day;
kv.put(`session:${id}`, JSON.stringify(stored), 22 * day);

// KV caches reads per location, so wait up to 90 seconds for the change to arrive
const started = Date.now();
let status = members();
while (status !== 302 && Date.now() - started < 90_000) {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 5000);
  status = members();
}
kv.delete(`session:${id}`);

// A session from an earlier version: remove the protection version (v). The expiry is within the current setting (just created)
const old = login();
const oldId = old.split("=")[1].split(".")[1];
const oldFresh = members(old);
const oldStored = JSON.parse(kv.get(`session:${oldId}`));
const version = oldStored.v;
delete oldStored.v;
kv.put(`session:${oldId}`, JSON.stringify(oldStored), 7 * day);
const oldStarted = Date.now();
let oldStatus = members(old);
while (oldStatus !== 302 && Date.now() - oldStarted < 90_000) {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 5000);
  oldStatus = members(old);
}
kv.delete(`session:${oldId}`);

const checks = [
  ["A newly created session passes", fresh === 200],
  ["A session created 8 days ago under a 30-day setting expires under the current setting (7 days) and is refused", status === 302],
  [`A newly created session has the protection version (v = ${version})`, oldFresh === 200 && Number.isInteger(version) && version >= 2],
  ["A session from an earlier version without the protection version is refused even before it expires", oldStatus === 302],
];
let ok = true;
for (const [n, pass] of checks) { console.log(`${pass ? "OK  " : "NG  "} ${n}`); ok &&= pass; }
console.log(JSON.stringify({ fresh, status, version, oldStatus, oldWaited: Math.round((Date.now() - oldStarted) / 1000) }));
process.exit(ok ? 0 : 1);
