// Browser checks of a render package of its own with JavaScript (Issue #125) on hermet dev. Needs Playwright.
// Usage (in examples/search; hermet on PATH, which installs the worker-build it needs on the first build): node tests/search.mjs
//
// The pages, the search box (a Client Island of the package in render/) and the search index (a module the render
// program makes from the notes) are all written by the render program. The test starts hermet dev itself and makes a
// second deploy by adding a note (hermet dev builds and serves the change); the note is removed again at the end.
// The browser reaches hermet dev through a small proxy of this test, which can cut the network.
//
//  1. The files: the search box's JS, the index and the site's CSS (css = "external" in render/Cargo.toml) are under
//     /assets/ with a hash in the name, served with a year's cache; the import map names the index with its integrity;
//     every page has the same policy and no <style> of the site's CSS
//  2. Online, the search finds a note by a word of its text, and the browser reports nothing (no CSP violation)
//  3. Offline (the site's Service Worker stores the pages and both files), a page that was never opened searches too
//  4. After a note is added and the site is built again: the index has another name, the file from before is gone,
//     and the search finds the new note, online and then offline
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import * as playwright from "../../../scripts/playwright.mjs";

const root = path.join(import.meta.dirname, "..");
const DEV = 8797, PORT = 8798;
const upstream = `http://127.0.0.1:${DEV}`, base = `http://127.0.0.1:${PORT}`;
const added = path.join(root, "content", "purge.txt");
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
let failed = 0;
const check = (name, ok, detail) => { if (!ok) failed++; console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + (typeof detail === "string" ? detail : JSON.stringify(detail))}`); };

// The proxy. down: every connection is closed without an answer (the network cannot be reached)
const net = { down: false };
const proxy = http.createServer((req, res) => {
  if (net.down) return req.socket.destroy();
  const out = http.request(upstream + req.url, { method: req.method, headers: { ...req.headers, "accept-encoding": "identity" } }, (answer) => {
    res.writeHead(answer.statusCode, answer.headers);
    answer.pipe(res);
  });
  out.on("error", () => res.socket && res.socket.destroy());
  req.pipe(out);
});

const direct = async (p) => { try { const res = await fetch(upstream + p); return { status: res.status, body: await res.text(), headers: res.headers }; } catch { return { status: 0, body: "", headers: new Headers() }; } };
const versionOf = (sw) => (sw.match(/const VERSION = "([0-9a-f]{16})";/) || [])[1] || "";
// What a page's <head> names: the import map's entry for the index, and the search box's JS
const named = (html) => ({
  index: (html.match(/"search-index":"(\/assets\/search-index\.[0-9a-f]{16}\.js)"/) || [])[1] || "",
  integrity: (html.match(/"\/assets\/search-index\.[0-9a-f]{16}\.js":"(sha256-[^"]+)"/) || [])[1] || "",
  box: (html.match(/<script type="module" src="(\/assets\/search\.[0-9a-f]{16}\.js)"/) || [])[1] || "",
  css: (html.match(/<link rel="stylesheet" href="(\/assets\/site\.[0-9a-f]{16}\.css)" integrity="sha256-[^"]+">/) || [])[1] || "",
});
// Whether the site's CSS is applied: the width of <main> (render/src/global.css) and the search box's own style
const styled = (page) => page.evaluate(() => getComputedStyle(document.querySelector("main")).maxWidth === "720px" && getComputedStyle(document.querySelector("x-search")).display === "block");

(async () => {
  fs.rmSync(added, { force: true });
  const dev = spawn(process.env.HERMET || "hermet", ["dev", "--fresh", "--port", String(DEV)], { cwd: root, stdio: ["ignore", "pipe", "pipe"] });
  let log = "";
  dev.stdout.on("data", (d) => (log += d));
  dev.stderr.on("data", (d) => (log += d));
  const until = async (what, test, seconds = 30) => {
    for (let i = 0; i < seconds * 4; i++) { if (await test()) return true; if (dev.exitCode !== null) break; await wait(250); }
    console.log(`timed out: ${what}`);
    return false;
  };
  // A deploy: hermet dev serves a /sw.js that is not the one from before
  let served = "";
  const deployed = async (what) => {
    let now = "";
    const ok = await until(what, async () => { const sw = await direct("/sw.js"); now = sw.body; return sw.status === 200 && sw.body !== served && !!versionOf(sw.body); }, 900);
    if (!ok) return "";
    // The exchange (one workerd stops, the next starts) is over when the same file answers four times in a row
    for (let same = 0; same < 4; await wait(250)) {
      const sw = await direct("/sw.js");
      if (sw.status === 200 && sw.body === now) same++;
      else { same = 0; if (sw.status === 200 && versionOf(sw.body)) now = sw.body; }
    }
    served = now;
    return versionOf(now);
  };
  await new Promise((r) => proxy.listen(PORT, "127.0.0.1", r));
  const browser = await playwright.chromium.launch();
  console.log(`chromium ${browser.version()}\n`);
  try {
    const context = await browser.newContext();
    const errors = [];
    const open = async (p) => {
      const page = await context.newPage();
      page.on("console", (m) => { if (m.type() === "error") errors.push(`${p}: ${m.text()}`); });
      page.on("pageerror", (e) => errors.push(`${p}: ${e}`));
      let error = "";
      try { await page.goto(base + p); } catch (e) { error = String(e).split("\n")[0]; }
      return { page, error };
    };
    const closeAll = async () => { for (const page of context.pages()) await page.close(); await wait(1000); };
    // What the search box finds for a word: the URLs of the notes, as the Client Island wrote them
    const search = async (page, word) => {
      await page.fill("x-search input", "");
      if (word !== "") await page.fill("x-search input", word);
      await page.waitForFunction(() => document.querySelector("x-search")?.dataset.found !== undefined, null, { timeout: 5000 }).catch(() => {});
      return page.evaluate(() => ({
        found: document.querySelector("x-search")?.dataset.found ?? null,
        links: [...document.querySelectorAll("x-search li a")].map((a) => a.textContent),
        status: document.querySelector("x-search [data-status]")?.textContent ?? null,
      }));
    };
    const installed = (page, version) => until(`version ${version} is active`, async () => page.evaluate(async (name) => { const r = await navigator.serviceWorker.getRegistration("/"); return !!r && !!r.active && !r.installing && !r.waiting && (await caches.keys()).includes(name); }, `hermet-sw / ${version}`).catch(() => false), 60);

    // Deploy 1: the site as it is
    const v1 = await deployed("hermet dev serves the site");
    check("hermet dev serves /sw.js with a version", /^[0-9a-f]{16}$/.test(v1), v1);

    // 1. The files
    const home = await direct("/"), note = await direct("/notes/gate/");
    const first = named(home.body);
    check("the page names the search box's JS and, in the import map, the index with its integrity", !!first.box && !!first.index && !!first.integrity, first);
    const [box, index] = [await direct(first.box), await direct(first.index)];
    const aYear = (r) => r.status === 200 && /javascript/.test(r.headers.get("content-type") || "") && r.headers.get("cache-control") === "public, max-age=31536000, immutable" && r.headers.get("x-content-type-options") === "nosniff";
    check("both are served as JavaScript with a year's cache (their names carry the hash of their contents)", aYear(box) && aYear(index), { box: box.status, index: index.status, cache: index.headers.get("cache-control") });
    const sheet = await direct(first.css);
    check("the site's CSS is one file that the page links to, served with a year's cache; the page has no <style>", !!first.css && sheet.status === 200 && /text\/css/.test(sheet.headers.get("content-type") || "") && sheet.headers.get("cache-control") === "public, max-age=31536000, immutable" && /max-width:\s*720px/.test(sheet.body) && !home.body.includes("<style"), { css: first.css, status: sheet.status });
    check("the index is the module the render program made", index.body.startsWith("export const pages = [") && index.body.includes('"/notes/gate/"'), index.body.slice(0, 80));
    const csp = (r) => r.headers.get("content-security-policy") || "";
    check("every page has the same policy, which allows the index by its hash and the CSS file with 'self', and has no 'unsafe-inline'", csp(home) !== "" && csp(home) === csp(note) && csp(home).includes(`'${first.integrity}'`) && /style-src 'self'[ ;]/.test(csp(home)) && !csp(home).includes("unsafe"), csp(home));

    // 2. Online
    const online = await open("/");
    const liveRegion = await online.page.evaluate(() => {
      const el = document.querySelector("x-search [data-status]");
      return el ? { role: el.getAttribute("role"), live: el.getAttribute("aria-live"), text: el.textContent } : null;
    });
    check("the search box renders an empty polite status live region", liveRegion !== null && liveRegion.role === "status" && liveRegion.live === "polite" && liveRegion.text === "", liveRegion);
    const cached = await search(online.page, "cached");
    check("online, the search finds the note whose text has the word", cached.found === "/notes/shared-renderer/" && JSON.stringify(cached.links) === '["The Shared Renderer"]' && cached.status === "1 note matches “cached”.", cached);
    const multiple = await search(online.page, "gate");
    check("online, a word matching multiple notes announces the plural count", multiple.found === "/notes/gate/ /notes/islands/" && multiple.links.length === 2 && multiple.status === "2 notes match “gate”.", multiple);
    const none = await search(online.page, "nothing-has-this");
    check("a word no note has finds none", none.found === "" && none.links.length === 0 && none.status === "No notes match “nothing-has-this”.", none);
    const cleared = await search(online.page, "");
    check("clearing the search input clears the results and status", cleared.found === "" && cleared.links.length === 0 && cleared.status === "", cleared);
    check("online, the site's CSS is applied", await styled(online.page));
    check("the first version is installed", await installed(online.page, v1));
    const kept = await online.page.evaluate(async (name) => (await (await caches.open(name)).keys()).map((r) => new URL(r.url).pathname).sort(), `hermet-sw / ${v1}`);
    check("the Service Worker stores the pages, the search box's JS, the index and the CSS file", ["/", "/notes/gate/", "/notes/islands/", "/notes/shared-renderer/", first.box, first.index, first.css].every((p) => kept.includes(p)), kept);
    check("the browser reported nothing (no CSP or Trusted Types violation, no error)", errors.length === 0, errors.join(" / "));
    await closeAll();
    errors.length = 0;

    // 3. Offline, on a page that was never opened
    net.down = true;
    const offline = await open("/notes/islands/");
    check("offline, a page that was never opened opens", offline.error === "" && (await offline.page.textContent("h1").catch(() => "")) === "Islands", offline.error);
    check("offline, the site's CSS is applied (the file comes from the Service Worker)", await styled(offline.page));
    const browserWord = await search(offline.page, "browser");
    check("offline, the search finds the note (the index comes from the Service Worker)", browserWord.found === "/notes/islands/", browserWord);
    check("the browser reported nothing", errors.length === 0, errors.join(" / "));
    net.down = false;
    await closeAll();
    errors.length = 0;

    // 4. Deploy 2: a note is added
    fs.writeFileSync(added, "Purge\nA purge removes the cached copies of a page, so the next visitor gets the new text.\n");
    const v2 = await deployed("deploy 2 (a note added)");
    check("the site with the new note is another version", /^[0-9a-f]{16}$/.test(v2) && v2 !== v1, { v1, v2 });
    const second = named((await direct("/")).body);
    check("the index has another name, and the search box's JS and the CSS file the same ones", !!second.index && second.index !== first.index && second.box === first.box && second.css === first.css, second);
    check("the index from before is no longer served, and the new one is", (await direct(first.index)).status === 404 && (await direct(second.index)).status === 200);
    // The new version takes over once no page of the site is open
    const fresh = async () => { await closeAll(); return open("/"); };
    let now = await fresh();
    await now.page.evaluate(async () => { const r = await navigator.serviceWorker.getRegistration("/"); if (r) await r.update().catch(() => {}); });
    await until("the new version takes over", async () => { now = await fresh(); return now.page.evaluate(async (name) => { const r = await navigator.serviceWorker.getRegistration("/"); return !!r && !!r.active && !r.waiting && !r.installing && (await caches.keys()).includes(name); }, `hermet-sw / ${v2}`).catch(() => false); }, 60);
    const purge = await search(now.page, "purge");
    check("online, the search finds the new note", purge.found === "/notes/purge/", purge);
    await closeAll();
    errors.length = 0;
    net.down = true;
    const again = await open("/notes/gate/");
    const offlinePurge = await search(again.page, "purge");
    check("offline, the search finds the new note too (the Service Worker's version followed the index)", again.error === "" && offlinePurge.found === "/notes/purge/", { error: again.error, ...offlinePurge });
    const newPage = await open("/notes/purge/");
    check("offline, the new note's page opens", newPage.error === "" && (await newPage.page.textContent("h1").catch(() => "")) === "Purge", newPage.error);
    check("the browser reported nothing", errors.length === 0, errors.join(" / "));
    net.down = false;
  } catch (e) {
    failed++;
    console.log(`NG  the test stopped: ${e.stack || e}`);
  } finally {
    fs.rmSync(added, { force: true });
    await browser.close();
    proxy.close();
    proxy.closeAllConnections?.();
    dev.kill("SIGTERM");
    await new Promise((r) => (dev.exitCode !== null ? r() : dev.on("exit", r)));
    if (failed) console.log(`\nEnd of the hermet dev log:\n${log.slice(-3000)}`);
  }
  console.log(failed ? `\n${failed} check(s) failed` : "\nAll checks passed");
  process.exit(failed ? 1 : 0);
})();
