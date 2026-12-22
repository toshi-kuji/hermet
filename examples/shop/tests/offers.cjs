// Checks the per-member-type Shared Renderers (plan 7.3, P6 in 5.7, V13).
//  1. Guests are sent from /offers to the login page (only_for)
//  2. REGULAR and VIP get different HTML
//  3. Production only: a purge (by URL and by tag) removes both member types' entries. Also measures how long it takes to reach the world
//  4. Production only: users of the same type share the same HTML. Different types are stored separately
// The cache is per data center (colo), so 3 and 4 are checked per (colo, member type) pair.
//
// Usage: ADMIN_NAME=<admin name> node tests/offers.cjs [http://127.0.0.1:8788]
//   Locally, put ADMIN_NAME=<admin name> in .dev.vars and run hermet dev --port 8788
// With a production URL, it also checks caching and purge (not checked locally).
const { execFileSync } = require("child_process");

// The admin name is the one passed as a secret (ADMIN_NAME) at deploy time. The test takes it from an environment variable
const admin = process.env.ADMIN_NAME;
if (!admin) { console.error("pass ADMIN_NAME as an environment variable"); process.exit(2); }
const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");
const local = base.startsWith("http://127.0.0.1");

// Fetch with curl (it can use the proxy and the no-compression setting as is)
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
  // Through a proxy, a CONNECT response (200 Connection established) comes first, so strip it
  const out = execFileSync("curl", args, { encoding: "utf8" }).replace(/^HTTP\/[\d.]+ 200 Connection established\r\n(?:.*\r\n)*?\r\n/i, "");
  const at = out.indexOf("\r\n\r\n");
  const head = out.slice(0, at);
  const status = Number(head.split(" ")[1]);
  const header = (name) => (head.match(new RegExp(`^${name}: (.*)$`, "im")) || [])[1]?.trim();
  const html = out.slice(at + 4);
  return {
    status,
    location: header("location"),
    date: header("date"),
    cache: header("x-hermet-shared-renderer-cache"),
    colo: (header("cf-ray") || "").split("-").pop(),
    offers: (html.match(/data-offers="([a-z]+)"/) || [])[1],
    at: (html.match(/data-rendered-at="([^"]+)"/) || [])[1],
  };
}

const checks = [];
// Purge is rate limited (5 per minute; plan 7.4). If refused, the cache checks are meaningless, so stop clearly
const purged = (r) => {
  if (r.location && /purge=(limited|queued)/.test(r.location)) { console.error("purge was refused by the rate limit. Wait about a minute and run again"); process.exit(3); }
  return r.status === 303 && (r.location || "").includes("purge=done");
};

const check = (name, pass, detail) => { checks.push([name, pass]); console.log(`${pass ? "OK  " : "NG  "} ${name}${detail ? "  " + JSON.stringify(detail) : ""}`); };

const asAdminWord = get("/admin/purge", "admin", "POST", "scope=offers");
const asGuest = get("/admin/purge", undefined, "POST", "scope=offers");
check("The name \"admin\" and guests cannot purge (401)", asAdminWord.status === 401 && asGuest.status === 401, { admin: asAdminWord.status, guest: asGuest.status });

const guest = get("/offers");
check("Guests are sent from /offers to the login page", guest.status === 302 && guest.location === "/login?next=/offers", guest);
const alice = get("/offers", "alice");
const vip = get("/offers", "vip");
check("REGULAR sees the REGULAR offers", alice.status === 200 && alice.offers === "regular", alice);
check("VIP sees the VIP offers", vip.status === 200 && vip.offers === "vip", vip);

if (!local) {
  // The cache exists per data center (colo). Requests can reach several colos, so check per (colo, member type) pair.
  // Purge spreads worldwide with Instant Purge, but it has not necessarily reached every colo when the call returns (in production, one colo
  // still returned stale content 2 seconds later). So instead of "is the first one a MISS", check "after the purge, is only content rendered after the purge
  // returned, and how many seconds did that take". The render time and the purge time are both compared on Cloudflare's clock.
  const users = [["alice", "regular"], ["bob", "regular"], ["vip", "vip"], ["vip", "vip"]];
  const round = () => {
    const seen = {};
    for (let i = 0; i < 3; i++) {
      for (const [user, kind] of users) {
        const r = get("/offers", user);
        (seen[`${r.colo}/${kind}`] ||= []).push({ user, cache: r.cache, at: Date.parse(r.at.replace(/ \(.*\)$/, "")), offers: r.offers, kind });
      }
    }
    return seen;
  };
  const all = (seen) => Object.values(seen).flat();
  const brief = (seen) => Object.fromEntries(Object.entries(seen).map(([k, l]) => [k, l.map((r) => r.cache[0]).join("")]));
  // After the purge, poll every 5 seconds until nothing stale is returned (up to 60 seconds)
  const untilFresh = (purgeAt) => {
    const started = Date.now();
    let seen, stale, rounds = 0;
    for (let i = 0; i < 12; i++) {
      rounds++;
      seen = round();
      stale = all(seen).filter((r) => r.at < purgeAt);
      if (stale.length === 0) break;
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 5000);
    }
    return { seen, stale: stale.length, rounds, waited: Math.round((Date.now() - started) / 1000) };
  };
  const sharedInGroups = (seen) => Object.values(seen).every((l) => l.every((r) => r.at === l[l.length - 1].at || r.cache === "MISS"));

  const p0 = get("/admin/purge", admin, "POST", "scope=offers");
  purged(p0);
  const t0 = untilFresh(Date.parse(p0.date));
  check("After a tag purge, every colo returns only content rendered after the purge (within 60 seconds)", purged(p0) && t0.stale === 0, { rounds: t0.rounds, waited: t0.waited, groups: brief(t0.seen) });
  check("The same colo and member type share the same HTML. REGULAR and VIP are stored separately", sharedInGroups(t0.seen) && all(t0.seen).every((r) => r.offers === r.kind));
  check("Different users (alice and bob) share the REGULAR HTML", Object.entries(t0.seen).some(([k, l]) => k.endsWith("/regular") && l.some((r) => r.cache === "HIT" && r.user === "bob")));

  // Purge by URL (Purge::Page). Checks that both member types' entries carry the path tag
  const p1 = get("/admin/purge", admin, "POST", "scope=offers-page");
  purged(p1);
  const t1 = untilFresh(Date.parse(p1.date));
  check("A URL purge removes both REGULAR and VIP (within 60 seconds)", purged(p1) && t1.stale === 0, { rounds: t1.rounds, waited: t1.waited, groups: brief(t1.seen) });
}

console.log(`url: ${base}`);
process.exit(checks.every(([, pass]) => pass) ? 0 : 1);
