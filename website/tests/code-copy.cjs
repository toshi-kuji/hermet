// <x-code> copy-button, overflow-accessibility, and layout-batching regression checks for the Hermet website,
// in Chromium against hermet dev.
// Verifies:
//  - all 36 <x-code> blocks on /guide/forms and 20 on /guide/pages upgrade with data-ready="1" and zero console,
//    page, CSP, or Trusted Types errors
//  - overflowing <pre> blocks get tabindex="0", role="group", aria-label, and data-scrollable="", while
//    non-overflowing blocks omit all four attributes
//  - resizing the viewport from 1280x800 to 360x800 and back adds and removes those four attributes via the
//    shared ResizeObserver
//  - clicking Copy updates the button text and role="status" live region, resets after ~1.5 s, and falls back
//    to selecting the <pre> text when clipboard writes fail
//  - CDP Performance.getMetrics LayoutCount on /guide/forms remains O(1) (<= 10)
// Exits with status 1 if a check fails.
//
// Usage, in website/ after hermet build:
//   sh ../scripts/with-hermet-dev.sh 8787 / default node tests/code-copy.cjs http://127.0.0.1:8787
const { chromium } = require("playwright");

const base = process.argv[2];
if (!base) { console.error("usage: node tests/code-copy.cjs <base URL>"); process.exit(2); }

let failed = 0;
const check = (name, ok, detail) => {
  console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`);
  if (!ok) failed++;
};

const waitSettled = (page) =>
  page.evaluate(async () => {
    if (document.fonts && document.fonts.ready) await document.fonts.ready;
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
  });

const inspectCodeBlocks = (page) =>
  page.evaluate(() => {
    const hosts = Array.from(document.querySelectorAll("x-code"));
    let ready = 0;
    let overflowing = 0;
    let nonOverflowing = 0;
    const mismatches = [];

    for (let i = 0; i < hosts.length; i++) {
      const host = hosts[i];
      if (host.dataset.ready === "1") ready++;
      const pre = host.querySelector("pre");
      if (!pre) {
        mismatches.push({ index: i, reason: "missing pre" });
        continue;
      }
      const file = host.querySelector(".doc-file")?.textContent?.trim();
      const lang = pre.dataset.lang?.trim();
      const expectedLabel = file ? `${file} code sample` : lang ? `${lang} code sample` : "Code sample";
      const isOverflowing = pre.scrollWidth > pre.clientWidth;
      const attrs = {
        tabindex: pre.getAttribute("tabindex"),
        role: pre.getAttribute("role"),
        ariaLabel: pre.getAttribute("aria-label"),
        dataScrollable: pre.getAttribute("data-scrollable"),
      };
      if (isOverflowing) {
        overflowing++;
        if (
          attrs.tabindex !== "0" ||
          attrs.role !== "group" ||
          attrs.ariaLabel !== expectedLabel ||
          attrs.dataScrollable !== ""
        ) {
          mismatches.push({ index: i, isOverflowing, expectedLabel, attrs });
        }
      } else {
        nonOverflowing++;
        if (
          pre.hasAttribute("tabindex") ||
          pre.hasAttribute("role") ||
          pre.hasAttribute("aria-label") ||
          pre.hasAttribute("data-scrollable")
        ) {
          mismatches.push({ index: i, isOverflowing, attrs });
        }
      }
    }

    return { total: hosts.length, ready, overflowing, nonOverflowing, mismatches };
  });

(async () => {
  const launchOpts = process.env.CHROMIUM_PATH ? { executablePath: process.env.CHROMIUM_PATH } : {};
  const browser = await chromium.launch(launchOpts);
  try {
    for (const { path, expectedCount, checkLayouts } of [
      { path: "/guide/forms", expectedCount: 36, checkLayouts: true },
      { path: "/guide/pages", expectedCount: 20, checkLayouts: false },
    ]) {
      const context = await browser.newContext({
        viewport: { width: 1280, height: 800 },
        permissions: ["clipboard-read", "clipboard-write"],
      });
      const page = await context.newPage();
      const errors = [];
      const cspViolations = [];
      page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
      page.on("pageerror", (e) => errors.push(String(e)));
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

      try {
        const cdp = checkLayouts ? await context.newCDPSession(page) : null;
        if (cdp) await cdp.send("Performance.enable");

        const res = await page.goto(`${base}${path}`, { waitUntil: "networkidle" });
        check(`${path}: answers 200`, res !== null && res.status() === 200, res && res.status());
        if (await page.evaluate(() => customElements.get("x-code") === undefined)) {
          await page.locator("x-code").first().scrollIntoViewIfNeeded();
        }
        await page.evaluate(() => customElements.whenDefined("x-code"));
        await waitSettled(page);

        if (cdp) {
          const { metrics } = await cdp.send("Performance.getMetrics");
          const map = Object.fromEntries(metrics.map((m) => [m.name, m.value]));
          check(
            `${path}: CDP LayoutCount stays O(1) (<= 10)`,
            typeof map.LayoutCount === "number" && map.LayoutCount <= 10,
            { LayoutCount: map.LayoutCount, RecalcStyleCount: map.RecalcStyleCount },
          );
        }

        const initial = await inspectCodeBlocks(page);
        check(
          `${path}: all ${expectedCount} <x-code> elements set data-ready="1"`,
          initial.total === expectedCount && initial.ready === expectedCount,
          { total: initial.total, ready: initial.ready },
        );
        check(
          `${path}: overflow accessibility attributes match measured overflow at 1280x800`,
          initial.overflowing > 0 && initial.nonOverflowing > 0 && initial.mismatches.length === 0,
          { overflowing: initial.overflowing, nonOverflowing: initial.nonOverflowing, mismatches: initial.mismatches },
        );

        if (path === "/guide/forms") {
          // Resize to narrow viewport (360x800) and back to 1280x800 to test shared ResizeObserver.
          await page.setViewportSize({ width: 360, height: 800 });
          await waitSettled(page);
          const narrow = await inspectCodeBlocks(page);
          check(
            `${path}: resizing to 360x800 adds overflow attributes accurately`,
            narrow.overflowing > initial.overflowing && narrow.mismatches.length === 0,
            { initialOverflowing: initial.overflowing, narrowOverflowing: narrow.overflowing, mismatches: narrow.mismatches },
          );

          await page.setViewportSize({ width: 1280, height: 800 });
          await waitSettled(page);
          const restored = await inspectCodeBlocks(page);
          check(
            `${path}: resizing back to 1280x800 removes overflow attributes accurately`,
            restored.overflowing === initial.overflowing && restored.mismatches.length === 0,
            { initialOverflowing: initial.overflowing, restoredOverflowing: restored.overflowing, mismatches: restored.mismatches },
          );

          // Copy button: clipboard write succeeds -> live-region "Copied" -> 1.5 s reset.
          const firstHost = page.locator("x-code").first();
          const copyBtn = firstHost.locator("> button");
          const statusEl = firstHost.locator('> span[role="status"]');
          await copyBtn.click();
          await page.waitForFunction(() => {
            const host = document.querySelector("x-code");
            const btn = host?.querySelector(":scope > button");
            const status = host?.querySelector(':scope > span[role="status"]');
            return btn?.textContent === "Copied" && status?.textContent === "Copied";
          }, null, { timeout: 2000 });
          const copiedState = await firstHost.evaluate((h) => ({
            button: h.querySelector(":scope > button")?.textContent,
            status: h.querySelector(':scope > span[role="status"]')?.textContent,
          }));
          check(
            `${path}: clicking Copy updates button and role="status" to "Copied"`,
            copiedState.button === "Copied" && copiedState.status === "Copied",
            copiedState,
          );

          await page.waitForFunction(() => {
            const host = document.querySelector("x-code");
            const btn = host?.querySelector(":scope > button");
            const status = host?.querySelector(':scope > span[role="status"]');
            return btn?.textContent === "Copy" && status?.textContent === "";
          }, null, { timeout: 3000 });
          const resetState = await firstHost.evaluate((h) => ({
            button: h.querySelector(":scope > button")?.textContent,
            status: h.querySelector(':scope > span[role="status"]')?.textContent,
          }));
          check(
            `${path}: Copy button and live region reset after 1.5 s`,
            resetState.button === "Copy" && resetState.status === "",
            resetState,
          );

          // Copy button fallback: clipboard write rejects -> selects <pre> text and announces "Selected".
          await page.evaluate(() => {
            Object.defineProperty(navigator, "clipboard", {
              configurable: true,
              value: { writeText: () => Promise.reject(new Error("clipboard blocked")) },
            });
          });
          await copyBtn.click();
          await page.waitForFunction(() => {
            const host = document.querySelector("x-code");
            const btn = host?.querySelector(":scope > button");
            const status = host?.querySelector(':scope > span[role="status"]');
            return btn?.textContent === "Selected" && status?.textContent === "Selected";
          }, null, { timeout: 2000 });
          const fallbackState = await firstHost.evaluate((h) => ({
            button: h.querySelector(":scope > button")?.textContent,
            status: h.querySelector(':scope > span[role="status"]')?.textContent,
            selectedMatchesPre: getSelection()?.toString() === h.querySelector("pre")?.textContent,
          }));
          check(
            `${path}: Copy falls back to selecting <pre> text and announcing "Selected" when clipboard fails`,
            fallbackState.button === "Selected" &&
              fallbackState.status === "Selected" &&
              fallbackState.selectedMatchesPre,
            fallbackState,
          );

          // Disconnect and reconnect an <x-code> element to confirm no duplicate Copy buttons and accurate re-sync.
          await page.evaluate(() => {
            const host = document.querySelector("x-code");
            const parent = host.parentNode;
            const next = host.nextSibling;
            host.remove();
            parent.insertBefore(host, next);
          });
          await waitSettled(page);
          const afterReconnect = await firstHost.evaluate((h) => ({
            buttons: h.querySelectorAll(":scope > button").length,
            statuses: h.querySelectorAll(':scope > span[role="status"]').length,
            ready: h.dataset.ready,
          }));
          const reconnectInspect = await inspectCodeBlocks(page);
          check(
            `${path}: reconnecting <x-code> does not duplicate Copy button and keeps overflow attributes accurate`,
            afterReconnect.buttons === 1 &&
              afterReconnect.statuses === 1 &&
              afterReconnect.ready === "1" &&
              reconnectInspect.mismatches.length === 0,
            { afterReconnect, mismatches: reconnectInspect.mismatches },
          );
        }

        const violations = await page.evaluate(() => window.__cspViolations || []);
        cspViolations.push(...violations);
        check(`${path}: zero console or page errors`, errors.length === 0, errors);
        check(`${path}: zero CSP or Trusted Types violations`, cspViolations.length === 0, cspViolations);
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
