// Checks the race between logout and a concurrent settings save (plan 7.3).
// A settings save reads the session and then writes it back. If a logout finishes in between, the deleted session gets written back.
// A real race cannot be timed on purpose, so the test writes the state "the session was written back unchanged after logout" directly to KV
// and checks that the old ID is still refused afterwards (acceptance criterion).
//
// Usage: node tests/session-race.mjs [http://127.0.0.1:8788]
//   Locally, run with hermet dev running (its KV). With a production URL, it writes to the production KV.
import { execFileSync } from "node:child_process";
import { openStore } from "./store.mjs";

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");

function curl(args) {
  const out = execFileSync("curl", ["-sS", "-i", ...args], { encoding: "utf8" }).replace(/^HTTP\/[\d.]+ 200 Connection established\r\n(?:.*\r\n)*?\r\n/i, "");
  const head = out.slice(0, out.indexOf("\r\n\r\n"));
  return {
    status: Number(head.split(" ")[1]),
    location: (head.match(/^location: (.*)$/im) || [])[1]?.trim(),
    cookie: (head.match(/^set-cookie: (__Host-hermet-session=[^;]*)/im) || [])[1],
    colo: ((head.match(/^cf-ray: (.*)$/im) || [])[1] || "").trim().split("-").pop() || "local",
  };
}
const post = (path, body, cookie) => curl(["-X", "POST", base + path, "-H", "content-type: application/x-www-form-urlencoded", "-H", "sec-fetch-site: same-origin", ...(cookie ? ["-H", `cookie: ${cookie}`] : []), "--data", body]);
const kv = openStore(base).kv;

const checks = [];
const check = (name, pass, detail) => { checks.push(pass); console.log(`${pass ? "OK  " : "NG  "} ${name}${detail ? "  " + JSON.stringify(detail) : ""}`); };

const cookie = post("/login", `name=race-${Date.now().toString(36)}&next=%2Fabout`).cookie;
// The cookie is "user tag.session ID" (plan 7.3). The KV key uses the session ID part
const id = cookie.split("=")[1].split(".")[1];
const members = () => curl([base + "/members", "-H", `cookie: ${cookie}`]);
check("The logged-in ID can enter the members page", members().status === 200);

// The contents the settings save would have read (the session before logout)
const stored = kv.get(`session:${id}`).trim();
check("The session is in KV", stored.startsWith("{"), { length: stored.length });

const out = post("/logout", "", cookie);
check("Can log out (303 and a Set-Cookie that deletes the cookie)", out.status === 303 && out.cookie === "__Host-hermet-session=");
// Right after logout, the settings save writes the session back unchanged (the result of the race)
kv.put(`session:${id}`, stored, 600);
// KV caches reads per location, so the old ID may pass until the logout marker arrives (plan 7.3; a separate limitation).
// Poll every 5 seconds, for up to 90 seconds, until it arrives
const started = Date.now();
let refused = false;
while (Date.now() - started < 90_000) {
  if (members().status === 302) { refused = true; break; }
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 5000);
}
const waited = Math.round((Date.now() - started) / 1000);
check("Even if the session is written back, the old ID is refused once the logout marker arrives (302 to the login page)", refused, { waited });
const still = kv.get(`session:${id}`).trim();
// Check 10 times, every 2 seconds. Requests reach several locations (colos), and the marker arrives at a different time in each (plan 7.3), so
// check per location: once a location refuses the ID, it keeps refusing it (the write-back does not revive it)
const again = [];
for (let i = 0; i < 10; i++) { const r = members(); again.push(`${r.status}/${r.colo}`); Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 2000); }
const revived = Object.entries(again.reduce((m, x) => { const [st, colo] = x.split("/"); (m[colo] ||= []).push(Number(st)); return m; }, {}))
  .filter(([, list]) => list.indexOf(302) !== -1 && list.slice(list.indexOf(302)).some((st) => st === 200));
check("Even with the written-back session still in KV, a location that refused the ID keeps refusing it", still.startsWith("{") && revived.length === 0 && again.filter((x) => x.startsWith("302")).length >= 8, { again });
const setAfter = post("/settings/list", "list=in-stock", cookie);
check("The old ID cannot save settings either (401)", setAfter.status === 401, { status: setAfter.status });

kv.delete(`session:${id}`);
console.log(`url: ${base}`);
process.exit(checks.every(Boolean) ? 0 : 1);
