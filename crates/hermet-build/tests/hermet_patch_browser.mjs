// Browser verification for hermet-patch.js focus preservation, aria-busy lifecycle, role="alert" failed patches,
// and strict CSP / Trusted Types compliance (`require-trusted-types-for 'script'; trusted-types 'none'`).
//
// Usage: node crates/hermet-build/tests/hermet_patch_browser.mjs   (Playwright's Chromium; NODE_PATH names where it is)
import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { chromium } from "../../../scripts/playwright.mjs";

const patchJs = fs.readFileSync(path.join(import.meta.dirname, "../client/hermet-patch.js"), "utf8").replace(/\r\n/g, "\n");
if (patchJs.includes("</")) {
  console.error("NG   hermet-patch.js must not contain </");
  process.exit(1);
}

const css = [
  "body { font-family: system-ui, sans-serif; margin: 0; padding: 24px; }",
  "header { background: #141a2a; color: #f7f6f3; padding: 12px 16px; display: flex; gap: 16px; align-items: center; }",
  "header a { color: #f7f6f3; padding: 4px 8px; border-radius: 4px; }",
  ":focus-visible { outline: 3px solid #f59e0b; outline-offset: 2px; }",
  ".section { margin-top: 24px; padding: 12px; border: 1px solid #cbd5e1; border-radius: 6px; }",
  ".spacer { height: 1200px; }",
].join("\n");

const sha256 = (s) => crypto.createHash("sha256").update(s).digest("base64");
const CSP = [
  "default-src 'none'",
  `script-src 'sha256-${sha256(patchJs)}'`,
  `style-src 'sha256-${sha256(css)}'`,
  "connect-src 'self'",
  "base-uri 'none'",
  "form-action 'self'",
  "frame-ancestors 'none'",
  "require-trusted-types-for 'script'",
  "trusted-types 'none'",
].join("; ");

const patchHtml = (name, body) =>
  `<hermet-patch for="${name}" data-ms="1-12" hidden>${body}<hermet-end></hermet-end></hermet-patch>\n`;

// Map of stream id -> ServerResponse so each scenario can push patches after real keyboard focus
const streams = new Map();

const server = http.createServer((req, res) => {
  const url = new URL(req.url, "http://127.0.0.1");
  const id = url.searchParams.get("id") || "default";
  res.writeHead(200, {
    "content-type": "text/html; charset=utf-8",
    "content-security-policy": CSP,
    "cache-control": "no-store",
  });
  res.write(`<!doctype html><html lang="en"><head><meta charset="utf-8"><title>hermet-patch test</title><script>${patchJs}</script><style>${css}</style></head><body>\n`);
  if (url.pathname === "/stream") {
    res.write(
      `<header>` +
      `<a href="/products" id="outside-link">Products</a>` +
      `<span data-island="header" aria-busy="true"><a href="/cart">Cart</a></span>` +
      `<span data-island="kb-header" aria-busy="true"><a href="/login">Log in</a></span>` +
      `</header>\n` +
      `<main>` +
      `<div class="section" data-island="fail-island" aria-busy="true"><a href="/cart">Cart fallback</a></div>` +
      `<div class="section" data-island="hidden-first" aria-busy="true"><button>Loading…</button></div>` +
      `<div class="section" data-island="match-id" aria-busy="true"><button id="save-btn" name="save">Save</button></div>` +
      `<div class="section" data-island="match-name" aria-busy="true"><input name="q" type="search" aria-label="Search"></div>` +
      `<div class="section" data-island="match-href" aria-busy="true"><a href="/items?a=1&amp;b=2#top">Items</a></div>` +
      `<div class="section" data-island="keep-none" aria-busy="true"><p>Kept placeholder</p></div>` +
      `<div class="section" data-island="outside-check" aria-busy="true"><p>Loading…</p></div>` +
      `<div class="spacer"></div>` +
      `<a href="/footer" id="footer-link">Footer</a>` +
      `</main>\n`
    );
  }
  streams.set(id, res);
});

const executablePath = process.env.CHROMIUM_PATH || undefined;
const screenshotDir = process.env.HERMET_SCREENSHOT_DIR || "";

server.listen(0, "127.0.0.1", async () => {
  const base = `http://127.0.0.1:${server.address().port}`;
  const browser = await chromium.launch(executablePath ? { executablePath } : {});
  const results = [];
  const check = (name, ok, detail) => {
    results.push(ok);
    console.log(`${ok ? "OK  " : "NG  "} ${name}${ok ? "" : "  " + JSON.stringify(detail)}`);
  };

  try {
    const context = await browser.newContext({ viewport: { width: 960, height: 640 } });
    const page = await context.newPage();
    const errors = [];
    page.on("pageerror", (e) => errors.push("pageerror: " + e.message));
    page.on("console", (m) => {
      if (m.type() === "error" || m.type() === "warning") errors.push(`${m.type()}: ${m.text()}`);
    });

    await page.goto(`${base}/stream?id=main`, { waitUntil: "commit" });
    await page.waitForSelector('[data-island="outside-check"]');
    const stream = streams.get("main");

    // 1. Focus <a href="/cart">Cart</a> via real keyboard Tab before patch arrives
    await page.keyboard.press("Tab"); // #outside-link
    await page.keyboard.press("Tab"); // [data-island="header"] a[href="/cart"]
    const beforeHeader = await page.evaluate(() => {
      const el = document.activeElement;
      const island = document.querySelector('[data-island="header"]');
      window.__oldCartLink = el;
      window.scrollTo(0, 200);
      return {
        href: el?.getAttribute("href"),
        text: el?.textContent,
        busy: island?.getAttribute("aria-busy"),
        scrollY: window.scrollY,
      };
    });
    check("keyboard Tab focuses fallback Cart link while aria-busy is true", beforeHeader.href === "/cart" && beforeHeader.busy === "true", beforeHeader);

    stream.write(patchHtml("header", '<x-cart><a href="/cart">Cart (3)</a></x-cart><a href="/login">Log in</a>'));
    await page.waitForSelector('[data-island="header"][data-filled]');

    const afterHeader = await page.evaluate(() => {
      const el = document.activeElement;
      const island = document.querySelector('[data-island="header"]');
      return {
        href: el?.getAttribute("href"),
        text: el?.textContent,
        replaced: el !== window.__oldCartLink,
        inside: island?.contains(el),
        focusVisible: el?.matches(":focus-visible"),
        hasBusy: island?.hasAttribute("aria-busy"),
        scrollY: window.scrollY,
      };
    });
    check(
      "streamed header patch preserves focus on replacement /cart link with :focus-visible, clears aria-busy, and prevents scroll jump",
      afterHeader.href === "/cart" && afterHeader.text === "Cart (3)" && afterHeader.replaced && afterHeader.inside && afterHeader.focusVisible && !afterHeader.hasBusy && afterHeader.scrollY === beforeHeader.scrollY,
      afterHeader
    );
    if (screenshotDir) {
      await page.evaluate(() => window.scrollTo(0, 0));
      await page.screenshot({ path: path.join(screenshotDir, "hermet-patch-focus-preserved.png") });
    }

    // 2. Focused fallback link absent from streamed fragment -> focus moves to first focusable descendant
    await page.locator('[data-island="kb-header"] a[href="/login"]').focus();
    stream.write(patchHtml("kb-header", '<span>mika</span><a href="/account">Account</a><button type="submit">Log out</button>'));
    await page.waitForSelector('[data-island="kb-header"][data-filled]');
    const afterKb = await page.evaluate(() => {
      const el = document.activeElement;
      const island = document.querySelector('[data-island="kb-header"]');
      return {
        tag: el?.localName,
        href: el?.getAttribute("href"),
        text: el?.textContent,
        inside: island?.contains(el),
        hasBusy: island?.hasAttribute("aria-busy"),
      };
    });
    check(
      "when focused fallback link is absent, focus moves to first focusable descendant and clears aria-busy",
      afterKb.tag === "a" && afterKb.href === "/account" && afterKb.inside && !afterKb.hasBusy,
      afterKb
    );

    // 2b. First matching focusable element is hidden -> skips it in document order and focuses Continue
    await page.locator('[data-island="hidden-first"] button').focus();
    stream.write(patchHtml("hidden-first", '<button hidden>Hidden</button><button>Continue</button>'));
    await page.waitForSelector('[data-island="hidden-first"][data-filled]');
    const afterHiddenFirst = await page.evaluate(() => {
      const el = document.activeElement;
      const island = document.querySelector('[data-island="hidden-first"]');
      return {
        tag: el?.localName,
        text: el?.textContent,
        inside: island?.contains(el),
        activeIsContainer: el === island,
        hasTabindex: island?.hasAttribute("tabindex"),
        hasBusy: island?.hasAttribute("aria-busy"),
      };
    });
    check(
      "when first matching focusable element is hidden, fallback iterates in document order and focuses Continue instead of container",
      afterHiddenFirst.tag === "button" && afterHiddenFirst.text === "Continue" && afterHiddenFirst.inside && !afterHiddenFirst.activeIsContainer && !afterHiddenFirst.hasTabindex && !afterHiddenFirst.hasBusy,
      afterHiddenFirst
    );

    // 3. Focused fallback replaced by ISLAND_FAILED (<p role="alert" lang="en" dir="ltr">Could not load.</p>) -> temporary tabindex="-1" removed on blur
    await page.locator('[data-island="fail-island"] a').focus();
    stream.write(patchHtml("fail-island", '<p role="alert" lang="en" dir="ltr">Could not load.</p>'));
    await page.waitForSelector('[data-island="fail-island"][data-filled]');
    const afterFail = await page.evaluate(() => {
      const island = document.querySelector('[data-island="fail-island"]');
      const alertEl = island?.querySelector('p[role="alert"]');
      return {
        activeIsContainer: document.activeElement === island,
        tabindex: island?.getAttribute("tabindex"),
        alertText: alertEl?.textContent,
        alertLang: alertEl?.getAttribute("lang"),
        alertDir: alertEl?.getAttribute("dir"),
        hasBusy: island?.hasAttribute("aria-busy"),
      };
    });
    check(
      "failed island with no focusable controls renders role=alert with lang=en and dir=ltr and focuses container with temporary tabindex=-1",
      afterFail.activeIsContainer && afterFail.tabindex === "-1" && afterFail.alertText === "Could not load." && afterFail.alertLang === "en" && afterFail.alertDir === "ltr" && !afterFail.hasBusy,
      afterFail
    );
    if (screenshotDir) {
      await page.screenshot({ path: path.join(screenshotDir, "hermet-patch-failed-alert.png") });
    }
    await page.locator("#outside-link").focus();
    const failTabindexAfterBlur = await page.evaluate(() => document.querySelector('[data-island="fail-island"]')?.hasAttribute("tabindex"));
    check("temporary tabindex=-1 on container is removed on blur", failTabindexAfterBlur === false, { failTabindexAfterBlur });

    // 4. Priority matching by id, name, and tag+href (with query & hash)
    await page.locator("#save-btn").focus();
    stream.write(patchHtml("match-id", '<a href="/other">Other</a><button id="save-btn" name="save">Save (2)</button>'));
    await page.waitForSelector('[data-island="match-id"][data-filled]');
    const afterId = await page.evaluate(() => ({ id: document.activeElement?.id, text: document.activeElement?.textContent }));
    check("focus restores to matching id before first focusable descendant", afterId.id === "save-btn" && afterId.text === "Save (2)", afterId);

    await page.locator('[data-island="match-name"] input[name="q"]').focus();
    stream.write(patchHtml("match-name", '<a href="/other">Other</a><input name="q" type="search" aria-label="Search updated">'));
    await page.waitForSelector('[data-island="match-name"][data-filled]');
    const afterName = await page.evaluate(() => ({ name: document.activeElement?.getAttribute("name"), label: document.activeElement?.getAttribute("aria-label") }));
    check("focus restores to matching name before first focusable descendant", afterName.name === "q" && afterName.label === "Search updated", afterName);

    await page.locator('[data-island="match-href"] a').focus();
    stream.write(patchHtml("match-href", '<a href="/other">Other</a><a href="/items?a=1&amp;b=2#top">Items (5)</a>'));
    await page.waitForSelector('[data-island="match-href"][data-filled]');
    const afterHref = await page.evaluate(() => ({ href: document.activeElement?.getAttribute("href"), text: document.activeElement?.textContent }));
    check("focus restores to matching tag+href with query/hash characters", afterHref.href === "/items?a=1&b=2#top" && afterHref.text === "Items (5)", afterHref);

    // 5. Focus outside [data-island] is not stolen
    await page.locator("#outside-link").focus();
    stream.write(patchHtml("outside-check", '<button>Steal?</button>'));
    await page.waitForSelector('[data-island="outside-check"][data-filled]');
    const afterOutside = await page.evaluate(() => document.activeElement?.id);
    check("patching an island does not steal focus from outside the island", afterOutside === "outside-link", { afterOutside });

    // 6. Unpatched Ok(None) island keeps aria-busy while streaming, then clears on DOMContentLoaded
    const keepBeforeEnd = await page.evaluate(() => document.querySelector('[data-island="keep-none"]')?.getAttribute("aria-busy"));
    check("unpatched Ok(None) island retains aria-busy while stream is open", keepBeforeEnd === "true", { keepBeforeEnd });

    stream.end("</body></html>");
    await page.waitForLoadState("domcontentloaded");
    const keepAfterEnd = await page.evaluate(() => {
      const el = document.querySelector('[data-island="keep-none"]');
      return {
        hasBusy: el?.hasAttribute("aria-busy"),
        hasFilled: el?.hasAttribute("data-filled"),
        text: el?.textContent.trim(),
      };
    });
    check(
      "unpatched Ok(None) island clears aria-busy on DOMContentLoaded while keeping placeholder",
      !keepAfterEnd.hasBusy && !keepAfterEnd.hasFilled && keepAfterEnd.text === "Kept placeholder",
      keepAfterEnd
    );

    // 7. Strict CSP and Trusted Types compliance (zero errors)
    check("zero page errors or CSP/Trusted Types violations under strict policy", errors.length === 0, { errors });
  } finally {
    for (const res of streams.values()) {
      if (!res.writableEnded) res.end("</body></html>");
    }
    await browser.close();
    server.close();
  }

  console.log(`${results.length} checks, ${results.filter((ok) => !ok).length} NG`);
  process.exit(results.every(Boolean) ? 0 : 1);
});
