// HEAD does not start Islands (it sends no body). The decisions (only_for, status) are the same as for GET.
// The sample's "recently viewed" Island adds history rows to D1, so the test counts rows in D1 directly to confirm HEAD adds none.
//
// Usage: node tests/head.mjs [http://127.0.0.1:8788] (reads the D1 of the running hermet dev locally, or the production D1 for a production URL)
import { execFileSync } from "node:child_process";
import { openStore } from "./store.mjs";

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");
const store = openStore(base);
const user = `head-${Date.now().toString(36)}`;

function curl(args) {
  const out = execFileSync("curl", ["-sS", "-i", ...args], { encoding: "utf8" }).replace(/^HTTP\/[\d.]+ 200 Connection established\r\n(?:.*\r\n)*?\r\n/i, "");
  const head = out.slice(0, out.indexOf("\r\n\r\n"));
  return { status: Number(head.split(" ")[1]), location: (head.match(/^location: (.*)$/im) || [])[1]?.trim(), cookie: (head.match(/^set-cookie: (__Host-hermet-session=[^;]+)/im) || [])[1] };
}
const views = () => store.count(`SELECT count(*) AS n FROM recent_views WHERE user_id = '${user}'`);

const cookie = curl(["-X", "POST", base + "/login", "-H", "content-type: application/x-www-form-urlencoded", "-H", "sec-fetch-site: same-origin", "--data", `name=${user}&next=%2Fabout`]).cookie;
// Products that exist: the local database has the 6 of the migrations, production has more
const [viewed, headed] = store.local ? [1, 2] : [45, 46];
const before = views();
const get = curl([base + `/products/${viewed}`, "-H", `cookie: ${cookie}`]);
const afterGet = views();
const heads = [1, 2, 3].map(() => curl(["-I", base + `/products/${headed}`, "-H", `cookie: ${cookie}`]).status);
const afterHead = views();
const guestHead = curl(["-I", base + "/members"]);

const checks = [
  ["GET adds one row to the recently-viewed history (the Island runs)", get.status === 200 && afterGet === before + 1],
  ["HEAD returns 200", heads.every((s) => s === 200)],
  ["Three HEADs add no history (Islands are not started)", afterHead === afterGet],
  ["With HEAD too, members-only pages send guests to the login page (the only_for decision is the same)", guestHead.status === 302 && guestHead.location === "/login?next=/members"],
];
let ok = true;
for (const [name, pass] of checks) { console.log(`${pass ? "OK  " : "NG  "} ${name}`); ok &&= pass; }
console.log(JSON.stringify({ before, afterGet, heads, afterHead, guestHead: guestHead.status }));
process.exit(ok ? 0 : 1);
