// Chromium checks of this test site on hermet dev (Issue #53). Needs Playwright.
// Usage, after hermet build: sh ../../scripts/with-hermet-dev.sh 8793 / default node tests/loading.cjs http://127.0.0.1:8793
//  1. A library in src/modules/ (uPlot): the page's Client Island loads it with import("uplot") and draws the chart. The
//     policy is the one every Hermet site has (scripts by hash only, Trusted Types), and nothing is reported against it.
//     The import map names the library's URL and its integrity; the library is fetched only where it is imported.
//     A same-site script the import map does not name is still refused
//  2. load="hover": the Client Island's JS is not fetched with the page. It is fetched once, when the pointer first comes
//     over its element, when the keyboard focus first enters it, or on the first touch; the first tap itself is not
//     replayed (the second one is handled). The loader imports a file that several elements share once, tries again
//     after a failed import, and does nothing once every file is imported
//  4. load="visible": the JS of an element far down the page is not fetched with the page. It is fetched once, when the
//     element comes within 200 px of the screen; an element that a Server Island returns, or that is added inside a
//     shadow root, is found too
//  5. load="media (max-width: 600px)": the JS is not fetched on a wide screen. It is fetched once when the screen becomes
//     narrow, or with the page on a narrow screen, and only on a page that has the element
//  3. for="x-chart": the chart's JS is in the <head> of the pages that have an <x-chart>, and not of the others, on a page
//     rendered on request and on a page generated at build time. The policy is the same on both. A page whose Server
//     Island returns the chart gets the JS ahead of the Island's fragment, and the chart is drawn
const { chromium } = require("playwright");
const crypto = require("crypto");
const B = (process.argv[2] || "http://127.0.0.1:8793").replace(/\/$/, "");
(async () => {
  const browser = await chromium.launch();
  let ng = 0;
  const check = (name, ok, extra = "") => { if (!ok) ng++; console.log(`${ok ? "OK  " : "NG  "} ${name}${extra ? " | " + extra : ""}`); };
  // A page of its own for each visit: what it fetched, and what the browser reported (console errors, uncaught errors)
  const visit = async (path, context = {}) => {
    const page = await (await browser.newContext(context)).newPage();
    const errors = [], fetched = [];
    page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
    page.on("pageerror", (e) => errors.push(String(e)));
    page.on("request", (r) => fetched.push(new URL(r.url()).pathname));
    const res = await page.goto(B + path);
    return { page, errors, fetched, csp: res.headers()["content-security-policy"] || "", html: await res.text() };
  };
  const scriptSrc = (csp) => ((csp.split(";").map((d) => d.trim()).find((d) => d.startsWith("script-src ")) || "").split(/\s+/)).slice(1);
  const sha256 = (text) => "sha256-" + crypto.createHash("sha256").update(text).digest("base64");

  // 1. The library
  const chart = await visit("/chart");
  await chart.page.waitForSelector('x-chart[data-state="drawn"]', { timeout: 10000 }).catch(() => {});
  const drawn = await chart.page.evaluate(() => {
    const el = document.querySelector("x-chart"), canvas = el.querySelector("canvas");
    return { state: el.dataset.state, canvas: !!canvas, width: canvas ? canvas.getBoundingClientRect().width : 0 };
  });
  check("the Client Island drew the chart with the library (a canvas, 480 px wide)", drawn.state === "drawn" && drawn.canvas && drawn.width === 480, JSON.stringify(drawn));
  check("the browser reported nothing (no CSP or Trusted Types violation, no error)", chart.errors.length === 0, chart.errors.join(" / "));
  const sources = scriptSrc(chart.csp);
  check("script-src is hashes only", sources.length > 0 && sources.every((s) => /^'sha256-[A-Za-z0-9+/]{43}='$/.test(s)), sources.join(" "));
  check("the policy still asks for Trusted Types", chart.csp.includes("require-trusted-types-for 'script'; trusted-types 'none'"), chart.csp);
  const mapText = (chart.html.match(/<script type="importmap">([^<]*)<\/script>/) || [])[1] || "";
  const map = mapText ? JSON.parse(mapText) : { imports: {}, integrity: {} };
  const url = map.imports.uplot || "";
  check("the import map names the library's URL", /^\/assets\/uplot\.[0-9a-f]{16}\.js$/.test(url), mapText);
  check("the policy allows the import map by its hash", sources.includes(`'${sha256(mapText)}'`), sha256(mapText));
  const file = await (await fetch(B + url)).text();
  check("the import map gives the library's integrity, and the policy has the same hash", map.integrity[url] === sha256(file) && sources.includes(`'${sha256(file)}'`), `${map.integrity[url]} / file ${sha256(file)}`);
  check("the import map comes before the first module script", chart.html.indexOf('<script type="importmap">') < chart.html.indexOf('<script type="module"'));
  check("the library is not a <script> of the page: it is fetched because the Client Island imports it", !chart.html.includes(`src="${url}"`) && chart.fetched.includes(url), chart.fetched.join(" "));
  const home = await visit("/");
  await home.page.waitForLoadState("networkidle");
  check("a page that imports nothing does not fetch the library", !home.fetched.some((p) => p.startsWith("/assets/uplot.")) && home.errors.length === 0, home.fetched.join(" ") + " " + home.errors.join(" / "));
  const homeFetched = home.fetched.join(" ");
  // Last on this page: the refusal is reported in the console
  const refused = await chart.page.evaluate((u) => import(u + "?other").then(() => "loaded", () => "refused"), url);
  check("a same-site script the import map does not name is refused", refused === "refused", refused);

  // 2. load="hover"
  const revealJs = (v) => v.fetched.filter((p) => p.startsWith("/assets/reveal."));
  const reveal = (v) => v.page.evaluate(() => {
    const el = document.querySelector("x-reveal");
    return { defined: !!customElements.get("x-reveal"), state: el.dataset.state || "", shown: !el.querySelector("p").hidden };
  });
  const ready = (v) => v.page.waitForSelector('x-reveal[data-state="ready"]', { timeout: 10000 }).catch(() => {});
  const loaderAt = home.html.indexOf("pointerover"), mapAt = home.html.indexOf('<script type="importmap">');
  check("the page has the loader, after the import map", mapAt >= 0 && loaderAt > mapAt, `${mapAt} ${loaderAt}`);
  check("the JS is not a <script> of the page, and is not fetched with it", !/src="\/assets\/reveal\./.test(home.html) && revealJs(home).length === 0 && !(await reveal(home)).defined, JSON.stringify(await reveal(home)));
  const homeSources = scriptSrc(home.csp);
  check("script-src is still hashes only", homeSources.length > 0 && homeSources.every((s) => /^'sha256-[A-Za-z0-9+/]{43}='$/.test(s)), homeSources.join(" "));
  await home.page.hover("x-reveal button");
  await ready(home);
  check("hovering the element fetches its JS, and the element starts", revealJs(home).length === 1 && (await reveal(home)).state === "ready", revealJs(home).join(" "));
  await home.page.click("x-reveal button");
  await home.page.hover("h1");
  await home.page.hover("x-reveal button");
  check("a click then shows the text, and hovering again fetches nothing more", (await reveal(home)).shown && revealJs(home).length === 1, JSON.stringify(await reveal(home)));
  check("the browser reported nothing", home.errors.length === 0, home.errors.join(" / "));
  // The keyboard: Tab moves the focus to the link, then to the button
  const keys = await visit("/");
  await keys.page.keyboard.press("Tab");
  check("the focus on another element fetches nothing", revealJs(keys).length === 0, revealJs(keys).join(" "));
  await keys.page.keyboard.press("Tab");
  await ready(keys);
  await keys.page.keyboard.press("Enter");
  check("the keyboard focus entering the element fetches its JS, and Enter then shows the text", revealJs(keys).length === 1 && (await reveal(keys)).shown && keys.errors.length === 0, JSON.stringify(await reveal(keys)) + keys.errors.join(" / "));
  // A touch screen: the first tap starts the load and is not replayed. The file is held back until the tap is over, so
  // the tap cannot be one the JS handled itself (on a fast connection the file could arrive between the touch and the click)
  const touch = await visit("/", { hasTouch: true, isMobile: true, viewport: { width: 390, height: 800 } });
  let release;
  const held = new Promise((resolve) => { release = resolve; });
  await touch.page.route(/\/assets\/reveal\./, async (route) => { await held; await route.continue(); });
  const asked = touch.page.waitForRequest(/\/assets\/reveal\./, { timeout: 10000 }).catch(() => null);
  await touch.page.tap("x-reveal button");
  await asked;
  check("the first tap asks for the JS, and the tap is over before the JS arrives", revealJs(touch).length === 1 && !(await reveal(touch)).defined && !(await reveal(touch)).shown, JSON.stringify(await reveal(touch)));
  release();
  await ready(touch);
  check("the JS then arrives and the element starts; the tap itself is not replayed", revealJs(touch).length === 1 && (await reveal(touch)).state === "ready" && !(await reveal(touch)).shown, JSON.stringify(await reveal(touch)));
  await touch.page.tap("x-reveal button");
  check("the second tap shows the text", (await reveal(touch)).shown && touch.errors.length === 0, JSON.stringify(await reveal(touch)) + touch.errors.join(" / "));
  // The loader's own steps, with the page's loader text: its elements are replaced by a few with short names (some share
  // a file) and its import() by a function that records the call. Run here, in Node, where each call can be counted and
  // made to fail, with stand-ins for what the loader uses of the browser
  const loaderText = (home.html.match(/<script>(\(\(\)=>\{let p=0.*?)<\/script>/) || [])[1] || "";
  const stubbed = loaderText
    .replace(/const h=new Map\(\[.*?\]\)/, 'const h=new Map([["x-a","/a.js"],["x-b","/a.js"],["x-c","/c.js"]])')
    .replace(/const v=new Map\(\[.*?\]\),q=new Map\(\[.*?\]\),Q=\{.*?\}/, 'const v=new Map([["x-v","/v.js"],["x-w","/v.js"]]),q=new Map([["x-m","/m.js"]]),Q={"x-m":"(max-width: 1px)"}')
    .replace("import(u)", "imp(u)");
  check("the loader's text is the one this check knows", stubbed.includes('["x-b","/a.js"]') && stubbed.includes('["x-w","/v.js"]') && stubbed.includes("imp(u)") && !stubbed.includes("import("), loaderText.slice(0, 200));
  const el = (localName, children = [], shadowRoot = null) => ({ nodeType: 1, localName, children, shadowRoot, isConnected: true });
  const start = (html) => {
    const t = { calls: [], handlers: {}, fail: false, observed: new Set(), roots: [], stopped: [], media: {} };
    class IO { constructor(fn, options) { t.io = fn; t.ioOptions = options; } observe(n) { t.observed.add(n); } disconnect() { t.stopped.push("io"); } }
    class MO { constructor(fn) { t.mo = fn; } observe(root) { t.roots.push(root); } disconnect() { t.stopped.push("mo"); } }
    const matchMedia = (query) => (t.media[query] = t.media[query] || { matches: false, listeners: [], addEventListener(type, fn) { this.listeners.push(fn); } });
    // The browser's attachShadow, as far as the loader uses it: it makes the root and returns it
    t.Element = function () {};
    t.Element.prototype.attachShadow = function () { return (this.shadowRoot = { children: [] }); };
    new Function("addEventListener", "imp", "IntersectionObserver", "MutationObserver", "matchMedia", "document", "Element", stubbed)(
      (type, fn) => { t.handlers[type] = fn; }, (u) => { t.calls.push(u); return t.fail ? Promise.reject(new Error("offline")) : Promise.resolve({}); }, IO, MO, matchMedia, { children: [html], documentElement: html }, t.Element);
    t.over = (type, ...names) => t.handlers[type]({ composedPath: () => [...names.map((localName) => ({ localName })), {}, {}] });
    return t;
  };
  const settled = () => new Promise((resolve) => setTimeout(resolve, 0));
  // Hover
  const hov = start(el("html"));
  hov.fail = true;
  hov.over("pointerover", "p", "x-a", "x-b", "body");
  hov.over("focusin", "x-b");
  check("an element inside another that shares its file: the file is imported once", hov.calls.join(" ") === "/a.js", hov.calls.join(" "));
  await settled();
  hov.over("pointerover", "x-b");
  check("after a failed import, either of the file's elements tries again", hov.calls.join(" ") === "/a.js /a.js", hov.calls.join(" "));
  hov.fail = false;
  await settled();
  hov.over("pointerover", "x-b");
  hov.over("focusin", "x-c");
  await settled();
  hov.over("pointerover", "x-a", "x-b");
  hov.over("focusin", "x-c");
  hov.over("pointerover", "x-v", "x-m");
  check("each file is imported once more, and nothing after that (an element of load=\"visible\" or \"media\" is not loaded by a hover)", hov.calls.join(" ") === "/a.js /a.js /a.js /c.js", hov.calls.join(" "));
  let walked = 0;
  hov.handlers.pointerover({ composedPath: () => { walked++; return []; } });
  check("once every file has been imported, the listener returns without walking the path", walked === 0, String(walked));
  // Visible and media: the elements are found in the document, in what is added later, and in shadow roots
  const xv = el("x-v"), xm = el("x-m"), xa = el("x-a");
  const doc = el("html", [el("body", [xv, xa, el("div", [xm])])]);
  const see = start(doc);
  const query = see.media["(max-width: 1px)"];
  check("the loader watches the document, each element of load=\"visible\" in it, and the media query of the element that is there",
    see.roots.length === 1 && see.roots[0].documentElement === doc && see.observed.size === 1 && see.observed.has(xv) && !!query && query.listeners.length === 1 && Object.keys(see.media).length === 1 && see.ioOptions.rootMargin === "200px" && see.calls.length === 0,
    `${see.roots.length} ${see.observed.size} ${Object.keys(see.media)} ${JSON.stringify(see.ioOptions)} ${see.calls}`);
  const added = el("x-v"), inShadow = el("x-v"), shadow = { children: [el("p", [inShadow, el("x-m")])] };
  see.mo([{ addedNodes: [{ nodeType: 3 }, el("section", [added, el("div", [], shadow)])] }]);
  check("an element added later is watched, and so is one inside a shadow root (which is then watched too); the media query is asked once",
    see.observed.has(added) && see.observed.has(inShadow) && see.observed.size === 3 && see.roots.includes(shadow) && query.listeners.length === 1, `${see.observed.size} ${see.roots.length} ${query.listeners.length}`);
  see.fail = true;
  see.io([{ isIntersecting: false, target: xv }]);
  check("an element that is not near the screen loads nothing", see.calls.length === 0, see.calls.join(" "));
  see.io([{ isIntersecting: true, target: xv }, { isIntersecting: true, target: added }]);
  await settled();
  see.fail = false;
  see.io([{ isIntersecting: true, target: inShadow }]);
  await settled();
  see.io([{ isIntersecting: true, target: xv }]);
  check("an element near the screen loads its file once; after a failed import, the next one tries again", see.calls.join(" ") === "/v.js /v.js" && see.stopped.length === 0, see.calls.join(" ") + " " + see.stopped);
  query.listeners[0]();
  check("a media query that does not match loads nothing", see.calls.length === 2, see.calls.join(" "));
  query.matches = true;
  query.listeners[0]();
  query.listeners[0]();
  await settled();
  check("when the query starts to match, the file is loaded once; with nothing left to load, the loader stops watching", see.calls.join(" ") === "/v.js /v.js /m.js" && see.stopped.sort().join(" ") === "io mo", see.calls.join(" ") + " | " + see.stopped);
  // After it has stopped, the loader watches nothing again: not when the document has been parsed, not for a new shadow root
  const rootsAtStop = see.roots.length;
  doc.children.push(el("div", [], { children: [el("x-v")] }));
  see.handlers.DOMContentLoaded();
  const lateHost = el("div");
  const lateRoot = see.Element.prototype.attachShadow.call(lateHost, { mode: "open" });
  check("once stopped, the end of parsing and a new shadow root start no watching again (attachShadow still returns its root)", see.roots.length === rootsAtStop && lateRoot === lateHost.shadowRoot && see.observed.size === 3, `${see.roots.length} ${rootsAtStop} ${see.observed.size}`);
  // A shadow root attached to an element that is already in the page, and an element put in it afterwards
  const hostFirst = el("div"), rootLater = start(el("html", [el("body", [hostFirst])]));
  check("before the document has been parsed, nothing is found in a page without the elements", rootLater.observed.size === 0 && rootLater.roots.length === 1, `${rootLater.observed.size} ${rootLater.roots.length}`);
  const attached = rootLater.Element.prototype.attachShadow.call(hostFirst, { mode: "open" });
  const inLater = el("x-v");
  rootLater.mo([{ addedNodes: [inLater] }]);
  check("a shadow root attached to an element already in the page is watched, and an element put in it is found", rootLater.roots.includes(attached) && rootLater.observed.has(inLater), `${rootLater.roots.length} ${rootLater.observed.size}`);
  rootLater.handlers.DOMContentLoaded();
  check("while there is something to load, the end of parsing reads the document once more", rootLater.roots.length >= 3, String(rootLater.roots.length));
  // An element of load="media" that was removed before the query matched does not load its file
  const gone = el("x-m"), goneDoc = start(el("html", [gone]));
  const goneQuery = goneDoc.media["(max-width: 1px)"];
  gone.isConnected = false;
  goneQuery.matches = true;
  goneQuery.listeners[0]();
  check("when the query starts to match after the element was removed, nothing is loaded", goneDoc.calls.length === 0, goneDoc.calls.join(" "));
  goneDoc.mo([{ addedNodes: [el("x-m")] }]);
  check("an element that arrives after that loads the file, and the query is still asked once", goneDoc.calls.join(" ") === "/m.js" && goneQuery.listeners.length === 1, goneDoc.calls.join(" ") + " " + goneQuery.listeners.length);
  const matching = start(el("html", [el("x-a"), el("p")]));
  check("a page without the element does not ask the media query", Object.keys(matching.media).length === 0 && matching.calls.length === 0, Object.keys(matching.media).join(" "));
  const lateMedia = start(el("html"));
  lateMedia.media["(max-width: 1px)"] = { matches: true, listeners: [], addEventListener(type, fn) { this.listeners.push(fn); } };
  lateMedia.mo([{ addedNodes: [el("x-m")] }]);
  check("an element that arrives while the query matches loads its file at once", lateMedia.calls.join(" ") === "/m.js", lateMedia.calls.join(" "));

  // 3. for="x-chart"
  const chartTag = /<script type="module" src="\/assets\/chart\.[0-9a-f]{16}\.js" integrity="sha256-[^"]+"><\/script>/;
  const headOf = (html) => html.slice(0, html.indexOf("</head>"));
  check("the page with the chart has the chart's JS in its <head>", chartTag.test(headOf(chart.html)), headOf(chart.html).slice(-300));
  check("the page without the chart does not, and does not fetch it", !home.html.includes("/assets/chart.") && !homeFetched.includes("/assets/chart."), homeFetched);
  check("the policy is the same on both pages", home.csp === chart.csp && home.csp.length > 0, `${home.csp.length} / ${chart.csp.length}`);
  for (const [path, has] of [["/generated/chart/", true], ["/generated/plain/", false]]) {
    const v = await visit(path);
    if (has) await v.page.waitForSelector('x-chart[data-state="drawn"]', { timeout: 10000 }).catch(() => {});
    else await v.page.waitForLoadState("networkidle");
    const drawnThere = await v.page.evaluate(() => !!document.querySelector('x-chart[data-state="drawn"] canvas'));
    check(`${path} (generated at build time) ${has ? "has the chart's JS in its <head> and draws the chart" : "has no chart JS and fetches none"}`,
      chartTag.test(headOf(v.html)) === has && v.fetched.some((p) => p.startsWith("/assets/chart.")) === has && drawnThere === has && v.errors.length === 0, v.fetched.join(" ") + " " + v.errors.join(" / "));
    check(`${path} has the policy of the other pages`, v.csp === chart.csp, v.csp.length);
  }
  const late = await visit("/late");
  await late.page.waitForSelector('[data-island="late-chart"] x-chart[data-state="drawn"]', { timeout: 10000 }).catch(() => {});
  const lateTag = late.html.match(/<script type="module" async src="(\/assets\/chart\.[0-9a-f]{16}\.js)" integrity="sha256-[^"]+"><\/script>/);
  check("/late: the page's <head> has no chart JS (the page itself has no <x-chart>)", !headOf(late.html).includes("/assets/chart."), headOf(late.html).slice(-300));
  check("/late: the chart's JS comes ahead of the Server Island's fragment", !!lateTag && late.html.indexOf(lateTag[0]) > late.html.indexOf("</head>") && late.html.indexOf(lateTag[0]) < late.html.indexOf('<hermet-patch for="late-chart"'), lateTag ? lateTag[0] : "no script");
  const lateDrawn = await late.page.evaluate(() => !!document.querySelector('[data-island="late-chart"] x-chart[data-state="drawn"] canvas'));
  check("/late: the chart from the Server Island is drawn, and the browser reported nothing", lateDrawn && late.errors.length === 0, late.errors.join(" / "));

  // 4. load="visible"
  const seenJs = (v) => v.fetched.filter((p) => p.startsWith("/assets/seen."));
  const seenState = (v) => v.page.evaluate(() => ({ defined: !!customElements.get("x-seen"), states: [...document.querySelectorAll("x-seen")].map((el) => el.dataset.state || "") }));
  const frames = (v) => v.page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(resolve, 100)))));
  const far = await visit("/");
  await far.page.waitForLoadState("networkidle");
  check("the JS of an element far down the page is not a <script> of the page, and is not fetched with it", !/src="\/assets\/seen\./.test(far.html) && seenJs(far).length === 0 && !(await seenState(far)).defined, seenJs(far).join(" "));
  // Where the element is 400 px below the bottom of the screen, then 100 px: the load starts within 200 px
  const below = (px) => far.page.evaluate((px) => { const el = document.querySelector("x-seen"); scrollTo(0, el.getBoundingClientRect().top + scrollY - innerHeight - px); }, px);
  await below(400);
  await frames(far);
  check("scrolling to 400 px above the element fetches nothing", seenJs(far).length === 0, seenJs(far).join(" "));
  await below(100);
  await far.page.waitForSelector('x-seen[data-state="ready"]', { timeout: 10000 }).catch(() => {});
  const onScreen = await far.page.evaluate(() => document.querySelector("x-seen").getBoundingClientRect().top < innerHeight);
  check("at 100 px from the screen the JS is fetched and the element starts, before it is on screen", seenJs(far).length === 1 && (await seenState(far)).states.join() === "ready" && !onScreen, seenJs(far).join(" ") + " " + onScreen);
  await far.page.evaluate(() => scrollTo(0, 0));
  await frames(far);
  await far.page.evaluate(() => document.querySelector("x-seen").scrollIntoView());
  await frames(far);
  check("coming on screen again fetches nothing more, and the browser reported nothing", seenJs(far).length === 1 && far.errors.length === 0, seenJs(far).join(" ") + far.errors.join(" / "));
  await late.page.waitForSelector('[data-island="late-seen"] x-seen[data-state="ready"]', { timeout: 10000 }).catch(() => {});
  check("/late: an element that a Server Island returns on screen is found, and its JS is fetched", seenJs(late).length === 1 && (await seenState(late)).states.join() === "ready" && late.errors.length === 0, seenJs(late).join(" ") + late.errors.join(" / "));
  // An element inside a shadow root, added by a script after the page was parsed (the chart's page has no <x-seen>)
  await chart.page.evaluate(() => {
    const host = document.createElement("div");
    host.id = "shadow-host";
    host.attachShadow({ mode: "open" });
    document.querySelector("main").prepend(host);
  });
  await frames(chart);
  const beforeShadow = seenJs(chart).length, errorsBeforeShadow = chart.errors.length;
  await chart.page.evaluate(() => { document.querySelector("#shadow-host").shadowRoot.append(document.createElement("x-seen")); });
  await chart.page.waitForFunction(() => document.querySelector("#shadow-host").shadowRoot.querySelector('x-seen[data-state="ready"]'), null, { timeout: 10000 }).catch(() => {});
  // (the chart's page has one error from before: the refused import of section 1)
  check("an element added inside a shadow root on screen is found, and its JS is fetched; the browser reported nothing more", beforeShadow === 0 && seenJs(chart).length === 1 && chart.errors.length === errorsBeforeShadow, `${beforeShadow} ${seenJs(chart).join(" ")} ${chart.errors.slice(errorsBeforeShadow).join(" / ")}`);
  // The same, with the shadow root attached after its element is in the page (a fresh page: nothing is loaded yet)
  const rooted = await visit("/chart");
  await rooted.page.waitForLoadState("networkidle");
  await rooted.page.evaluate(() => {
    const host = document.createElement("div");
    host.id = "late-root";
    document.querySelector("main").prepend(host);
  });
  await frames(rooted);
  await rooted.page.evaluate(() => {
    const root = document.querySelector("#late-root").attachShadow({ mode: "open" });
    root.append(document.createElement("x-seen"));
  });
  await rooted.page.waitForFunction(() => document.querySelector("#late-root").shadowRoot.querySelector('x-seen[data-state="ready"]'), null, { timeout: 10000 }).catch(() => {});
  check("a shadow root attached to an element already in the page: an element put in it is found, and its JS is fetched", seenJs(rooted).length === 1 && rooted.errors.length === 0, seenJs(rooted).join(" ") + rooted.errors.join(" / "));

  // 5. load="media (max-width: 600px)"
  const narrowJs = (v) => v.fetched.filter((p) => p.startsWith("/assets/narrow."));
  const narrowState = (v) => v.page.evaluate(() => ({ defined: !!customElements.get("x-narrow"), state: (document.querySelector("x-narrow") || { dataset: {} }).dataset.state || "" }));
  check("on a wide screen the JS is not a <script> of the page, and is not fetched", !/src="\/assets\/narrow\./.test(far.html) && narrowJs(far).length === 0 && narrowJs(home).length === 0 && !(await narrowState(far)).defined, narrowJs(far).join(" "));
  await far.page.setViewportSize({ width: 390, height: 800 });
  await far.page.waitForSelector('x-narrow[data-state="ready"]', { timeout: 10000 }).catch(() => {});
  check("when the screen becomes narrow the JS is fetched and the element starts", narrowJs(far).length === 1 && (await narrowState(far)).state === "ready", narrowJs(far).join(" "));
  await far.page.setViewportSize({ width: 1280, height: 720 });
  await far.page.setViewportSize({ width: 390, height: 800 });
  await frames(far);
  check("matching again fetches nothing more, and the browser reported nothing", narrowJs(far).length === 1 && far.errors.length === 0, narrowJs(far).join(" ") + far.errors.join(" / "));
  const phone = await visit("/", { viewport: { width: 390, height: 800 } });
  await phone.page.waitForSelector('x-narrow[data-state="ready"]', { timeout: 10000 }).catch(() => {});
  check("on a narrow screen the JS is fetched with the page's first reading, and the element starts", narrowJs(phone).length === 1 && (await narrowState(phone)).state === "ready" && phone.errors.length === 0, narrowJs(phone).join(" ") + phone.errors.join(" / "));
  const phoneChart = await visit("/chart", { viewport: { width: 390, height: 800 } });
  await phoneChart.page.waitForLoadState("networkidle");
  check("a page without the element fetches nothing, on a narrow screen too, and the browser reported nothing", narrowJs(phoneChart).length === 0 && seenJs(phoneChart).length === 0 && phoneChart.errors.length === 0, phoneChart.fetched.join(" ") + phoneChart.errors.join(" / "));
  // An element that was in the page and has been removed when the query starts to match (on the fresh wide page above)
  await rooted.page.evaluate(() => { document.querySelector("main").append(document.createElement("x-narrow")); });
  await frames(rooted);
  await rooted.page.evaluate(() => { document.querySelector("x-narrow").remove(); });
  await rooted.page.setViewportSize({ width: 390, height: 800 });
  await frames(rooted);
  check("when the screen becomes narrow after the element was removed, its JS is not fetched", narrowJs(rooted).length === 0, narrowJs(rooted).join(" "));
  await rooted.page.evaluate(() => { document.querySelector("main").append(document.createElement("x-narrow")); });
  await rooted.page.waitForSelector('x-narrow[data-state="ready"]', { timeout: 10000 }).catch(() => {});
  check("an element added while the screen is narrow fetches it, and the browser reported nothing", narrowJs(rooted).length === 1 && rooted.errors.length === 0, narrowJs(rooted).join(" ") + rooted.errors.join(" / "));

  await browser.close();
  console.log(ng === 0 ? "All checks passed" : `${ng} check(s) failed`);
  process.exit(ng === 0 ? 0 : 1);
})().catch((e) => { console.error(e); process.exit(1); });
