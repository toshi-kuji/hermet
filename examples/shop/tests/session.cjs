// Checks sessions (plan 7.3, D9).
//  1. A name-only cookie (the former demo_user) or a fake ID that only looks valid does not count as logged in
//  2. The login Set-Cookie has __Host-, HttpOnly, Secure, SameSite=Lax, and an expiry; the value carries the session's
//     expiry, signed with the rest
//  3. The session is read by the cookie's ID, and pages for the member type (VIP) can be entered
//  4. Logging in again creates a new ID, and the old ID stops working
//  5. After logout, that ID stops working (in production KV, the deletion can take up to about 60 seconds to reach the world; the test prints how long it took)
//
//  6. The admin can revoke all of a user's sessions (when ADMIN_NAME is set)
//  7. The admin's own sessions are revoked by the user ID @admin, not by the secret name
//
// Usage: ADMIN_NAME=<admin name> node tests/session.cjs [URL]
const { execFileSync } = require("child_process");

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");

function req(method, path, cookie, body) {
  const args = ["-sS", "-i", "-X", method, base + path, "-H", "accept-encoding: identity"];
  if (cookie) args.push("-H", `cookie: ${cookie}`);
  if (body) args.push("-H", "content-type: application/x-www-form-urlencoded", "-H", "sec-fetch-site: same-origin", "--data", body);
  const out = execFileSync("curl", args, { encoding: "utf8" }).replace(/^HTTP\/[\d.]+ 200 Connection established\r\n(?:.*\r\n)*?\r\n/i, "");
  const head = out.slice(0, out.indexOf("\r\n\r\n"));
  return { status: Number(head.split(" ")[1]), location: (head.match(/^location: (.*)$/im) || [])[1]?.trim(), setCookie: (head.match(/^set-cookie: (.*)$/im) || [])[1]?.trim() };
}
const login = (name, cookie) => req("POST", "/login", cookie, `name=${name}&next=%2Fabout`);
const pair = (setCookie) => setCookie.split(";")[0];
const wait = (ms) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
// Whether this cookie can enter /vip (if not, a 302 to the login page)
const vipStatus = (cookie) => req("GET", "/vip", cookie).status;
// Wait until it can no longer enter (up to 90 seconds). Returns how many seconds it took
const untilGone = (cookie) => {
  const started = Date.now();
  while (Date.now() - started < 90_000) {
    if (vipStatus(cookie) === 302) return Math.round((Date.now() - started) / 1000);
    wait(3000);
  }
  return null;
};

const checks = [];
const check = (name, pass, detail) => { checks.push(pass); console.log(`${pass ? "OK  " : "NG  "} ${name}${detail !== undefined ? "  " + JSON.stringify(detail) : ""}`); };

check("A name-only cookie (demo_user=vip) does not count as logged in", vipStatus("demo_user=vip") === 302);
const A22 = "AAAAAAAAAAAAAAAAAAAAAA";
check("A fake value that only looks valid does not count as logged in either",
  [`${A22}.${A22}.1.${A22}`, `${A22}.${A22}.2.${A22}`, `${A22}.${A22}.1.4102444800.${A22}`, `${A22}.${A22}`, A22].every((value) => vipStatus(`__Host-hermet-session=${value}`) === 302));

const first = login("vip");
const sc = first.setCookie || "";
check("The login Set-Cookie has __Host-, HttpOnly, Secure, SameSite=Lax, and an expiry",
  first.status === 303 && /^__Host-hermet-session=[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{22}\.[1-9][0-9]{0,3}\.[1-9][0-9]{0,11}\.[A-Za-z0-9_-]{22};/.test(sc) && /HttpOnly/.test(sc) && /Secure/.test(sc) && /SameSite=Lax/.test(sc) && /Max-Age=\d+/.test(sc) && /Path=\//.test(sc),
  sc.replace(/=[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{22}\.[0-9]+\.[0-9]+\.[A-Za-z0-9_-]{22}/, "=…"));
const c1 = pair(sc);
// The value is the site's own only as a whole: the MAC is over the tag, the ID, the key number and the expiry
{
  const [tag, id, key, expires, mac] = c1.split("=")[1].split(".");
  const other = (text) => (text.endsWith("A") ? text.slice(0, -1) + "B" : text.slice(0, -1) + "A");
  const forged = {
    "another MAC": [tag, id, key, expires, other(mac)],
    "another ID": [tag, other(id), key, expires, mac],
    "another tag": [other(tag), id, key, expires, mac],
    "another key number": [tag, id, String(Number(key) + 1), expires, mac],
    "a later expiry": [tag, id, key, String(Number(expires) + 86400), mac],
    "no expiry (the form of before, with this MAC)": [tag, id, key, mac],
    "no MAC": [tag, id],
  };
  const got = Object.fromEntries(Object.entries(forged).map(([what, parts]) => [what, vipStatus(`__Host-hermet-session=${parts.join(".")}`)]));
  check("The login's cookie with one part changed, or without its expiry or MAC, does not count as logged in", Object.values(got).every((status) => status === 302) && vipStatus(c1) === 200, got);
  check("The expiry the cookie carries is the session's: about the Max-Age from now", Math.abs(Number(expires) - (Math.floor(Date.now() / 1000) + Number((sc.match(/Max-Age=(\d+)/) || [])[1]))) <= 5, { expires, maxAge: (sc.match(/Max-Age=(\d+)/) || [])[1] });
}
check("That ID can enter the VIP-only page", vipStatus(c1) === 200);

const second = login("vip", c1);
const c2 = pair(second.setCookie || "");
check("Logging in again creates a new ID", c2 !== c1 && vipStatus(c2) === 200);
const rotated = untilGone(c1);
check("The old ID stops working", rotated !== null, { seconds: rotated });

const out = req("POST", "/logout", c2, "x=1");
check("Logout returns a Set-Cookie that deletes the cookie", out.status === 303 && /^__Host-hermet-session=;/.test(out.setCookie || "") && /Max-Age=0/.test(out.setCookie || ""));
const gone = untilGone(c2);
check("The logged-out ID stops working", gone !== null, { seconds: gone });

// 6. The admin revokes all of a user's sessions (revoke_user; D37). Sessions from two logins both stop working
const admin = process.env.ADMIN_NAME;
if (admin) {
  const who = `rv-${Date.now().toString(36)}`;
  // Only the name vip can enter /vip, so access is checked on the members page
  const membersStatus = (cookie) => req("GET", "/members", cookie).status;
  const a = pair(login(who).setCookie || "");
  const b = pair(login(who).setCookie || "");
  const adminCookie = pair(login(admin).setCookie || "");
  const before = [membersStatus(a), membersStatus(b)];
  const r = req("POST", "/admin/purge", adminCookie, `scope=revoke&user=${who}`);
  const started = Date.now();
  let after = [];
  while (Date.now() - started < 90_000) {
    after = [membersStatus(a), membersStatus(b)];
    if (after.every((s) => s === 302)) break;
    wait(3000);
  }
  check("When the admin revokes, both of the user's sessions stop working", before.join() === "200,200" && r.location?.includes("revoked=1") && after.join() === "302,302",
    { before, revoke: r.location?.replace(/^https?:\/\/[^/]+/, ""), after, seconds: Math.round((Date.now() - started) / 1000) });
  // 7. The administrator's own sessions are revoked by the ID @admin (the ID is not the secret name)
  const second = pair(login(admin).setCookie || "");
  const purge = (cookie) => req("POST", "/admin/purge", cookie, "scope=nothing").status;
  const adminBefore = [purge(adminCookie), purge(second)];
  const byName = req("POST", "/admin/purge", adminCookie, `scope=revoke&user=${admin}`);
  const stillIn = purge(second);
  const own = req("POST", "/admin/purge", adminCookie, "scope=revoke&user=%40admin");
  const began = Date.now();
  let adminAfter = [];
  while (Date.now() - began < 90_000) {
    adminAfter = [purge(adminCookie), purge(second)];
    if (adminAfter.every((s) => s === 401)) break;
    wait(3000);
  }
  // 400 = signed in as the administrator (the scope is unknown); 401 = not signed in as the administrator
  check("The admin revokes the admin's own sessions with the ID @admin (the secret name is refused: 400, nothing revoked or stored)",
    adminBefore.join() === "400,400" && byName.status === 400 && stillIn === 400 && own.location?.includes("revoked=1") && adminAfter.join() === "401,401",
    { before: adminBefore, afterName: stillIn, after: adminAfter, seconds: Math.round((Date.now() - began) / 1000) });
} else {
  console.log("(no ADMIN_NAME, so the revocation check is skipped)");
}

console.log(`url: ${base}`);
process.exit(checks.every(Boolean) ? 0 : 1);
