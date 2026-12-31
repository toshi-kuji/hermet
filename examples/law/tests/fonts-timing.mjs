// Compares ways of placing the font declarations (plan 11.2). Each run uses a fresh browser:
//  A. open /law/kenpo/7 first
//  B. then move on to /law/kenpo/8 (same browser; part of the font is in the cache)
// Repeats N times and reports the medians. Measures:
//  - FCP (first paint; performance paint entries)
//  - Time until the serif font is shown (when the last font load finished = the last loadingdone, from navigation start)
//  - serifAll: whether the typefaces actually used (CDP CSS.getPlatformFontsForNode) in a body paragraph set in the serif font were all Noto Serif JP
//  - Bytes transferred (HTML, CSS, fonts; bytes received from the network per the DevTools records)
// Usage: node tests/fonts-timing.mjs <URL> [runs]
import { chromium } from "../../../scripts/playwright.mjs";
const base = (process.argv[2] || "http://127.0.0.1:8789").replace(/\/$/, "");
const runs = Number(process.argv[3] || 10);

async function visit(page, cdp, path) {
  const reqs = new Map();
  const onSent = (e) => reqs.set(e.requestId, { ...(reqs.get(e.requestId) || {}), url: e.request.url });
  const onDone = (e) => reqs.set(e.requestId, { ...(reqs.get(e.requestId) || {}), bytes: e.encodedDataLength });
  cdp.on("Network.requestWillBeSent", onSent);
  cdp.on("Network.loadingFinished", onDone);
  await page.goto(base + path, { waitUntil: "load" });
  // Wait until font loading is done (loadingdone): nothing is loading, and nothing new starts for 500 ms after that
  const t = await page.evaluate(async () => {
    const deadline = performance.now() + 15000;
    let quietSince = null;
    // Runs stopped by the deadline are counted separately as "cut off" and left out of the median (the last loadingdone so far is not the time everything arrived;
    // fixed on 2026-11-20 after review)
    let timedOut = true;
    while (performance.now() < deadline) {
      const loading = [...document.fonts].some((f) => f.status === "loading");
      if (document.fonts.size > 0 && !loading) {
        quietSince ??= performance.now();
        if (performance.now() - quietSince >= 500) { timedOut = false; break; }
      } else quietSince = null;
      await new Promise((r) => setTimeout(r, 20));
    }
    const done = window.__fontDone || [];
    const fcp = performance.getEntriesByName("first-contentful-paint")[0]?.startTime ?? null;
    // A body paragraph set in the serif font (headings and small use system-ui). Use CDP to see the typefaces actually used
    // Pick only paragraphs where every element inside (such as the breadcrumb's small) is also set in the serif font
    // Read the family name both with quotes (Chromium, Firefox) and without (WebKit)
    const serifFamily = (e) => /^"?Noto Serif JP"?,/.test(getComputedStyle(e).fontFamily);
    const p = [...document.querySelectorAll("main p")].find((e) => e.textContent.trim().length > 10 && serifFamily(e) && [...e.querySelectorAll("*")].every(serifFamily));
    if (p) p.setAttribute("data-font-probe", "");
    return { fcp, fontsReady: done.length ? Math.max(...done) : null, timedOut, probe: !!p };
  });
  let usedFonts = [];
  if (t.probe) {
    const { root } = await cdp.send("DOM.getDocument", { depth: 0 });
    const { nodeId } = await cdp.send("DOM.querySelector", { nodeId: root.nodeId, selector: "[data-font-probe]" });
    const { fonts } = await cdp.send("CSS.getPlatformFontsForNode", { nodeId });
    usedFonts = fonts.map((f) => ({ name: f.familyName, web: f.isCustomFont }));
  }
  // Whether every character was drawn with the web font (isCustomFont) Noto Serif JP. The name is the one inside the font file ("Noto Serif JP ExtraLight" etc.)
  t.serif = usedFonts.length > 0 && usedFonts.every((f) => f.web && /Noto Serif JP/i.test(f.name));
  usedFonts = usedFonts.map((f) => `${f.name}${f.web ? "" : " (system)"}`);
  t.usedFonts = usedFonts;
  await page.waitForTimeout(300);
  cdp.off("Network.requestWillBeSent", onSent);
  cdp.off("Network.loadingFinished", onDone);
  const kb = (pred) => [...reqs.values()].filter((r) => r.url && pred(new URL(r.url).pathname)).reduce((a, r) => a + (r.bytes || 0), 0) / 1024;
  return { ...t, htmlKB: kb((p) => p === path), cssKB: kb((p) => p.endsWith(".css")), fontKB: kb((p) => p.startsWith("/static/fonts/") && !p.endsWith(".css")) };
}

(async () => {
  const proxy = !base.startsWith("http://127.0.0.1") && process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY } : undefined;
  const browser = await chromium.launch(proxy ? { proxy } : {});
  const out = { A: [], B: [] };
  for (let i = 0; i < runs; i++) {
    const context = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {});
    const page = await context.newPage();
    const cdp = await context.newCDPSession(page);
    await cdp.send("Network.enable");
    await cdp.send("DOM.enable");
    await cdp.send("CSS.enable");
    // Set up before opening the page: record when each font load finishes (from navigation start). The last time is "until the serif font is ready"
    // (independent of when measuring started; fixed on 2026-11-20 after review. Before, measuring started after load, and that wait plus 2 frames were added to the number)
    await page.addInitScript(() => { window.__fontDone = []; document.fonts.addEventListener("loadingdone", () => window.__fontDone.push(performance.now())); });
    out.A.push(await visit(page, cdp, "/law/kenpo/7"));
    out.B.push(await visit(page, cdp, "/law/kenpo/8"));
    await context.close();
  }
  await browser.close();
  const med = (xs) => { const s = [...xs].sort((a, b) => a - b); return s[Math.floor(s.length / 2)]; };
  for (const k of ["A", "B"]) {
    const l = out[k];
    console.log(JSON.stringify({ case: k === "A" ? "A first /law/kenpo/7" : "B then /law/kenpo/8", runs: l.length, fcp: Math.round(med(l.map((x) => x.fcp))), fontsReady: Math.round(med(l.filter((x) => !x.timedOut && x.fontsReady !== null).map((x) => x.fontsReady))), fontsReadyRuns: l.filter((x) => !x.timedOut && x.fontsReady !== null).length, timedOut: l.filter((x) => x.timedOut).length, htmlKB: +med(l.map((x) => x.htmlKB)).toFixed(1), cssKB: +med(l.map((x) => x.cssKB)).toFixed(1), fontKB: Math.round(med(l.map((x) => x.fontKB))), serifAll: l.every((x) => x.serif), noFontEvents: l.filter((x) => x.fontsReady === null).length, usedFonts: [...new Set(l.flatMap((x) => x.usedFonts))] }));
  }
  console.log(`url: ${base}`);
})().catch((e) => { console.error(e); process.exit(2); });
