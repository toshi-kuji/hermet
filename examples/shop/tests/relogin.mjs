// "Log out of other devices and log in" (start right after revoke_user in the same handler; plan 7.3, D37).
// The new session is not revoked even if it lands in the same millisecond as the revocation marker. The old session is refused once the marker arrives.
//
// Usage: node tests/relogin.mjs [http://127.0.0.1:8788]
import { execFileSync } from "node:child_process";
import { openStore } from "./store.mjs";

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");
const sleep = (ms) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
function curl(args) {
  const out = execFileSync("curl", ["-sS", "-i", ...args], { encoding: "utf8" }).replace(/^HTTP\/[\d.]+ 200 Connection established\r\n(?:.*\r\n)*?\r\n/i, "");
  const head = out.slice(0, out.indexOf("\r\n\r\n"));
  return { status: Number(head.split(" ")[1]), cookie: (head.match(/^set-cookie: (__Host-hermet-session=[^;]+)/im) || [])[1] };
}
const login = (name, extra = "") => curl(["-X", "POST", base + "/login", "-H", "content-type: application/x-www-form-urlencoded", "-H", "sec-fetch-site: same-origin", "--data", `name=${name}&next=%2Fabout${extra}`]).cookie;
const members = (cookie) => curl([base + "/members", "-H", `cookie: ${cookie}`]).status;

const name = `relogin-${Date.now().toString(36)}`;
const first = login(name);
const okFirst = members(first) === 200;
const second = login(name, "&logout_others=1");

// Poll every 3 seconds, for up to 90 seconds, until the old session is refused (the marker arrives). Meanwhile, does the new session keep passing?
const started = Date.now();
const seconds = [];
let firstRefused = false;
while (Date.now() - started < 90_000) {
  seconds.push(members(second));
  if (members(first) === 302) { firstRefused = true; break; }
  sleep(3000);
}
const after = [1, 2, 3, 4, 5].map(() => { sleep(1000); return members(second); });

// Swap the cookie's user tag for another user's tag (an attempt to dodge the revocation marker). The cookie's MAC is over the tag
// and the ID, so the value is not one the site issued, and it is refused before anything is read
const other = login(`${name}-other`);
const swapped = `__Host-hermet-session=${[other.split("=")[1].split(".")[0], ...second.split("=")[1].split(".").slice(1)].join(".")}`;
const swappedStatus = members(swapped);

// The revocation marker (revoked:<user tag>) lasts for the maximum (400 days), not the configured TTL (7 days) (plan 7.3)
const tag = second.split("=")[1].split(".")[0];
const store = openStore(base);
let markerDays = null;
try {
  const listed = store.kv.list(`revoked:${tag}`);
  if (listed[0]?.expiration) markerDays = Math.round((listed[0].expiration - Date.now() / 1000) / 86400);
} catch (e) { markerDays = `error: ${e.message.split("\n")[0]}`; }

const checks = [
  ["After the first login, the members page can be entered", okFirst],
  ["The new session from logging in again with \"Log out of other devices\" passes right away and afterwards", [...seconds, ...after].every((s) => s === 200)],
  ["The old session is refused once the revocation marker arrives", firstRefused],
  ["A cookie whose user tag was swapped for another user's is refused", swappedStatus === 302],
  [`The revocation marker lasts for the maximum of 400 days (${markerDays} days)`, markerDays === 400],
];
let ok = true;
for (const [n, pass] of checks) { console.log(`${pass ? "OK  " : "NG  "} ${n}`); ok &&= pass; }
console.log(JSON.stringify({ waited: Math.round((Date.now() - started) / 1000), seconds, after }));
process.exit(ok ? 0 : 1);
