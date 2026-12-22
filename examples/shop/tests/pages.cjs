// Checks that every page renders, and the path safeguards (plan 7.2, 7.4, 8.4).
//  1. Every manifest page renders with 200 (the Shared Renderer returns 500 for a page whose Server Island placeholders and registrations do not match)
//  2. A path with differently written %xx gets a 308 to the normalized form (so the same page is not cached twice)
//  3. Production only: a page whose path contains , can be purged with Purge::Page (previously the path tag was dropped and it could not be purged)
//
// Usage: ADMIN_NAME=<admin name> node tests/pages.cjs [URL]
const { execFileSync } = require("child_process");

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");
const local = base.startsWith("http://127.0.0.1");
const admin = process.env.ADMIN_NAME;

// Really log in (POST /login) and keep the session cookie. Once per user
const sessions = {};
function sessionOf(user) {
  if (!sessions[user]) {
    const out = execFileSync("curl", ["-sS", "-i", "-X", "POST", base + "/login", "-H", "content-type: application/x-www-form-urlencoded",
      "-H", "sec-fetch-site: same-origin", "--data", `name=${encodeURIComponent(user)}&next=%2Fabout`], { encoding: "utf8" });
    const m = out.match(/^set-cookie: (__Host-hermet-session=[^;]+)/im);
    if (!m) throw new Error(`could not log in (${user}): ${out.slice(0, 300)}`);
    sessions[user] = m[1];
  }
  return sessions[user];
}

function get(path, user, method = "GET", body) {
  const args = ["-sS", "-i", "-H", "accept-encoding: identity", "-X", method, base + path];
  if (user) args.push("-H", `cookie: ${sessionOf(user)}`);
  if (body) args.push("-H", "content-type: application/x-www-form-urlencoded", "-H", "sec-fetch-site: same-origin", "--data", body);
  const out = execFileSync("curl", args, { encoding: "utf8" }).replace(/^HTTP\/[\d.]+ 200 Connection established\r\n(?:.*\r\n)*?\r\n/i, "");
  const head = out.slice(0, out.indexOf("\r\n\r\n"));
  const header = (name) => (head.match(new RegExp(`^${name}: (.*)$`, "im")) || [])[1]?.trim();
  return { status: Number(head.split(" ")[1]), location: header("location"), cache: header("x-hermet-shared-renderer-cache"), colo: (header("cf-ray") || "").split("-").pop() };
}

const checks = [];
// Purge is rate limited (5 per minute; plan 7.4). If refused, the cache checks are meaningless, so stop clearly
const purged = (r) => {
  if (r.location && /purge=(limited|queued)/.test(r.location)) { console.error("purge was refused by the rate limit. Wait about a minute and run again"); process.exit(3); }
  return r.status === 303 && (r.location || "").includes("purge=done");
};
// A purge has not necessarily reached every data center when the call returns (it spreads with Instant Purge; plan 7.4).
// Reading a distant data center right away can still return stale content, so wait a little
const settle = () => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 2000);
const check = (name, pass, detail) => { checks.push(pass); console.log(`${pass ? "OK  " : "NG  "} ${name}${detail ? "  " + JSON.stringify(detail) : ""}`); };

const pages = [
  ["/about"], ["/login"], ["/cart"], ["/maintenance"], ["/products"], ["/products/1"],
  ["/members", "alice"], ["/vip", "vip"], ["/offers", "alice"], ["/offers", "vip"],
];
const statuses = pages.map(([path, user]) => [path + (user ? ` (${user})` : ""), get(path, user).status]);
check("Every manifest page renders with 200", statuses.every(([, s]) => s === 200), statuses.filter(([, s]) => s !== 200));

// A path not in the manifest is 404, and a GET to a form-only path is 405. Both carry the Gate's standard headers (chapter 12)
const headOf = (path) => {
  const out = execFileSync("curl", ["-sS", "-i", base + path], { encoding: "utf8" }).replace(/^HTTP\/[\d.]+ 200 Connection established\r\n(?:.*\r\n)*?\r\n/i, "");
  const head = out.slice(0, out.indexOf("\r\n\r\n"));
  const h = (n) => (head.match(new RegExp(`^${n}: (.*)$`, "im")) || [])[1]?.trim();
  return { status: Number(head.split(" ")[1]), nosniff: h("x-content-type-options"), cc: h("cache-control"), allow: h("allow") };
};
const missing = headOf("/no-such-page");
const formOnly = headOf("/cart/add");
check("A path not in the manifest is 404 with nosniff and no-store", missing.status === 404 && missing.nosniff === "nosniff" && missing.cc === "no-store", missing);
check("A GET to a form-only path is 405 (Allow: POST)", formOnly.status === 405 && formOnly.allow === "POST" && formOnly.nosniff === "nosniff", formOnly);

// Trusted HTML (D29): the product details are output as HTML
const detailsHtml = execFileSync("curl", ["-sS", "-H", "accept-encoding: identity", base + "/products/1"], { encoding: "utf8" });
check("The product details (trusted HTML) are output as HTML", detailsHtml.includes('<div class="details" data-v12="details"><h2 id="c-taste">Taste</h2>') && detailsHtml.includes("<strong>goes well with milk</strong>"));

const digit = get("/products/%31");
const lower = get("/a/%e3%81%82");
check("%xx is normalized with a 308 (%31 → 1, %e3 → %E3)", digit.status === 308 && digit.location?.endsWith("/products/1") && lower.status === 308 && lower.location?.endsWith("/a/%E3%81%82"), { digit, lower });

if (!local) {
  if (!admin) { console.error("pass ADMIN_NAME as an environment variable"); process.exit(2); }
  // The 404 of a missing product is also cached for not_found_ttl. With a path containing ",", check cached → purge → gone.
  // Requests reach several data centers, so check that the data center that served the HIT returns a MISS after the purge
  // (the purge takes from a few seconds to over ten seconds to arrive; V16)
  const id = `no,such-${Date.now().toString(36)}`;
  const path = `/products/${id}`;
  const before = [];
  for (let i = 0; i < 12 && !before.some((r) => r.cache === "HIT"); i++) before.push(get(path));
  const hit = before.find((r) => r.cache === "HIT");
  const purge = get("/admin/purge", admin, "POST", `scope=product&product_id=${encodeURIComponent(id)}`);
  purged(purge);
  const started = Date.now();
  let after = null;
  while (hit && Date.now() - started < 60_000) {
    const r = get(path);
    if (r.colo === hit.colo && r.cache === "MISS") { after = r; break; }
    Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 1000);
  }
  check("A page whose path contains , can be purged with Purge::Page (the data center that served the HIT returns a MISS after the purge)", before[0].status === 404 && !!hit && purged(purge) && !!after,
    { before: before.map((r) => r.cache + "/" + r.colo), purge: purge.status, after: after && after.colo, seconds: Math.round((Date.now() - started) / 1000) });
}

console.log(`url: ${base}`);
process.exit(checks.every(Boolean) ? 0 : 1);
