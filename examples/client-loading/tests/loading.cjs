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
  // The loader's own steps, with the page's loader text: its elements are replaced by three (two that share a file) and
  // its import() by a function that records the call. Run here, in Node, where each call can be counted and made to fail
  const loaderText = (home.html.match(/<script>(\(\(\)=>\{const m=new Map\(\[.*?)<\/script>/) || [])[1] || "";
  const stubbed = loaderText.replace(/new Map\(\[.*?\]\)/, 'new Map([["x-a","/a.js"],["x-b","/a.js"],["x-c","/c.js"]])').replace("import(u)", "imp(u)");
  check("the loader's text is the one this check knows", stubbed.includes('["x-b","/a.js"]') && stubbed.includes("imp(u)") && !stubbed.includes("import("), loaderText.slice(0, 200));
  const calls = [], handlers = {};
  let fail = true;
  new Function("addEventListener", "imp", stubbed)((type, fn) => { handlers[type] = fn; }, (u) => { calls.push(u); return fail ? Promise.reject(new Error("offline")) : Promise.resolve({}); });
  const over = (type, ...names) => handlers[type]({ composedPath: () => [...names.map((localName) => ({ localName })), {}, {}] });
  const settled = () => new Promise((resolve) => setTimeout(resolve, 0));
  over("pointerover", "p", "x-a", "x-b", "body");
  over("focusin", "x-b");
  check("an element inside another that shares its file: the file is imported once", calls.join(" ") === "/a.js", calls.join(" "));
  await settled();
  over("pointerover", "x-b");
  check("after a failed import, either of the file's elements tries again", calls.join(" ") === "/a.js /a.js", calls.join(" "));
  fail = false;
  await settled();
  over("pointerover", "x-b");
  over("focusin", "x-c");
  await settled();
  over("pointerover", "x-a", "x-b");
  over("focusin", "x-c");
  check("each file is imported once more, and nothing after that", calls.join(" ") === "/a.js /a.js /a.js /c.js", calls.join(" "));
  let walked = 0;
  handlers.pointerover({ composedPath: () => { walked++; return []; } });
  check("once every file has been imported, the listener returns without walking the path", walked === 0, String(walked));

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

  await browser.close();
  console.log(ng === 0 ? "All checks passed" : `${ng} check(s) failed`);
  process.exit(ng === 0 ? 0 : 1);
})().catch((e) => { console.error(e); process.exit(1); });
