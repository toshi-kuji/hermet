// Chromium checks of this test site on hermet dev (Issue #53). Needs Playwright.
// Usage, after hermet build: sh ../../scripts/with-hermet-dev.sh 8793 / default node tests/loading.cjs http://127.0.0.1:8793
//  1. A library in src/modules/ (uPlot): the page's Client Island loads it with import("uplot") and draws the chart. The
//     policy is the one every Hermet site has (scripts by hash only, Trusted Types), and nothing is reported against it.
//     The import map names the library's URL and its integrity; the library is fetched only where it is imported.
//     A same-site script the import map does not name is still refused
//  2. load="hover": the Client Island's JS is not fetched with the page. It is fetched once, when the pointer first comes
//     over its element, when the keyboard focus first enters it, or on the first touch; the first tap itself is not
//     replayed (the second one is handled)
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
  // A touch screen: the first tap starts the load and is not replayed
  const touch = await visit("/", { hasTouch: true, isMobile: true, viewport: { width: 390, height: 800 } });
  await touch.page.tap("x-reveal button");
  await ready(touch);
  check("the first tap fetches the JS; the tap itself is not replayed", revealJs(touch).length === 1 && (await reveal(touch)).state === "ready" && !(await reveal(touch)).shown, JSON.stringify(await reveal(touch)));
  await touch.page.tap("x-reveal button");
  check("the second tap shows the text", (await reveal(touch)).shown && touch.errors.length === 0, JSON.stringify(await reveal(touch)) + touch.errors.join(" / "));

  await browser.close();
  console.log(ng === 0 ? "All checks passed" : `${ng} check(s) failed`);
  process.exit(ng === 0 ? 0 : 1);
})().catch((e) => { console.error(e); process.exit(1); });
