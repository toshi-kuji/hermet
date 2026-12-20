// Keyboard skip-link regression checks for examples/knowledge-base, in Chromium against hermet dev.
// Verifies light and dark color schemes across /, /articles/purging-by-tag, /tags/cache, and /login.
// Usage, in examples/knowledge-base after hermet build:
//   sh tests/local.sh node tests/skip-links.cjs http://127.0.0.1:8790
const { chromium } = require("playwright");

const base = process.argv[2];
if (!base) { console.error("usage: node tests/skip-links.cjs <base URL>"); process.exit(2); }

let failed = 0;
const check = (name, ok, detail) => {
  console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`);
  if (!ok) failed++;
};

const activeSkipLinkState = (page) =>
  page.evaluate(() => {
    const el = document.activeElement;
    if (!el) return null;
    const s = getComputedStyle(el);
    const r = el.getBoundingClientRect();
    const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return {
      tag: el.localName,
      href: el.getAttribute("href"),
      text: el.textContent.trim(),
      clipPath: s.clipPath,
      display: s.display,
      visibility: s.visibility,
      opacity: parseFloat(s.opacity),
      width: r.width,
      height: r.height,
      inViewport: r.top >= 0 && r.left >= 0 && r.right <= window.innerWidth && r.bottom <= window.innerHeight,
      unobscured: hit !== null && (hit === el || el.contains(hit)),
    };
  });

const isVisibleSkipLink = (state) =>
  state !== null &&
  state.tag === "a" &&
  state.href === "#main-content" &&
  state.text === "Skip to main content" &&
  state.clipPath === "none" &&
  state.display !== "none" &&
  state.visibility === "visible" &&
  state.opacity > 0 &&
  state.width > 1 &&
  state.height > 1 &&
  state.inViewport &&
  state.unobscured;

(async () => {
  const launchOpts = process.env.CHROMIUM_PATH ? { executablePath: process.env.CHROMIUM_PATH } : {};
  const browser = await chromium.launch(launchOpts);
  try {
    for (const colorScheme of ["light", "dark"]) {
      for (const path of ["/", "/articles/purging-by-tag", "/tags/cache", "/login"]) {
        const page = await browser.newPage({ viewport: { width: 1280, height: 800 }, colorScheme });
        const errors = [];
        page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
        page.on("pageerror", (e) => errors.push(String(e)));

        try {
          const res = await page.goto(`${base}${path}`);
          check(`${path} (${colorScheme}): answers 200`, res !== null && res.status() === 200, res && res.status());
          await page.waitForSelector('[data-island="header"][data-filled]', { timeout: 10000 }).catch(() => {});

          const atRest = await page.evaluate(() => {
            const a = document.querySelector('a.hm-skip-link[href="#main-content"]');
            if (!a) return null;
            const s = getComputedStyle(a);
            const r = a.getBoundingClientRect();
            return { clipPath: s.clipPath, width: r.width, height: r.height };
          });
          check(
            `${path} (${colorScheme}): "Skip to main content" is visually hidden before Tab`,
            atRest !== null && atRest.clipPath !== "none" && atRest.width <= 1 && atRest.height <= 1,
            atRest,
          );

          await page.keyboard.press("Tab");
          const firstTab = await activeSkipLinkState(page);
          check(
            `${path} (${colorScheme}): first Tab focuses "Skip to main content" and makes it visible on screen`,
            isVisibleSkipLink(firstTab),
            firstTab,
          );

          await page.keyboard.press("Enter");
          const afterEnter = await page.evaluate(() => {
            const el = document.activeElement;
            return el ? { tag: el.localName, id: el.id, tabIndex: el.getAttribute("tabindex"), hash: location.hash } : null;
          });
          check(
            `${path} (${colorScheme}): Enter moves focus to #main-content`,
            afterEnter !== null &&
              afterEnter.tag === "main" &&
              afterEnter.id === "main-content" &&
              afterEnter.tabIndex === "-1" &&
              afterEnter.hash === "#main-content",
            afterEnter,
          );

          await page.keyboard.press("Tab");
          const afterTab = await page.evaluate(() => {
            const el = document.activeElement;
            const main = document.getElementById("main-content");
            const header = document.querySelector("header");
            return {
              tag: el ? el.localName : null,
              href: el ? el.getAttribute("href") : null,
              text: el ? el.textContent.trim() : null,
              inMain: Boolean(el && main && main.contains(el) && el !== main),
              inHeader: Boolean(el && header && header.contains(el)),
            };
          });
          check(
            `${path} (${colorScheme}): next Tab lands inside #main-content, past the header`,
            afterTab.inMain && !afterTab.inHeader,
            afterTab,
          );
          check(`${path} (${colorScheme}): raised no error`, errors.length === 0, errors);
        } finally {
          await page.close();
        }
      }
    }
  } finally {
    await browser.close();
  }
  console.log(failed ? `failed: ${failed}` : "passed: 0 NG");
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
