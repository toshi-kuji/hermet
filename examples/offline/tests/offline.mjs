// Browser checks of the site's Service Worker (Config::service_worker; Issue #39) on hermet dev. Needs Playwright.
// Usage (in examples/offline; hermet on PATH, which installs the worker-build it needs on the first build): node tests/offline.mjs
// The browser is Chromium; BROWSER=firefox or BROWSER=webkit runs the same checks in Playwright's Firefox or WebKit
// (.github/workflows/offline-browsers.yml). PROFILE=1 gives the browser a profile folder (kept on disk for the run), as
// a browser a person uses has; without it the pages are in a context that keeps nothing on disk.
//
// The test starts hermet dev itself and makes twelve deploys of this test site by editing its files (hermet dev builds and
// serves each change); the files are put back as they were. The browser reaches hermet dev through a small proxy of
// this test, which can cut the network (every connection is closed), and can answer one URL with other contents or
// other headers, as an answer from another deploy would be.
//
//  1. After registration, offline, a page that was never opened shows its text, styles, an external font and images,
//     and a Client Island that loads later works. A page rendered on request registers the Service Worker and is not stored
//  2. Offline, a page of the list opens with a query string in its URL
//  3. A URL that is no longer generated is answered by the network while online
//  4. A deploy that changes only an image at a fixed URL: when a file of the new version has other contents, or a page
//     is of another version, the new version is not installed and the previous one keeps working; online the new image
//     is shown at once; then the new version is installed and waits. A deploy that goes back to the version that is
//     still active, while a page of it is answered as of another version, leaves the active version's cache as it is.
//     The new version, deployed again, takes over once the pages are closed
//  5. A deploy that changes only the pages' policy is a new version
//  6. With a tab left open across a deploy: a Client Island of the old page still loads later (its file is gone from
//     the server); a page opened meanwhile, online, is the new one and gets its new JS from the network; a page opened
//     again offline gets the installed version, whole
//  7. The CSS of a folder of Markdown (Issue #347): after a deploy that changes one folder's style.css alone, its
//     stored pages have the new look offline, and the pages of another folder are as they were; after a deploy that
//     removes the file, the pages have the standard look
//  8. The <script> of a folder's layout.html (Issue #350): offline, the JS of a folder's pages runs, also the one
//     that is loaded later and loads a module of the site by name, on a page where the site's own Client Island is
//     loaded later too (two loaders, one import map). After a deploy that changes one folder's <script> alone, its
//     stored pages run the new JS offline, and the pages of another folder are as they were; after a deploy that
//     removes the <script>, the pages have no JS of their own
//  9. A deploy with another scope: the registration of the scope from before removes itself and its caches
// 10. ServiceWorker::removed(): no registration is left and none of the caches Hermet made; another cache is left alone
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import * as playwright from "../../../scripts/playwright.mjs";
const engine = process.env.BROWSER || "chromium";
if (!["chromium", "firefox", "webkit"].includes(engine)) throw new Error(`BROWSER is ${engine}: chromium, firefox or webkit`);

const root = path.join(import.meta.dirname, "..");
const DEV = 8795, PORT = 8796;
const upstream = `http://127.0.0.1:${DEV}`, base = `http://127.0.0.1:${PORT}`;
const files = { config: "cloudflare.rs", logo: "public/logo.svg", note: "src/components/note.html", doc: "src/pages/doc.rs", notesCss: "content/notes/style.css", journal: "content/journal/layout.html", log: "content/log/layout.html" };
const original = Object.fromEntries(Object.entries(files).map(([k, f]) => [k, fs.readFileSync(path.join(root, f), "utf8")]));
const write = (key, text) => fs.writeFileSync(path.join(root, files[key]), text);
const edit = (key, from, to) => {
  const text = fs.readFileSync(path.join(root, files[key]), "utf8");
  if (!text.includes(from)) throw new Error(`${files[key]} has no ${from} to edit`);
  write(key, text.replace(from, to));
};
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
let failed = 0;
const check = (name, ok, detail) => { if (!ok) failed++; console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + (typeof detail === "string" ? detail : JSON.stringify(detail))}`); };

// The proxy. down: every connection is closed without an answer (the network cannot be reached).
// tamper: path -> (status, headers, body) => [status, headers, body], applied to the answer of that path
const net = { down: false, tamper: new Map(), seen: [] };
const proxy = http.createServer((req, res) => {
  if (net.down) return req.socket.destroy();
  const pathname = new URL(req.url, base).pathname;
  net.seen.push(pathname);
  const headers = { ...req.headers, "accept-encoding": "identity" };
  const out = http.request(upstream + req.url, { method: req.method, headers }, (answer) => {
    // hermet dev's connection that has an open page load again has no end: passed on as it comes, and not kept for one.
    // A browser left without any answer to it can hold its next request back (WebKit on macOS)
    if (/^text\/event-stream/.test(answer.headers["content-type"] || "")) {
      res.writeHead(answer.statusCode, answer.headers);
      res.on("close", () => out.destroy());
      return answer.pipe(res);
    }
    const chunks = [];
    answer.on("data", (c) => chunks.push(c));
    answer.on("end", () => {
      let status = answer.statusCode, answered = { ...answer.headers }, body = Buffer.concat(chunks);
      const change = net.tamper.get(pathname);
      if (change) [status, answered, body] = change(status, answered, body);
      delete answered["transfer-encoding"];
      answered["content-length"] = String(body.length);
      res.writeHead(status, answered);
      res.end(body);
    });
  });
  out.on("error", () => res.socket && res.socket.destroy());
  req.pipe(out);
});

const direct = async (p) => { try { const res = await fetch(upstream + p); return { status: res.status, body: await res.text() }; } catch { return { status: 0, body: "" }; } };
const versionOf = (sw) => (sw.match(/const VERSION = "([0-9a-f]{16}|removed)";/) || [])[1] || "";
const scopeOf = (sw) => (sw.match(/const SCOPE = (.*);/) || [])[1] || "";

(async () => {
  const dev = spawn(process.env.HERMET || "hermet", ["dev", "--fresh", "--port", String(DEV)], { cwd: root, stdio: ["ignore", "pipe", "pipe"] });
  let log = "";
  dev.stdout.on("data", (d) => (log += d));
  dev.stderr.on("data", (d) => (log += d));
  const until = async (what, test, seconds = 30) => {
    for (let i = 0; i < seconds * 4; i++) { if (await test()) return true; if (dev.exitCode !== null) break; await wait(250); }
    console.log(`timed out: ${what}`);
    return false;
  };
  // A deploy: hermet dev serves a /sw.js that is not the one from before and that `ready` accepts
  let served = "";
  const deployed = async (what, ready = () => true) => {
    let now = "";
    const ok = await until(what, async () => { const sw = await direct("/sw.js"); now = sw.body; return sw.status === 200 && sw.body !== served && ready(sw.body); }, 900);
    if (!ok) return "";
    // The exchange (one workerd stops, the next starts) is over when the same file answers four times in a row
    for (let same = 0; same < 4; await wait(250)) {
      const sw = await direct("/sw.js");
      if (sw.status === 200 && sw.body === now) same++;
      else { same = 0; if (sw.status === 200 && ready(sw.body)) now = sw.body; }
    }
    served = now;
    return versionOf(now);
  };
  await new Promise((r) => proxy.listen(PORT, "127.0.0.1", r));
  const profile = process.env.PROFILE ? fs.mkdtempSync(path.join(os.tmpdir(), "offline-profile-")) : "";
  const kept = profile ? await playwright[engine].launchPersistentContext(profile) : null;
  const browser = kept ? { newContext: async () => kept, close: () => kept.close(), version: () => `${kept.browser()?.version() || ""} (with a profile folder)` } : await playwright[engine].launch();
  console.log(`${engine} ${browser.version()}\n`);
  try {
    const context = await browser.newContext();
    // With a profile folder, keep one about:blank page open so closing all pages of the site does not close the last
    // window of a persistent context (WebKitGTK aborts on the next newPage() once 0 pages remain)
    const blank = profile ? (context.pages()[0] || (await context.newPage())) : null;
    const errors = [];
    const open = async (p) => {
      const page = await context.newPage();
      // Not the page's own: hermet dev's connection that has an open page load again, which asks again while the network is cut
      const devs = (m) => m.location().url.endsWith("/__hermet_dev/events");
      page.on("console", (m) => { if (m.type() === "error" && !devs(m)) errors.push(`${p}: ${m.text()}`); });
      page.on("pageerror", (e) => errors.push(`${p}: ${e}`));
      let response = null, error = "";
      try { response = await page.goto(base + p); } catch (e) { error = String(e).split("\n")[0]; }
      return { page, response, error, csp: response ? response.headers()["content-security-policy"] || "" : "" };
    };
    const closeAll = async () => { for (const page of context.pages()) if (page !== blank) await page.close(); await wait(1000); };
    // What the browser holds for this origin: asked from a page of the site
    const held = (page) => page.evaluate(async () => {
      const regs = await navigator.serviceWorker.getRegistrations();
      return { regs: regs.map((r) => ({ scope: new URL(r.scope).pathname, active: !!r.active, waiting: !!r.waiting, installing: !!r.installing })), caches: (await caches.keys()).sort(), controlled: !!navigator.serviceWorker.controller };
    });
    // What is in each cache, printed when DEBUG_CACHES is set (to follow a cache across the steps in a browser that fails)
    const snap = async (label, page) => {
      if (!process.env.DEBUG_CACHES) return;
      const got = await page.evaluate(async () => {
        const out = {};
        for (const name of await caches.keys()) out[name] = (await (await caches.open(name)).keys()).length;
        const r = await navigator.serviceWorker.getRegistration("/");
        return { caches: out, active: r?.active?.state, waiting: r?.waiting?.state, installing: r?.installing?.state };
      }).catch((e) => String(e));
      console.log(`..  ${label}  ${JSON.stringify(got)}`);
    };
    const update = (page, scope) => page.evaluate(async (scope) => { const r = await navigator.serviceWorker.getRegistration(scope); if (r) await r.update().catch(() => {}); }, scope);
    // What a document page shows: its text, the font, both images, and the Client Island after the pointer reaches it
    const shown = async (page) => {
      await page.hover("x-note button").catch(() => {});
      await page.waitForFunction(() => (document.querySelector("x-note") || {}).dataset?.state, null, { timeout: 5000 }).catch(() => {});
      return page.evaluate(async () => {
        await document.fonts.ready;
        const img = (id) => { const el = document.getElementById(id); return !!el && el.complete && el.naturalWidth > 0; };
        const logo = await fetch("/logo.svg").then((r) => r.text()).catch(() => "");
        return {
          edition: (document.getElementById("edition") || {}).textContent || "",
          font: document.fonts.check('16px "IBM Plex Mono"') && [...document.fonts].some((f) => f.family.includes("IBM Plex Mono") && f.status === "loaded"),
          styled: getComputedStyle(document.querySelector("main")).maxWidth === "720px",
          hashed: img("hashed"), fixed: img("fixed"),
          logo: (logo.match(/fill="(#[0-9a-f]+)"/) || [])[1] || "",
          note: (document.querySelector("x-note") || {}).dataset?.state || "",
        };
      });
    };
    // What the pages of the two folders with a <script> in their layout.html show, offline (Issue #350).
    // /journal/: the JS of the layout is loaded by the loader of the folder's pages when its element is on screen, and
    // loads a module of the site by its name; the site's Client Island on the same page is loaded by the site's own
    // loader, on hover, and not before. /log/: the JS is loaded with the page
    const folderJs = async () => {
      net.down = true;
      const out = {};
      const journal = await open("/journal/");
      if (journal.response) {
        await journal.page.waitForFunction(() => (document.querySelector("x-count") || {}).dataset?.state, null, { timeout: 5000 }).catch(() => {});
        const early = await journal.page.evaluate(() => customElements.get("x-note") !== undefined);
        await journal.page.hover("x-note button").catch(() => {});
        await journal.page.waitForFunction(() => (document.querySelector("x-note") || {}).dataset?.state, null, { timeout: 5000 }).catch(() => {});
        out.journal = await journal.page.evaluate((early) => {
          const inline = [...document.scripts].filter((s) => !s.src);
          const count = document.querySelector("x-count"), note = document.querySelector("x-note");
          return {
            count: count.dataset.state || "", words: Number(count.dataset.words || 0), runs: Number(count.dataset.runs || 0), note: note.dataset.state || "", noteBeforeHover: early,
            maps: inline.filter((s) => s.type === "importmap").length, loaders: inline.filter((s) => s.text.includes("import(u)")).length,
            // The files the page loaded from /assets/, without the hash in their names
            loaded: [...new Set(performance.getEntriesByType("resource").map((e) => new URL(e.name).pathname).filter((p) => p.startsWith("/assets/")).map((p) => p.replace(/\.[0-9a-f]{16}\./, ".")))].sort(),
          };
        }, early);
      } else out.journal = { error: journal.error };
      const log = await open("/log/");
      out.log = log.response
        ? await log.page.evaluate(() => ({ log: document.documentElement.dataset.log || "", scripts: [...document.scripts].filter((s) => s.src).map((s) => new URL(s.src).pathname.replace(/\.[0-9a-f]{16}\./, ".")) }))
        : { error: log.error };
      net.down = false;
      await journal.page.close();
      await log.page.close();
      return out;
    };
    // The element of the folder's JS is set up once (a second run of either file would also be an error of the page:
    // an element cannot be defined twice), and the site's Client Island is not loaded before the pointer reaches it.
    // A browser that lists what a page loaded lists these three files and no other from /assets/
    const journalWhole = (j, count, note) => j.count === count && j.words > 0 && j.runs === 1 && j.note === note && j.noteBeforeHover === false && j.maps === 1 && j.loaders === 2 && j.loaded.every((p) => ["/assets/hermet/markdown.js", "/assets/note.js", "/assets/words.js"].includes(p));
    const whole = (s, edition, logo, note) => s.edition === edition && s.font && s.styled && s.hashed && s.fixed && s.logo === logo && s.note === note;
    // The new version takes over once no page of the site is open: asked again from a fresh page until it has
    const takenOver = async (what, test) => until(what, async () => { await closeAll(); const { page } = await open("/now"); const got = await held(page).catch(() => null); return !!got && test(got); }, 60);

    // Deploy 1: the site as it is
    const v1 = await deployed("hermet dev serves the site");
    check("hermet dev serves /sw.js with a version, for the scope /", /^[0-9a-f]{16}$/.test(v1) && scopeOf(served) === '"/"', { version: v1, scope: scopeOf(served) });
    const sw = await fetch(upstream + "/sw.js");
    check("/sw.js is JavaScript, looked up again at every check (no-cache), with its own policy", /javascript/.test(sw.headers.get("content-type") || "") && sw.headers.get("cache-control") === "no-cache" && sw.headers.get("content-security-policy") === "default-src 'none'; connect-src 'self'" && sw.headers.get("x-content-type-options") === "nosniff", { type: sw.headers.get("content-type"), cache: sw.headers.get("cache-control"), csp: sw.headers.get("content-security-policy") });

    // 1. Registration from a page rendered on request, then offline
    const now = await open("/now");
    check("a page rendered on request has the policy that lets it register (one Trusted Types policy, worker-src 'self')", now.csp.includes("require-trusted-types-for 'script'; trusted-types hermet-sw; worker-src 'self'"), now.csp);
    await until("the first version is installed", async () => { const h = await held(now.page); return h.regs.length === 1 && h.regs[0].active && !h.regs[0].installing; });
    const first = await held(now.page);
    check("the Service Worker is registered for / and its one cache is of this version", first.regs.length === 1 && first.regs[0].scope === "/" && first.regs[0].active && JSON.stringify(first.caches) === JSON.stringify([`hermet-sw / ${v1}`]), first);
    await now.page.evaluate(() => caches.open("someone-else").then((c) => c.put("/kept", new Response("kept"))));
    const kept = await now.page.evaluate(async (name) => (await (await caches.open(name)).keys()).map((r) => new URL(r.url).pathname).sort(), `hermet-sw / ${v1}`);
    check("it stores the generated pages (those of the folders of Markdown too) and the files they need (the font CSS and its font, the images, the srcset image, the Client Island JS, the module, the JS of the two layout.html), and not the rendered page (/sw.js is the entry that marks the cache as complete)", kept.length === 17 && ["/", "/docs/a/", "/docs/b/", "/notes/", "/blog/", "/journal/", "/log/", "/logo.svg", "/logo-2x.svg", "/sw.js"].every((p) => kept.includes(p)) && ["/static/fonts.", ".woff2", "/static/img/mark.", "/assets/note.", "/assets/words."].every((part) => kept.some((p) => p.includes(part))) && kept.filter((p) => /^\/assets\/hermet\/markdown\.[0-9a-f]{16}\.js$/.test(p)).length === 2 && !kept.includes("/now"), kept);
    check("the browser reported nothing (no CSP or Trusted Types violation, no error)", errors.length === 0, errors.join(" / "));

    net.down = true;
    const offline = await open("/docs/b/");
    const b1 = offline.response ? await shown(offline.page) : {};
    check("offline, a page that was never opened shows its text, styles, the font, both images, and its Client Island works", offline.response?.status() === 200 && whole(b1, "edition one", "#1f6feb", "ready one"), offline.error || b1);
    check("the browser reported nothing offline", errors.length === 0, errors.join(" / "));
    // 2. A query string
    const query = await open("/docs/b/?utm_source=test");
    check("offline, a stored page opens with a query string in its URL", query.response?.status() === 200 && (await query.page.title()) === "Document B", query.error);
    const rendered = await open("/now");
    check("offline, the page rendered on request does not open (it is not stored)", rendered.response === null, rendered.error);
    errors.length = 0;
    net.down = false;
    // The pages of the folders whose layout.html has a <script>, never opened before
    const jsFirst = await folderJs();
    check("offline, the JS of a folder's layout.html that is loaded later runs and loads a module of the site by name; on the same page the site's Client Island is loaded by the site's own loader, on hover and not before (two loaders, one import map, the element set up once)", journalWhole(jsFirst.journal, "counted one", "ready one") && jsFirst.journal.loaded.length === (engine === "chromium" ? 3 : jsFirst.journal.loaded.length), jsFirst.journal);
    check("offline, the JS of another folder's layout.html, loaded with the page, runs", jsFirst.log.log === "logged one" && JSON.stringify(jsFirst.log.scripts) === JSON.stringify(["/assets/hermet/markdown.js"]), jsFirst.log);
    // Of those pages alone: what the browser says of /now, which did not open, can come after its page is given up (WebKit)
    const onFolders = errors.filter((e) => /^\/(journal|log)\/: /.test(e));
    check("the browser reported nothing on those pages (no double definition of an element, no refusal by the policy)", onFolders.length === 0, onFolders.join(" / "));

    // 3. Online, a page comes from the network: an answer without the version header (as the Worker's, for a URL that is
    //    no longer generated) is shown, and is not stored
    net.tamper.set("/docs/a/", (status, headers, body) => { const h = { ...headers }; delete h["hermet-sw-version"]; return [status, h, Buffer.from(body.toString().replace("edition one", "from the network"))]; });
    const online = await open("/docs/a/");
    check("online, a stored page is answered by the network, not by the stored copy", (await online.page.textContent("#edition")) === "from the network");
    net.tamper.clear();
    net.down = true;
    const again = await open("/docs/a/");
    check("that answer was not stored: offline the page is the one of the installed version", again.response?.status() === 200 && (await again.page.textContent("#edition")) === "edition one", again.error);
    net.down = false;
    await snap("after step 3, before the pages are closed", again.page);
    await closeAll();
    errors.length = 0;

    // 4. Deploy 2: only an image at a fixed URL
    write("logo", original.logo.replace("#1f6feb", "#d1242f"));
    const v2 = await deployed("deploy 2 (the image at a fixed URL)");
    check("a deploy that changes only an image at a fixed URL is a new version", /^[0-9a-f]{16}$/.test(v2) && v2 !== v1, { v1, v2 });
    const keeper = await open("/docs/a/");
    await snap("deploy 2 is served, a page is open, no update yet", keeper.page);
    // A file with other contents than the build recorded (logo.svg changed in deploy 2, so it must be fetched)
    net.tamper.set("/logo.svg", (status, headers) => [status, headers, Buffer.from("<svg xmlns=\"http://www.w3.org/2000/svg\"/>")]);
    net.seen.length = 0;
    await update(keeper.page, "/");
    await until("the new version asked for the file", () => net.seen.includes("/logo.svg"));
    await until("the installation ended", async () => !(await held(keeper.page)).regs[0].installing);
    let after = await held(keeper.page);
    await snap("after the first failed installation", keeper.page);
    check("a file with other contents: the new version is not installed, and its cache is gone", after.regs.length === 1 && !after.regs[0].waiting && JSON.stringify(after.caches) === JSON.stringify([`hermet-sw / ${v1}`, "someone-else"]), after);
    net.tamper.clear();
    net.down = true;
    const still = await open("/docs/b/");
    const b2 = still.response ? await shown(still.page) : {};
    check("the previous version keeps working offline", whole(b2, "edition one", "#1f6feb", "ready one"), still.error ? { error: still.error, held: await held(keeper.page), entries: await keeper.page.evaluate(async () => { const out = {}; for (const name of await caches.keys()) out[name] = (await (await caches.open(name)).keys()).length; return out; }) } : b2);
    net.down = false;
    await still.page.close();
    errors.length = 0;
    const fresh = await open("/docs/b/");
    const b3 = await shown(fresh.page);
    check("online the new image is shown at once, before the new version is installed", b3.logo === "#d1242f" && b3.fixed, b3);
    await update(keeper.page, "/");
    await until("the new version is installed", async () => (await held(keeper.page)).regs[0].waiting);
    after = await held(keeper.page);
    check("the new version is installed and waits while pages of the site are open (both caches are there)", after.regs[0].waiting && after.regs[0].active && JSON.stringify(after.caches) === JSON.stringify([`hermet-sw / ${v1}`, `hermet-sw / ${v2}`, "someone-else"].sort()), after);
    // A deploy that goes back to version 1, which is still active while version 2 waits. Its installation has the
    // cache of the active version before it: a page answered as of another version must not cost that cache
    const cacheOf = (page, name) => page.evaluate(async (name) => (await (await caches.open(name)).keys()).map((r) => new URL(r.url).pathname).sort(), name);
    const active = await cacheOf(keeper.page, `hermet-sw / ${v1}`);
    write("logo", original.logo);
    const back = await deployed("the deploy back to version 1");
    check("a deploy that goes back to the first image is the first version again", back === v1, { v1, back });
    net.tamper.set("/docs/b/", (status, headers, body) => [status, { ...headers, "hermet-sw-version": v2 }, body]);
    await update(keeper.page, "/");
    await until("the installation ended", async () => !(await held(keeper.page)).regs[0].installing);
    await wait(1000);
    after = await held(keeper.page);
    const activeNow = await cacheOf(keeper.page, `hermet-sw / ${v1}`);
    check("going back to the active version while a page is answered as of another version: the active version's cache is as it was", after.regs[0].active && after.caches.includes(`hermet-sw / ${v1}`) && active.length === 17 && JSON.stringify(activeNow) === JSON.stringify(active), { after, activeNow });
    net.tamper.clear();
    net.down = true;
    const rolled = await open("/docs/b/");
    const b4 = rolled.response ? await shown(rolled.page) : {};
    check("and the active version still answers offline, whole", whole(b4, "edition one", "#1f6feb", "ready one"), rolled.error || b4);
    net.down = false;
    await rolled.page.close();
    errors.length = 0;
    // Version 2 again
    write("logo", original.logo.replace("#1f6feb", "#d1242f"));
    const forward = await deployed("the deploy of version 2 again");
    check("the second deploy again is the second version again", forward === v2, { v2, forward });
    await update(keeper.page, "/");
    await until("version 2 waits", async () => { const h = await held(keeper.page); return h.regs[0].waiting && !h.regs[0].installing; });
    await wait(1000);
    check("the new version took over once the pages were closed, and deleted the cache of the one before", await takenOver("the new version takes over", (h) => JSON.stringify(h.caches) === JSON.stringify([`hermet-sw / ${v2}`, "someone-else"]) && !h.regs[0].waiting));
    check("the browser reported nothing", errors.length === 0, errors.join(" / "));

    // 5. Deploy 3: only the pages' policy (Config::web_analytics() adds one host to script-src)
    edit("config", "Config::new()", "Config::new().web_analytics()");
    const before = served;
    const v3 = await deployed("deploy 3 (the policy)");
    const assets = (text) => text.split("\n").filter((l) => /^const (HEADERS_VERSION|HASHED|FIXED) /.test(l)).join("\n");
    const pageUrls = (text) => JSON.stringify(JSON.parse((text.match(/const PAGES = new Map\((\[.*\])\);/) || [])[1] || "[]").map(([u]) => u));
    check("a deploy that changes only the pages' policy is a new version (the same pages and files)", /^[0-9a-f]{16}$/.test(v3) && v3 !== v2 && assets(before) === assets(served) && pageUrls(before) === pageUrls(served), { v2, v3 });
    const policy = await open("/docs/a/");
    check("the page is served with the new policy", policy.csp.includes("https://static.cloudflareinsights.com") && policy.csp.includes("trusted-types hermet-sw; worker-src 'self'"), policy.csp);
    // A page of another version (the answer of another deploy): /docs/b/'s policy changed in deploy 3, so it must be fetched
    net.tamper.set("/docs/b/", (status, headers, body) => [status, { ...headers, "hermet-sw-version": v1 }, body]);
    net.seen.length = 0;
    await update(policy.page, "/");
    await until("the new version asked for the page", () => net.seen.includes("/docs/b/"));
    await until("the installation ended", async () => !(await held(policy.page)).regs[0].installing);
    after = await held(policy.page);
    check("a page of another version: the new version is not installed", after.regs.length === 1 && !after.regs[0].waiting && JSON.stringify(after.caches) === JSON.stringify([`hermet-sw / ${v2}`, "someone-else"]), after);
    net.tamper.clear();
    await update(policy.page, "/");
    await until("version 3 is installed", async () => (await held(policy.page)).regs[0].waiting);
    check("it took over once the pages were closed", await takenOver("version 3 takes over", (h) => JSON.stringify(h.caches) === JSON.stringify([`hermet-sw / ${v3}`, "someone-else"])));
    await closeAll();
    errors.length = 0;

    // 6. Deploy 4: the pages' text and the Client Island's JS, with a tab left open
    const old = await open("/docs/a/");
    const oldJs = (await old.page.content()).match(/\/assets\/note\.[0-9a-f]{16}\.js/)[0];
    edit("doc", "edition one", "edition two");
    edit("note", "ready one", "ready two");
    const v4 = await deployed("deploy 4 (the text and the Client Island)", (text) => !text.includes(oldJs));
    check("deploy 4 is a new version, and the Client Island's file from before is gone from the server", v4 !== v3 && (await direct(oldJs)).status === 404, { v4, old: (await direct(oldJs)).status });
    const meanwhile = await open("/docs/a/");
    const m = await shown(meanwhile.page);
    check("a page opened meanwhile, online, is the new one and gets its new JS from the network", m.edition === "edition two" && m.note === "ready two", m);
    await update(meanwhile.page, "/");
    await until("version 4 is installed", async () => (await held(meanwhile.page)).regs[0].waiting);
    const o = await shown(old.page);
    check("in the tab left open, the Client Island of the old page still loads (from the version it was opened under)", o.edition === "edition one" && o.note === "ready one", o);
    net.down = true;
    const reopened = await open("/docs/b/");
    const r = reopened.response ? await shown(reopened.page) : {};
    check("a page opened offline meanwhile is of the installed version, whole (the old text, the old JS)", whole(r, "edition one", "#d1242f", "ready one"), reopened.error || r);
    net.down = false;
    check("version 4 took over once the pages were closed", await takenOver("version 4 takes over", (h) => JSON.stringify(h.caches) === JSON.stringify([`hermet-sw / ${v4}`, "someone-else"])));
    net.down = true;
    const four = await open("/docs/b/");
    const f = four.response ? await shown(four.page) : {};
    check("and offline the pages are then the new ones, whole", whole(f, "edition two", "#d1242f", "ready two"), four.error || f);
    net.down = false;
    await closeAll();
    errors.length = 0;

    // 7. Deploys 5 and 6: the CSS of a folder of Markdown. The CSS is a <style> of the folder's pages, so a deploy that
    //    changes it is a new version, and the stored pages are the ones with the new CSS
    const look = async (p) => {
      net.down = true;
      const opened = await open(p);
      const got = opened.response
        ? await opened.page.evaluate(() => ({ h1: getComputedStyle(document.querySelector("h1")).color, text: getComputedStyle(document.body).color, standard: getComputedStyle(document.documentElement).colorScheme }))
        : { error: opened.error };
      net.down = false;
      await opened.page.close();
      return got;
    };
    const install = async (what, version) => {
      const driver = await open("/now");
      await update(driver.page, "/");
      await until(`${what} is installed`, async () => (await held(driver.page)).regs[0].waiting);
      return takenOver(`${what} takes over`, (h) => JSON.stringify(h.caches) === JSON.stringify([`hermet-sw / ${version}`, "someone-else"]) && !h.regs[0].waiting);
    };
    const [notes0, blog0] = [await look("/notes/"), await look("/blog/")];
    check("offline, the pages of the two folders of Markdown have the standard CSS and each folder's own", notes0.h1 === "rgb(1, 2, 3)" && blog0.h1 === "rgb(4, 5, 6)" && notes0.standard === "light dark" && blog0.standard === "light dark", { notes0, blog0 });
    write("notesCss", "h1 { color: rgb(7, 8, 9); }\n");
    const vCss = await deployed("deploy 5 (the style.css of one folder)");
    check("a deploy that changes only the style.css of a folder is a new version", /^[0-9a-f]{16}$/.test(vCss) && vCss !== v4, { v4, vCss });
    check("it took over once the pages were closed", await install("the version with the new CSS", vCss));
    const [notes1, blog1] = [await look("/notes/"), await look("/blog/")];
    check("offline, the stored pages of that folder have the new look", notes1.h1 === "rgb(7, 8, 9)", notes1);
    check("and the pages of the other folder are as they were", JSON.stringify(blog1) === JSON.stringify(blog0), blog1);
    fs.rmSync(path.join(root, files.notesCss));
    const vNoCss = await deployed("deploy 6 (the style.css is removed)");
    check("a deploy that removes the style.css is a new version", /^[0-9a-f]{16}$/.test(vNoCss) && vNoCss !== vCss, { vCss, vNoCss });
    check("it took over once the pages were closed", await install("the version without the file", vNoCss));
    const [notes2, blog2] = [await look("/notes/"), await look("/blog/")];
    check("offline, the stored pages of that folder have the standard look", notes2.h1 === notes2.text && notes2.h1 !== "rgb(7, 8, 9)" && notes2.standard === "light dark", notes2);
    check("and the pages of the other folder are still as they were", JSON.stringify(blog2) === JSON.stringify(blog0), blog2);
    check("the browser reported nothing", errors.length === 0, errors.join(" / "));
    await closeAll();
    errors.length = 0;

    // 8. Deploys 7 and 8: the <script> of a folder's layout.html (Issue #350). Its JS is a file of the folder's pages,
    //    named by its contents, so a deploy that changes it is a new version with another file
    const layoutFiles = async () => { const driver = await open("/now"); const got = (await cacheOf(driver.page, (await held(driver.page)).caches.find((name) => name.startsWith("hermet-sw ")))).filter((p) => p.startsWith("/assets/hermet/")); await driver.page.close(); return got; };
    const js0 = await folderJs();
    const files0 = await layoutFiles();
    check("offline, the pages of the two folders run the JS of their layout.html (the site's Client Island is the one of deploy 4)", journalWhole(js0.journal, "counted one", "ready two") && js0.log.log === "logged one" && files0.length === 2, { js0, files0 });
    edit("journal", "counted one", "counted two");
    const vJs = await deployed("deploy 7 (the <script> of one folder's layout.html)");
    check("a deploy that changes only the <script> of a folder's layout.html is a new version", /^[0-9a-f]{16}$/.test(vJs) && vJs !== vNoCss, { vNoCss, vJs });
    check("it took over once the pages were closed", await install("the version with the new JS", vJs));
    const js1 = await folderJs();
    const files1 = await layoutFiles();
    check("offline, the stored pages of that folder run the new JS, whole (the module, the site's Client Island, one import map)", journalWhole(js1.journal, "counted two", "ready two"), js1.journal);
    check("and the pages of the other folder are as they were", JSON.stringify(js1.log) === JSON.stringify(js0.log), js1.log);
    check("the cache has the new file in place of the one from before, and the other folder's file as it was", files1.length === 2 && files1.filter((p) => files0.includes(p)).length === 1, { files0, files1 });
    write("log", original.log.slice(0, original.log.indexOf("\n<script>")) + "\n");
    const vNoJs = await deployed("deploy 8 (the <script> is removed)");
    check("a deploy that removes the <script> is a new version", /^[0-9a-f]{16}$/.test(vNoJs) && vNoJs !== vJs && !fs.readFileSync(path.join(root, files.log), "utf8").includes("<script"), { vJs, vNoJs });
    check("it took over once the pages were closed", await install("the version without the <script>", vNoJs));
    const js2 = await folderJs();
    const files2 = await layoutFiles();
    check("offline, the stored pages of that folder have no JS of their own", js2.log.log === "" && js2.log.scripts.length === 0, js2.log);
    check("and the pages of the other folder still run theirs", JSON.stringify(js2.journal) === JSON.stringify(js1.journal), js2.journal);
    check("the cache has the one file that is left", files2.length === 1 && files1.includes(files2[0]), { files1, files2 });
    check("the browser reported nothing", errors.length === 0, errors.join(" / "));
    await closeAll();
    errors.length = 0;

    // 9. Deploy 9: another scope
    edit("config", 'ServiceWorker::scope("/")', 'ServiceWorker::scope("/docs/")');
    const v5 = await deployed("deploy 9 (the scope /docs/)", (text) => scopeOf(text) === '"/docs/"');
    check("deploy 9 serves a Service Worker for /docs/", /^[0-9a-f]{16}$/.test(v5) && v5 !== vNoJs, v5);
    const scoped = await open("/docs/a/");
    await until("the registration for /docs/ is active", async () => (await held(scoped.page)).regs.some((r) => r.scope === "/docs/" && r.active));
    await update(scoped.page, "/");
    check("the registration of the scope from before removed itself and its caches once its pages were closed; the one for /docs/ has its cache", await takenOver("the registration for / is gone", (h) => h.regs.length === 1 && h.regs[0].scope === "/docs/" && JSON.stringify(h.caches) === JSON.stringify([`hermet-sw /docs/ ${v5}`, "someone-else"])), await held((await open("/now")).page));
    net.down = true;
    const inside = await open("/docs/b/"), outside = await open("/");
    check("offline, a page under the scope opens and a generated page outside it does not", inside.response?.status() === 200 && outside.response === null, { inside: inside.error, outside: outside.error });
    net.down = false;
    await closeAll();
    errors.length = 0;

    // 10. Deploy 10: the site removes its Service Worker
    edit("config", 'ServiceWorker::scope("/docs/")', "ServiceWorker::removed()");
    await deployed("deploy 10 (removed)", (text) => scopeOf(text) === "null");
    const removed = await open("/docs/a/");
    check("the pages no longer register a Service Worker, and their policy has no Trusted Types policy again", removed.csp.includes("trusted-types 'none'") && !removed.csp.includes("worker-src") && !(await removed.page.content()).includes("serviceWorker"), removed.csp);
    await update(removed.page, "/docs/");
    check("no registration is left and none of the caches Hermet made; another cache is left alone", await takenOver("the Service Worker is removed", (h) => h.regs.length === 0 && JSON.stringify(h.caches) === JSON.stringify(["someone-else"])), await held((await open("/now")).page));
    check("the browser reported nothing", errors.length === 0, errors.join(" / "));
  } catch (e) {
    failed++;
    console.log(`NG  the test stopped: ${e.stack || e}`);
  } finally {
    for (const key of Object.keys(files)) write(key, original[key]);
    await browser.close();
    if (profile) fs.rmSync(profile, { recursive: true, force: true });
    proxy.close();
    proxy.closeAllConnections?.();
    dev.kill("SIGTERM");
    await new Promise((r) => (dev.exitCode !== null ? r() : dev.on("exit", r)));
    if (failed) console.log(`\nEnd of the hermet dev log:\n${log.slice(-3000)}`);
  }
  console.log(failed ? `\n${failed} check(s) failed` : "\nAll checks passed");
  process.exit(failed ? 1 : 0);
})();
