// Runtime regression checks for deferred Client Island loading in Chromium against hermet dev.
// Verifies:
//  - loading / at 1280x800 fetches only the 2 eager module scripts (headline, theme_toggle) before scrolling
//  - anchor jumps to #cache, #rust, #ai, and #start load and upgrade each deferred island cleanly
//  - loading /guide/forms at 1280x800 (< 1320px) never fetches outline JS, while resizing to 1320px fetches and activates x-outline
//  - zero console, page, CSP, or Trusted Types errors across all scenarios
// Exits with status 1 if a check fails.
//
// Usage, in website/ after hermet build:
//   sh ../scripts/with-hermet-dev.sh 8787 / default node tests/lazy-islands.cjs http://127.0.0.1:8787
const { chromium } = require("playwright");

const base = process.argv[2];
if (!base) { console.error("usage: node tests/lazy-islands.cjs <base URL>"); process.exit(2); }

let failed = 0;
const check = (name, ok, detail) => {
  console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`);
  if (!ok) failed++;
};

const scriptName = (url) => {
  const m = url.match(/\/assets\/([a-z0-9_]+)\.[0-9a-f]+\.js$/);
  return m ? m[1] : null;
};

const setupMonitoring = async (page) => {
  const errors = [];
  const requestedScripts = [];
  page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("request", (req) => {
    const name = scriptName(req.url());
    if (name) requestedScripts.push(name);
  });
  await page.addInitScript(() => {
    window.__cspViolations = [];
    document.addEventListener("securitypolicyviolation", (e) => {
      window.__cspViolations.push({
        directive: e.violatedDirective,
        effectiveDirective: e.effectiveDirective,
        blockedURI: e.blockedURI,
      });
    });
  });
  return { errors, requestedScripts };
};

(async () => {
  const launchOpts = process.env.CHROMIUM_PATH ? { executablePath: process.env.CHROMIUM_PATH } : {};
  const browser = await chromium.launch(launchOpts);
  try {
    // 1. Homepage initial load + anchor jumps to #cache, #rust, #ai, #start
    {
      const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      const page = await context.newPage();
      const { errors, requestedScripts } = await setupMonitoring(page);

      try {
        const res = await page.goto(`${base}/`, { waitUntil: "networkidle" });
        check("/: answers 200", res !== null && res.status() === 200, res && res.status());
        await page.waitForFunction(() =>
          document.querySelector("x-theme-toggle")?.dataset.ready === "1" &&
          document.querySelector("x-headline")?.dataset.ready === "1",
        );

        const initialScripts = [...new Set(requestedScripts)].sort();
        check(
          "/: initial load at 1280x800 fetches only headline and theme_toggle",
          initialScripts.length === 2 && initialScripts[0] === "headline" && initialScripts[1] === "theme_toggle",
          initialScripts,
        );

        const initialDefined = await page.evaluate(() => ({
          stage: customElements.get("x-stage") !== undefined,
          islandDemo: customElements.get("x-island-demo") !== undefined,
          terminal: customElements.get("x-terminal") !== undefined,
          codeCheck: customElements.get("x-code-check") !== undefined,
          copyCode: customElements.get("x-copy-code") !== undefined,
        }));
        check(
          "/: below-the-fold custom elements stay undefined before scrolling",
          Object.values(initialDefined).every((v) => !v),
          initialDefined,
        );

        const jumps = [
          { hash: "#cache", tags: ["x-stage", "x-island-demo"], scripts: ["stage", "island_demo"] },
          { hash: "#rust", tags: ["x-terminal"], scripts: ["terminal"] },
          { hash: "#ai", tags: ["x-code-check"], scripts: ["code_check"] },
          { hash: "#start", tags: ["x-copy-code"], scripts: ["start_commands"] },
        ];
        for (const { hash, tags, scripts } of jumps) {
          await page.evaluate((h) => { location.hash = h; }, hash);
          await page.waitForFunction(
            (ts) => ts.every((t) => customElements.get(t) !== undefined && document.querySelector(t)?.dataset.ready === "1"),
            tags,
            { timeout: 5000 },
          );
          const loaded = new Set(requestedScripts);
          check(
            `/: jumping to ${hash} loads and upgrades ${tags.join(", ")}`,
            scripts.every((s) => loaded.has(s)),
            { tags, requestedScripts: [...loaded].sort() },
          );
        }

        const violations = await page.evaluate(() => window.__cspViolations || []);
        check("/: zero console or page errors", errors.length === 0, errors);
        check("/: zero CSP or Trusted Types violations", violations.length === 0, violations);
      } finally {
        await context.close();
      }
    }

    // 2. Guide page below 1320px never fetches outline JS; resizing to 1320px loads and activates x-outline
    {
      const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      const page = await context.newPage();
      const { errors, requestedScripts } = await setupMonitoring(page);

      try {
        const res = await page.goto(`${base}/guide/forms`, { waitUntil: "networkidle" });
        check("/guide/forms (1280x800): answers 200", res !== null && res.status() === 200, res && res.status());
        await page.waitForFunction(() => document.querySelector("x-guide-search")?.dataset.ready === "1");

        const narrowState = await page.evaluate(() => ({
          outlineDefined: customElements.get("x-outline") !== undefined,
          outlineWidth: document.querySelector("x-outline")?.offsetWidth ?? null,
        }));
        check(
          "/guide/forms (1280x800): never requests outline JS and keeps x-outline undefined",
          !requestedScripts.includes("outline") && !narrowState.outlineDefined && narrowState.outlineWidth === 0,
          { requestedScripts: [...new Set(requestedScripts)].sort(), narrowState },
        );

        await page.setViewportSize({ width: 1320, height: 800 });
        await page.waitForFunction(() =>
          customElements.get("x-outline") !== undefined &&
          (document.querySelector("x-outline")?.offsetWidth ?? 0) > 0,
          null,
          { timeout: 5000 },
        );
        const wideState = await page.evaluate(() => ({
          outlineDefined: customElements.get("x-outline") !== undefined,
          outlineWidth: document.querySelector("x-outline")?.offsetWidth ?? null,
        }));
        check(
          "/guide/forms (1320x800): resizing to 1320px fetches and activates x-outline",
          requestedScripts.includes("outline") && wideState.outlineDefined && wideState.outlineWidth > 0,
          { requestedScripts: [...new Set(requestedScripts)].sort(), wideState },
        );

        const violations = await page.evaluate(() => window.__cspViolations || []);
        check("/guide/forms: zero console or page errors", errors.length === 0, errors);
        check("/guide/forms: zero CSP or Trusted Types violations", violations.length === 0, violations);
      } finally {
        await context.close();
      }
    }

    // 3. Guide page whose first <x-code> starts > 200px below the fold defers code_copy until scrolled near it
    {
      const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      const page = await context.newPage();
      const { errors, requestedScripts } = await setupMonitoring(page);

      try {
        const res = await page.goto(`${base}/guide/pages`, { waitUntil: "networkidle" });
        check("/guide/pages (1280x800): answers 200", res !== null && res.status() === 200, res && res.status());
        await page.waitForFunction(() => document.querySelector("x-guide-search")?.dataset.ready === "1");

        const beforeScroll = await page.evaluate(() => ({
          codeDefined: customElements.get("x-code") !== undefined,
          firstTop: document.querySelector("x-code")?.getBoundingClientRect().top ?? null,
        }));
        check(
          "/guide/pages (1280x800): defers code_copy before scrolling when first <x-code> is > 200px below fold",
          !requestedScripts.includes("code_copy") && !beforeScroll.codeDefined && beforeScroll.firstTop > 1000,
          { requestedScripts: [...new Set(requestedScripts)].sort(), beforeScroll },
        );

        await page.locator("x-code").first().scrollIntoViewIfNeeded();
        await page.waitForFunction(
          () => customElements.get("x-code") !== undefined && document.querySelector("x-code")?.dataset.ready === "1",
          null,
          { timeout: 5000 },
        );
        check(
          "/guide/pages (1280x800): scrolling near first <x-code> loads code_copy and upgrades elements",
          requestedScripts.includes("code_copy"),
          { requestedScripts: [...new Set(requestedScripts)].sort() },
        );

        const violations = await page.evaluate(() => window.__cspViolations || []);
        check("/guide/pages: zero console or page errors", errors.length === 0, errors);
        check("/guide/pages: zero CSP or Trusted Types violations", violations.length === 0, violations);
      } finally {
        await context.close();
      }
    }
  } finally {
    await browser.close();
  }
  console.log(failed ? `failed: ${failed}` : "passed: 0 NG");
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
