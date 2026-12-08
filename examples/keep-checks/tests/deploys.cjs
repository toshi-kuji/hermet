// What a deploy does to each cached response, seen on Cloudflare (Issue #165). Deploys this test site six times to the
// account of the token, each deploy changing one thing, and looks at the cache after each:
//
//   A  the first deploy. Every response is requested until it is answered from the cache
//   B  Rust alone changes (what GET /build answers)      -> /kept is still answered with a render made before B;
//                                                           /timed, /fixed and /stamp.txt are rendered again
//      POST /purge (Purge::Page("/kept"))                -> /kept is rendered again: the purge reached the entry A made
//   C  the page's version is raised (1 -> 2)             -> /kept is rendered again
//   D  the page's seconds change (3600 -> 600)           -> /kept is rendered again
//   E  a template changes (src/pages/stamp.html)       -> /kept is rendered again
//   F  Rust alone changes again                          -> /kept is still answered with a render made before F
//
// A response says when it was rendered, so "made before the deploy" is read from the response itself, and no clock is
// compared: the renders seen before a deploy are remembered, and looked for after it. Cloudflare's cache is per data
// center and a data center holds more than one copy, so each URL is requested several times on both sides.
//
// Usage, in this folder (the Worker hermet-keep-checks is created on the account, on workers.dev, and left there):
//   CLOUDFLARE_API_TOKEN=… [CLOUDFLARE_ACCOUNT_ID=…] node tests/deploys.cjs
// HERMET names the hermet executable (default: hermet on PATH).
const { execFileSync } = require("child_process");
const fs = require("fs");
const path = require("path");
const { request, check, sleep, failures } = require("./http.cjs");

const root = path.join(__dirname, "..");
const hermet = process.env.HERMET || "hermet";
const template = path.join(root, "src", "pages", "stamp.html");
const CACHED = ["/kept", "/timed", "/fixed", "/stamp.txt"];
let base;

// Deploys the site built with these values, and waits until the new build answers
function deploy(name, env) {
  console.log(`\n== deploy ${name} ${JSON.stringify(env)}`);
  const out = execFileSync(hermet, ["deploy"], { cwd: root, encoding: "utf8", env: { ...process.env, ...env, KEEP_CHECK_BUILD: name }, stdio: ["ignore", "pipe", "inherit"] });
  const url = (out.match(/workers\.dev URL: (https:\/\/\S+)/) || [])[1];
  if (!url) throw new Error(`hermet deploy did not print the workers.dev URL:\n${out.slice(-2000)}`);
  base = url.replace(/\/$/, "");
  // A new version reaches the data centers within seconds; until then the earlier one may still answer. Wait until
  // the new one has answered ten times in a row
  let inARow = 0;
  for (let i = 0; i < 120 && inARow < 10; i++) {
    const answer = request(base, "/build");
    inARow = answer.status === 200 && answer.body === JSON.stringify(name) ? inARow + 1 : 0;
    if (inARow < 10) sleep(500);
  }
  if (inARow < 10) throw new Error(`build ${name} did not answer at ${base}/build`);
  console.log(`build ${name} answers at ${base}`);
}

// The renders of a URL seen in `tries` requests, as { made, cache, colo }
function renders(url, tries) {
  const seen = [];
  for (let i = 0; i < tries; i++) seen.push(request(base, url));
  return seen;
}

// Requests each URL until the cache answers, and remembers every render seen (per URL)
const known = Object.fromEntries(CACHED.map((url) => [url, new Set()]));
function warm(urls) {
  for (const url of urls) {
    const seen = [];
    for (let i = 0; i < 40 && seen.filter((r) => r.cache === "HIT").length < 8; i++) seen.push(request(base, url));
    for (const r of seen) known[url].add(r.made);
    const hits = seen.filter((r) => r.cache === "HIT").length;
    check(`${url}: cached (answered from the cache ${hits} times in ${seen.length} requests)`, hits >= 8, [...new Set(seen.map((r) => r.colo))].join(","));
  }
}

const describe = (seen) => seen.map((r) => `${r.colo}:${r.cache}:${r.made}`).join(" ");

// After a deploy that keeps the page: some request is answered from the cache with a render made before it
function kept(url, why) {
  const seen = renders(url, 16);
  const old = seen.filter((r) => r.cache === "HIT" && known[url].has(r.made));
  check(`${url} is answered with a render made before the deploy (${why})`, old.length > 0, describe(seen));
  for (const r of seen) known[url].add(r.made);
}

// After something that ends the entries: no request is answered with a render made before it
function renderedAgain(url, why) {
  const seen = renders(url, 16);
  const old = seen.filter((r) => known[url].has(r.made));
  check(`${url} is rendered again (${why})`, seen.every((r) => r.status === 200 && r.made) && old.length === 0, describe(seen));
  for (const r of seen) known[url].add(r.made);
}

const original = fs.readFileSync(template, "utf8");
try {
  deploy("a", {});
  warm(CACHED);

  deploy("b", {});
  kept("/kept", "Rust alone changed");
  for (const url of ["/timed", "/fixed", "/stamp.txt"]) renderedAgain(url, "its cache ends at the deploy");
  warm(["/kept"]);

  const purge = request(base, "/purge", "POST");
  check("POST /purge: Purge::Page(/kept) is done", purge.status === 200 && purge.body === '"Done"', `${purge.status} ${purge.body}`);
  // A purge reaches every data center within seconds
  sleep(5000);
  renderedAgain("/kept", "Purge::Page, after a deploy, of an entry the deploy before made");
  warm(["/kept"]);

  deploy("c", { KEEP_CHECK_VERSION: "2" });
  renderedAgain("/kept", "the page's version was raised");
  warm(["/kept"]);

  deploy("d", { KEEP_CHECK_VERSION: "2", KEEP_CHECK_TTL: "600" });
  renderedAgain("/kept", "the page's seconds changed");
  warm(["/kept"]);

  fs.writeFileSync(template, original.replace("A page of the test site", "One page of the test site"));
  deploy("e", { KEEP_CHECK_VERSION: "2", KEEP_CHECK_TTL: "600" });
  renderedAgain("/kept", "a template changed");
  warm(["/kept"]);

  deploy("f", { KEEP_CHECK_VERSION: "2", KEEP_CHECK_TTL: "600" });
  kept("/kept", "Rust alone changed, again");
} finally {
  fs.writeFileSync(template, original);
}

if (failures()) {
  console.log(`\n${failures()} check(s) failed`);
  process.exit(1);
}
console.log("\nAll checks passed");
