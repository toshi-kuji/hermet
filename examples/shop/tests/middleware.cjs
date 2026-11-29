// Checks the middleware (plan 5.6).
//  1. Requests probing for other admin pages (/wp-login.php and so on) get 404 without reaching the App
//  2. Every response has the header the middleware adds (permissions-policy). Hermet's headers (CSP and so on) are unchanged
//  3. During maintenance (MAINTENANCE=on), every page is a 302 to /maintenance. /maintenance itself is served as a manifest page
//     A form submit (a navigation) gets 303. Writes that are not navigations, such as fetch(), get 503 instead of a redirect (plan 5.6)
//  4. GET and HEAD of the top page (/) are a 302 to /products (an example of a fixed redirect). During maintenance, /maintenance wins
//
// Usage: node tests/middleware.cjs [URL] [maintenance]
//   To check maintenance mode, put MAINTENANCE=on in .dev.vars, run hermet dev --port 8788 and pass maintenance as the second argument
const { execFileSync } = require("child_process");

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");
const maintenanceMode = process.argv[3] === "maintenance";

function get(path, method = "GET", extra = []) {
  const args = ["-sS", "-i", "-H", "accept-encoding: identity", "-X", method, base + path, ...extra];
  if (method === "POST") args.push("-H", "content-type: application/x-www-form-urlencoded", "-H", "sec-fetch-site: same-origin", "--data", "product_id=1");
  const out = execFileSync("curl", args, { encoding: "utf8" }).replace(/^HTTP\/[\d.]+ 200 Connection established\r\n(?:.*\r\n)*?\r\n/i, "");
  const at = out.indexOf("\r\n\r\n");
  const head = out.slice(0, at);
  const header = (name) => (head.match(new RegExp(`^${name}: (.*)$`, "im")) || [])[1]?.trim();
  return {
    status: Number(head.split(" ")[1]),
    body: out.slice(at + 4),
    location: header("location"),
    pp: header("permissions-policy"),
    csp: header("content-security-policy"),
    cc: header("cache-control"),
  };
}

const checks = [];
const check = (name, pass, detail) => { checks.push(pass); console.log(`${pass ? "OK  " : "NG  "} ${name}${detail ? "  " + JSON.stringify(detail) : ""}`); };
const PP = "camera=(), microphone=(), geolocation=()";

if (!maintenanceMode) {
  const scan = get("/wp-login.php");
  const env = get("/.env");
  check("/wp-login.php and /.env are 404 (with Hermet's short fixed body)", scan.status === 404 && scan.body === "Not Found" && env.status === 404, { scan: scan.status, body: scan.body, env: env.status });
  const about = get("/about");
  check("Ordinary pages get permissions-policy", about.status === 200 && about.pp === PP, { status: about.status, pp: about.pp });
  check("Hermet's headers (CSP, Cache-Control) are unchanged", !!about.csp && about.csp.includes("script-src") && about.cc === "private, no-store", { cc: about.cc });
  const slash = get("/about/");
  const denied = get("/vip");
  check("It is also added to Hermet's 308 and 302 and to the denied 404", slash.status === 308 && slash.pp === PP && denied.status === 302 && denied.pp === PP && scan.pp === PP, { slash: [slash.status, slash.pp], denied: [denied.status, denied.pp] });
  const m = get("/maintenance");
  check("When not in maintenance, /products is not redirected", get("/products").status === 200 && m.status === 200);
  const top = get("/");
  const topHead = get("/", "HEAD", ["-I"]);
  check("GET and HEAD of the top page (/) are a 302 to /products", top.status === 302 && top.location === "/products" && topHead.status === 302 && topHead.location === "/products", { get: [top.status, top.location], head: [topHead.status, topHead.location] });
} else {
  const products = get("/products");
  const post = get("/cart/add", "POST", ["-H", "sec-fetch-mode: navigate"]);
  const api = get("/cart/add", "POST", ["-H", "sec-fetch-mode: cors"]);
  const m = get("/maintenance");
  const top = get("/");
  check("During maintenance, the top page (/) also goes to /maintenance, not /products", top.status === 302 && top.location === "/maintenance", { status: top.status, location: top.location });
  check("Every page is a 302 to /maintenance", products.status === 302 && products.location === "/maintenance", { status: products.status, location: products.location });
  check("A form submit (a navigation) gets a 303 without reaching the App", post.status === 303 && post.location === "/maintenance", { status: post.status });
  check("A fetch() write gets 503 instead of a redirect (so the redirect target's HTML is not mistaken for success)", api.status === 503 && !api.location, { status: api.status });
  check("/maintenance is served as a manifest page (with CSP)", m.status === 200 && m.body.includes("Down for maintenance") && !!m.csp && m.pp === PP, { status: m.status });
}
console.log(`url: ${base}${maintenanceMode ? " (maintenance)" : ""}`);
process.exit(checks.every(Boolean) ? 0 : 1);
