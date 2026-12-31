// Runtime regression checks for deferred Client Island loading in Playwright against hermet dev.
// Verifies:
//  - loading / at 1280x800 fetches only the 2 eager module scripts (headline, theme_toggle) before scrolling
//  - anchor jumps to #cache, #rust, #ai, and #start load and upgrade each deferred island cleanly
//  - x-copy-code > pre on / emits static tabindex="0", role="region", and aria-label="Getting started commands"
//    before hydration (320x568), sets data-scrollable="" after hydrating at 320x568, removes all four attributes
//    when non-overflowing at 1280x800, and defers removal until blur when focused during hydration
//  - loading /guide/forms at 1280x800 (< 1320px) never fetches outline JS, while resizing to 1320px fetches and activates x-outline
//  - scrolling /guide/forms updates aria-current="location", selects the last heading at page bottom, auto-scrolls an overflowing outline panel, and makes zero heading getBoundingClientRect() calls during scroll
//  - zero console, page, CSP, or Trusted Types errors across all scenarios
// Exits with status 1 if a check fails.
//
// Usage, in website/ after hermet build:
//   sh ../scripts/with-hermet-dev.sh 8787 / default node tests/lazy-islands.mjs http://127.0.0.1:8787
// Set BROWSER=firefox or BROWSER=webkit to run in Firefox or WebKit instead of Chromium.
import * as playwright from "../../scripts/playwright.mjs";

const base = process.argv[2];
if (!base) { console.error("usage: node tests/lazy-islands.mjs <base URL>"); process.exit(2); }

const browserName = process.env.BROWSER || "chromium";
const browserType = playwright[browserName];
if (!browserType) {
  console.error(`unknown BROWSER=${browserName} (expected chromium, firefox, or webkit)`);
  process.exit(2);
}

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
  const exePath = process.env.BROWSER_PATH || (browserName === "chromium" ? process.env.CHROMIUM_PATH : undefined);
  const launchOpts = exePath ? { executablePath: exePath } : {};
  const browser = await browserType.launch(launchOpts);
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
          initialScripts.length === 2 &&
            initialScripts[0] === "headline" &&
            initialScripts[1] === "theme_toggle",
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
          "/: below-the-fold deferred custom elements stay undefined before scrolling",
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

        const widePreAfter = await page.evaluate(async () => {
          if (document.fonts && document.fonts.ready) await document.fonts.ready;
          await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
          const pre = document.querySelector("x-copy-code > pre");
          return {
            overflows: pre ? pre.scrollWidth > pre.clientWidth : null,
            tabindex: pre?.getAttribute("tabindex") ?? null,
            role: pre?.getAttribute("role") ?? null,
            ariaLabel: pre?.getAttribute("aria-label") ?? null,
            dataScrollable: pre?.getAttribute("data-scrollable") ?? null,
          };
        });
        check(
          "/: after hydrating #start at 1280x800, non-overflowing x-copy-code > pre removes focus attributes",
          widePreAfter.overflows === false &&
            widePreAfter.tabindex === null &&
            widePreAfter.role === null &&
            widePreAfter.ariaLabel === null &&
            widePreAfter.dataScrollable === null,
          widePreAfter,
        );

        const violations = await page.evaluate(() => window.__cspViolations || []);
        check("/: zero console or page errors", errors.length === 0, errors);
        check("/: zero CSP or Trusted Types violations", violations.length === 0, violations);
      } finally {
        await context.close();
      }
    }

    // 1b. Narrow viewport (320x568): static focus attributes before scroll and data-scrollable="" after hydration
    {
      const context = await browser.newContext({ viewport: { width: 320, height: 568 } });
      const page = await context.newPage();
      const { errors, requestedScripts } = await setupMonitoring(page);

      try {
        const res = await page.goto(`${base}/`, { waitUntil: "networkidle" });
        check("/ (320x568): answers 200", res !== null && res.status() === 200, res && res.status());
        await page.waitForFunction(() =>
          document.querySelector("x-theme-toggle")?.dataset.ready === "1" &&
          document.querySelector("x-headline")?.dataset.ready === "1",
        );

        const beforeScroll = await page.evaluate(() => {
          const pre = document.querySelector("x-copy-code > pre");
          return {
            copyCodeDefined: customElements.get("x-copy-code") !== undefined,
            overflows: pre ? pre.scrollWidth > pre.clientWidth : null,
            tabindex: pre?.getAttribute("tabindex") ?? null,
            role: pre?.getAttribute("role") ?? null,
            ariaLabel: pre?.getAttribute("aria-label") ?? null,
            dataScrollable: pre?.getAttribute("data-scrollable") ?? null,
          };
        });
        check(
          "/ (320x568): before scrolling, x-copy-code stays deferred and pre has static focus attributes",
          !requestedScripts.includes("start_commands") &&
            beforeScroll.copyCodeDefined === false &&
            beforeScroll.overflows === true &&
            beforeScroll.tabindex === "0" &&
            beforeScroll.role === "region" &&
            beforeScroll.ariaLabel === "Getting started commands" &&
            beforeScroll.dataScrollable === null,
          { requestedScripts: [...new Set(requestedScripts)].sort(), beforeScroll },
        );

        await page.evaluate(() => { location.hash = "#start"; });
        await page.waitForFunction(
          () => customElements.get("x-copy-code") !== undefined &&
            document.querySelector("x-copy-code")?.dataset.ready === "1",
          null,
          { timeout: 5000 },
        );
        const afterScroll = await page.evaluate(async () => {
          if (document.fonts && document.fonts.ready) await document.fonts.ready;
          await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
          const pre = document.querySelector("x-copy-code > pre");
          return {
            overflows: pre ? pre.scrollWidth > pre.clientWidth : null,
            tabindex: pre?.getAttribute("tabindex") ?? null,
            role: pre?.getAttribute("role") ?? null,
            ariaLabel: pre?.getAttribute("aria-label") ?? null,
            dataScrollable: pre?.getAttribute("data-scrollable") ?? null,
          };
        });
        check(
          "/ (320x568): scrolling to #start hydrates x-copy-code and sets data-scrollable=\"\"",
          requestedScripts.includes("start_commands") &&
            afterScroll.overflows === true &&
            afterScroll.tabindex === "0" &&
            afterScroll.role === "region" &&
            afterScroll.ariaLabel === "Getting started commands" &&
            afterScroll.dataScrollable === "",
          afterScroll,
        );

        const violations = await page.evaluate(() => window.__cspViolations || []);
        check("/ (320x568): zero console or page errors", errors.length === 0, errors);
        check("/ (320x568): zero CSP or Trusted Types violations", violations.length === 0, violations);
      } finally {
        await context.close();
      }
    }

    // 1c. Wide viewport (1280x800): focusing x-copy-code > pre before hydration keeps focus until blur
    {
      const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      const page = await context.newPage();
      const { errors } = await setupMonitoring(page);

      try {
        const res = await page.goto(`${base}/`, { waitUntil: "networkidle" });
        check("/ (1280x800 focus): answers 200", res !== null && res.status() === 200, res && res.status());
        await page.waitForFunction(() =>
          document.querySelector("x-theme-toggle")?.dataset.ready === "1" &&
          document.querySelector("x-headline")?.dataset.ready === "1",
        );

        const preBeforeFocus = await page.evaluate(() => {
          const pre = document.querySelector("x-copy-code > pre");
          pre.focus();
          return {
            copyCodeDefined: customElements.get("x-copy-code") !== undefined,
            isFocused: document.activeElement === pre,
          };
        });
        await page.waitForFunction(
          () => customElements.get("x-copy-code") !== undefined &&
            document.querySelector("x-copy-code")?.dataset.ready === "1",
          null,
          { timeout: 5000 },
        );
        const whileFocused = await page.evaluate(async () => {
          if (document.fonts && document.fonts.ready) await document.fonts.ready;
          await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
          const pre = document.querySelector("x-copy-code > pre");
          return {
            overflows: pre.scrollWidth > pre.clientWidth,
            isFocused: document.activeElement === pre,
            tabindex: pre.getAttribute("tabindex"),
            role: pre.getAttribute("role"),
            ariaLabel: pre.getAttribute("aria-label"),
            dataScrollable: pre.getAttribute("data-scrollable"),
          };
        });
        check(
          "/ (1280x800 focus): hydrating while x-copy-code > pre is focused preserves focus and attributes",
          preBeforeFocus.copyCodeDefined === false &&
            preBeforeFocus.isFocused === true &&
            whileFocused.overflows === false &&
            whileFocused.isFocused === true &&
            whileFocused.tabindex === "0" &&
            whileFocused.role === "region" &&
            whileFocused.ariaLabel === "Getting started commands" &&
            whileFocused.dataScrollable === null,
          { preBeforeFocus, whileFocused },
        );

        const afterBlur = await page.evaluate(() => {
          const pre = document.querySelector("x-copy-code > pre");
          pre.blur();
          return {
            isFocused: document.activeElement === pre,
            tabindex: pre.getAttribute("tabindex"),
            role: pre.getAttribute("role"),
            ariaLabel: pre.getAttribute("aria-label"),
            dataScrollable: pre.getAttribute("data-scrollable"),
          };
        });
        check(
          "/ (1280x800 focus): blurring x-copy-code > pre removes deferred focus attributes",
          afterBlur.isFocused === false &&
            afterBlur.tabindex === null &&
            afterBlur.role === null &&
            afterBlur.ariaLabel === null &&
            afterBlur.dataScrollable === null,
          afterBlur,
        );

        const violations = await page.evaluate(() => window.__cspViolations || []);
        check("/ (1280x800 focus): zero console or page errors", errors.length === 0, errors);
        check("/ (1280x800 focus): zero CSP or Trusted Types violations", violations.length === 0, violations);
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
        await page.waitForFunction(() =>
          document.querySelector("x-guide-search")?.dataset.ready === "1" &&
          document.querySelector("x-code")?.dataset.ready === "1",
        );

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

        // Wait for fonts and initial ResizeObserver measurement to settle before spying on scroll reads.
        await page.evaluate(async () => {
          if (document.fonts && document.fonts.ready) await document.fonts.ready;
          await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
        });

        const outlineMeta = await page.evaluate(() => {
          const outline = document.querySelector("x-outline");
          const links = [...outline.querySelectorAll("a")];
          const headings = links.map((l) => document.getElementById(l.hash.slice(1)));
          const targets = links.map((l, i) => ({
            hash: l.hash,
            top: headings[i] ? headings[i].getBoundingClientRect().top + window.scrollY : null,
          }));
          window.__headingRectCalls = 0;
          for (const h of headings) {
            if (!h) continue;
            const orig = h.getBoundingClientRect.bind(h);
            h.getBoundingClientRect = function () {
              window.__headingRectCalls++;
              return orig();
            };
          }
          return {
            count: links.length,
            mid: targets[Math.floor(links.length / 2)],
            last: targets[targets.length - 1],
          };
        });

        // Mid-page scroll should update aria-current="location" to the mid-page heading.
        await page.evaluate((y) => window.scrollTo(0, y), Math.max(0, Math.round(outlineMeta.mid.top - 20)));
        await page.waitForFunction(
          (hash) => document.querySelector('x-outline a[aria-current="location"]')?.hash === hash,
          outlineMeta.mid.hash,
          { timeout: 5000 },
        );
        const midCurrent = await page.evaluate(() => ({
          activeHash: document.querySelector('x-outline a[aria-current="location"]')?.hash ?? null,
          headingRectCalls: window.__headingRectCalls,
        }));
        check(
          "/guide/forms (1320x800): scrolling to mid-page heading updates aria-current=\"location\"",
          midCurrent.activeHash === outlineMeta.mid.hash,
          { expected: outlineMeta.mid.hash, actual: midCurrent.activeHash },
        );

        // Scrolling to the bottom of the page should select the last outline link via the atEnd fallback.
        await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
        await page.waitForFunction(
          (hash) => document.querySelector('x-outline a[aria-current="location"]')?.hash === hash,
          outlineMeta.last.hash,
          { timeout: 5000 },
        );
        const endState = await page.evaluate(() => ({
          activeHash: document.querySelector('x-outline a[aria-current="location"]')?.hash ?? null,
          headingRectCalls: window.__headingRectCalls,
        }));
        check(
          "/guide/forms (1320x800): scrolling to page bottom selects the last heading (atEnd)",
          endState.activeHash === outlineMeta.last.hash,
          { expected: outlineMeta.last.hash, actual: endState.activeHash },
        );
        check(
          "/guide/forms (1320x800): scrolling triggers zero heading getBoundingClientRect() calls",
          endState.headingRectCalls === 0,
          { headingRectCalls: endState.headingRectCalls },
        );

        // Short viewport at 1320px width makes x-outline overflow vertically so scrolling auto-scrolls the panel.
        await page.setViewportSize({ width: 1320, height: 320 });
        await page.evaluate(async () => {
          window.scrollTo(0, 0);
          const outline = document.querySelector("x-outline");
          outline.scrollTop = 0;
          await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
        });
        await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
        await page.waitForFunction(
          (hash) => {
            const outline = document.querySelector("x-outline");
            const active = outline?.querySelector('a[aria-current="location"]');
            return active?.hash === hash && (outline?.scrollTop ?? 0) > 0;
          },
          outlineMeta.last.hash,
          { timeout: 5000 },
        );
        const autoScrollState = await page.evaluate(() => {
          const outline = document.querySelector("x-outline");
          const active = outline.querySelector('a[aria-current="location"]');
          const panel = outline.getBoundingClientRect();
          const box = active.getBoundingClientRect();
          return {
            overflows: outline.scrollHeight > outline.clientHeight,
            scrollTop: outline.scrollTop,
            activeHash: active.hash,
            inView: box.top >= panel.top - 1 && box.bottom <= panel.bottom + 1,
          };
        });
        check(
          "/guide/forms (1320x320): overflowing outline panel auto-scrolls to keep active link in view",
          autoScrollState.overflows && autoScrollState.scrollTop > 0 && autoScrollState.inView,
          autoScrollState,
        );

        const violations = await page.evaluate(() => window.__cspViolations || []);
        check("/guide/forms: zero console or page errors", errors.length === 0, errors);
        check("/guide/forms: zero CSP or Trusted Types violations", violations.length === 0, violations);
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
