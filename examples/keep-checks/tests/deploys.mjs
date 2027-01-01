// What a deploy does to each cached response, seen on Cloudflare (Issues #165 and #222). Deploys this test site seven
// times to the account of the token, each deploy changing one thing, and looks at the cache after each:
//
//   A  the first deploy. Every response is requested until it is answered from the cache
//   B  Rust alone changes (what GET /build answers)      -> /kept is still answered with a render made before B;
//                                                           /timed, /fixed and /stamp.txt are rendered again
//      POST /purge (Purge::Page("/kept"))                -> /kept is rendered again: the purge reached the entry A made
//   C  the page's version is raised (1 -> 2)             -> /kept is rendered again
//   D  the page's seconds change (3600 -> 600)           -> /kept is rendered again
//   E  a template changes (src/pages/stamp.html)       -> /kept is rendered again
//   F  Rust alone changes again                          -> /kept is still answered with a render made before F
//   G  /framed is put in the other layout                -> /kept is still answered with a render made before G
//
// /framed is a kept page with Server Islands: "who" in the page, which shows the build that runs it, and one in its
// layout ("note-a" in layout a, "note-b" in layout b). Both layouts' templates are in every build:
//
//   B, F  Rust alone changes (so does what "who" shows)  -> the shared HTML is still answered with a render made
//                                                           before the deploy, and "who" shows the new build
//   E     a template changes                             -> /framed is rendered again
//   G     the layout changes (a -> b), nothing else      -> /framed is rendered again, with the placeholders of
//                                                           layout b, and the Gate fills them
//
// A response says when it was rendered, so "made before the deploy" is read from the response itself, and no clock is
// compared: the renders seen before a deploy are remembered, and looked for after it. Cloudflare's cache is per data
// center and a data center holds more than one copy, so each URL is requested several times on both sides.
//
// Usage and recovery: see ../README.md. Only the main thread owns cleanup.
import { randomBytes } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { isMainThread } from "node:worker_threads";
import { runToEnd, request, check, sleep, failures, checkStop } from "./http.mjs";
import { run } from "./worker.mjs";
if (isMainThread) {
  try {
    await run(import.meta.filename);
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
  // The rest of this file is the thread's
  process.exit();
}


const root = path.join(import.meta.dirname, "..");
const hermet = process.env.HERMET || "hermet";
const template = path.join(root, "src", "pages", "stamp.html");
const CACHED = ["/kept", "/framed", "/timed", "/fixed", "/stamp.txt"];
let base;

// hermet deploy, run again when Cloudflare's API refused a request for coming too fast (HTTP 429): the account's limit
// counts the requests of everything that uses the account, and hermet deploy says which steps were applied and to run
// the same command again
function hermetDeploy(env) {
  for (let attempt = 1; ; attempt++) {
    checkStop();
    try {
      return runToEnd(hermet, ["deploy", "--mode", "check"], { cwd: root, encoding: "utf8", env, stdio: ["ignore", "pipe", "inherit"] });
    } catch (error) {
      const said = String(error.stdout || "");
      if (attempt >= 8 || !said.includes("HTTP 429")) throw error;
      console.log(`hermet deploy was refused with HTTP 429 (attempt ${attempt}); the same command runs again in 90 seconds\n${said.trim()}`);
      sleep(90000);
    }
  }
}

// Deploys the site built with these values, and waits until the new build answers
function deploy(name, env) {
  console.log(`\n== deploy ${name} ${JSON.stringify(env)}`);
  const out = hermetDeploy({ ...process.env, ...env, KEEP_CHECK_BUILD: name });
  const url = (out.match(/workers\.dev URL: (https:\/\/\S+)/) || [])[1];
  if (!url) throw new Error(`hermet deploy did not print the workers.dev URL:\n${out.slice(-2000)}`);
  if (!url.startsWith(`https://hermet-keep-checks-${process.env.KEEP_CHECK_ID}.`) || !/^https:\/\/[a-z0-9-]+\.[a-z0-9-]+\.workers\.dev\/?$/.test(url)) {
    throw new Error("Unexpected workers.dev URL");
  }
  base = url.replace(/\/$/, "");
  // A new version reaches the data centers within seconds; until then the earlier one may still answer, and its Gate
  // asks for the entries of its own build. Wait until the new one alone has answered for ten seconds (40 requests in a
  // row), and say how often the earlier one answered after the new one first did
  let inARow = 0;
  let seenNew = false;
  let earlierAfterNew = 0;
  for (let i = 0; i < 400 && inARow < 40; i++) {
    const answer = request(base, "/build");
    const isNew = answer.status === 200 && answer.body === JSON.stringify(name);
    if (isNew) seenNew = true;
    else if (seenNew) earlierAfterNew++;
    inARow = isNew ? inARow + 1 : 0;
    if (inARow < 40) sleep(250);
  }
  if (inARow < 40) throw new Error(`build ${name} did not answer at ${base}/build`);
  if (earlierAfterNew) console.log(`the earlier build answered ${earlierAfterNew} time(s) after build ${name} first did`);
  console.log(`build ${name} answers at ${base}`);
}

// The renders of a URL seen in `tries` requests, as { made, cache, colo }
function renders(url, tries) {
  const seen = [];
  for (let i = 0; i < tries; i++) seen.push(request(base, url));
  return seen;
}

// Requests each URL until the cache answers, and remembers every render seen (per URL) and the data centers that
// answered it from the cache (per URL, from the latest warm: the ones known to hold an entry)
const known = Object.fromEntries(CACHED.map((url) => [url, new Set()]));
const warmed = Object.fromEntries(CACHED.map((url) => [url, new Set()]));
function warm(urls) {
  for (const url of urls) {
    const seen = [];
    for (let i = 0; i < 40 && seen.filter((r) => r.cache === "HIT").length < 8; i++) seen.push(request(base, url));
    for (const r of seen) known[url].add(r.made);
    warmed[url] = new Set(seen.filter((r) => r.cache === "HIT").map((r) => r.colo));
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

// /framed after a deploy: every answer has the placeholders of the layout, a fragment from the Gate for each, and the
// Island "who" run by the build that answers, also when the shared HTML is from the cache
function islands(seen, build, layout, when) {
  const names = `note-${layout},who`;
  const wrong = seen.filter((r) => r.placeholders !== names || r.filled !== names || r.who !== build);
  check(`/framed has the placeholders of layout ${layout}, and the Gate of build ${build} fills them (${when})`, seen.length > 0 && wrong.length === 0,
    wrong.map((r) => `${r.colo}:${r.cache}:placeholders ${r.placeholders} filled ${r.filled} who ${r.who}`).join(" "));
}

// /framed after a deploy that keeps it: the shared HTML of a render made before the deploy, with the new build's Island
function keptWithIslands(build, layout, why) {
  const seen = renders("/framed", 16);
  const old = seen.filter((r) => r.cache === "HIT" && known["/framed"].has(r.made));
  check(`/framed is answered with a render made before the deploy (${why})`, old.length > 0, describe(seen));
  islands(old, build, layout, "in the answers from the cache");
  islands(seen, build, layout, "in every answer");
  for (const r of seen) known["/framed"].add(r.made);
}

// After something that ends the entries: no request is answered with a render made before it, and a data center that
// answered from the cache before (the latest warm) is among those that answer now. Answers from data centers that held
// no entry would show nothing, so without one that did the check fails for lack of evidence
function renderedAgain(url, why) {
  const seen = renders(url, 16);
  const revisited = () => seen.some((r) => warmed[url].has(r.colo));
  for (let i = 0; i < 48 && !revisited(); i++) seen.push(request(base, url));
  const old = seen.filter((r) => known[url].has(r.made));
  const fresh = seen.every((r) => r.status === 200 && r.made) && old.length === 0;
  const detail = `${revisited() ? "" : `no answer from a data center that held the entry (${[...warmed[url]].join(",")}): `}${describe(seen)}`;
  check(`${url} is rendered again (${why})`, fresh && revisited(), detail);
  for (const r of seen) known[url].add(r.made);
  return seen;
}

const original = fs.readFileSync(template, "utf8");
try {
  deploy("a", {});
  checkStop();
  const key = randomBytes(32).toString("hex");
  runToEnd(hermet, ["secret", "put", "KEEP_CHECK_PURGE", "--mode", "check"], { cwd: root, input: key });
  warm(CACHED);
  islands(renders("/framed", 4), "a", "a", "the first deploy");

  deploy("b", {});
  kept("/kept", "Rust alone changed");
  keptWithIslands("b", "a", "Rust alone changed, the Island's too");
  for (const url of ["/timed", "/fixed", "/stamp.txt"]) renderedAgain(url, "its cache ends at the deploy");
  warm(["/kept"]);

  check("POST /purge refuses a wrong key", request(base, "/purge", "POST").status === 403);
  const purge = request(base, "/purge", "POST", key);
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
  renderedAgain("/framed", "a template changed");
  warm(["/kept", "/framed"]);

  deploy("f", { KEEP_CHECK_VERSION: "2", KEEP_CHECK_TTL: "600" });
  kept("/kept", "Rust alone changed, again");
  keptWithIslands("f", "a", "Rust alone changed, again");

  // The page's version, its seconds, the templates and the served files are as in F: only the layout is another
  deploy("g", { KEEP_CHECK_VERSION: "2", KEEP_CHECK_TTL: "600", KEEP_CHECK_LAYOUT: "b" });
  islands(renderedAgain("/framed", "it is in another layout, which has another Server Island"), "g", "b", "after the layout changed");
  kept("/kept", "another page's layout changed");
} finally {
  fs.writeFileSync(template, original);
}

if (failures()) {
  console.log(`\n${failures()} check(s) failed`);
  process.exit(1);
}
