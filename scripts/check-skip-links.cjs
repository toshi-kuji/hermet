// Shared keyboard skip-link regression checks for example apps, in Chromium against hermet dev.
// Usage:
//   node scripts/check-skip-links.cjs [--dark] <base URL> <route> [<route> ...]
// Example (from examples/shop after hermet build):
//   sh ../../scripts/with-hermet-dev.sh 8788 /products default node ../../scripts/check-skip-links.cjs http://127.0.0.1:8788 /products /products/1 /about /login /cart
const { chromium } = require("playwright");

const args = process.argv.slice(2);
let schemes = ["light"];
while (args[0] && args[0].startsWith("--")) {
  const flag = args.shift();
  if (flag === "--dark") {
    schemes = ["light", "dark"];
  } else {
    console.error(`unknown option: ${flag}`);
    process.exit(2);
  }
}

const [base, ...routes] = args;
if (!base || routes.length === 0) {
  console.error("usage: node scripts/check-skip-links.cjs [--dark] <base URL> <route> [<route> ...]");
  process.exit(2);
}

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
  const browser = await chromium.launch();
  try {
    for (const colorScheme of schemes) {
      for (const path of routes) {
        const label = schemes.length > 1 ? `${path} (${colorScheme})` : path;
        const page = await browser.newPage({ viewport: { width: 1280, height: 800 }, colorScheme });
        const errors = [];
        page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
        page.on("pageerror", (e) => errors.push(String(e)));

        try {
          const res = await page.goto(`${base}${path}`);
          check(`${label}: answers 200`, res !== null && res.status() === 200, res && res.status());
          if (await page.$('[data-island="header"]')) {
            await page.waitForSelector('[data-island="header"][data-filled]', { timeout: 10000 }).catch(() => {});
          }

          const atRest = await page.evaluate(() => {
            const a = document.querySelector('a.skip-link[href="#main-content"]');
            if (!a) return null;
            const s = getComputedStyle(a);
            const r = a.getBoundingClientRect();
            return { clipPath: s.clipPath, width: r.width, height: r.height };
          });
          check(
            `${label}: "Skip to main content" is visually hidden before Tab`,
            atRest !== null && atRest.clipPath !== "none" && atRest.width <= 1 && atRest.height <= 1,
            atRest,
          );

          await page.keyboard.press("Tab");
          const firstTab = await activeSkipLinkState(page);
          check(
            `${label}: first Tab focuses "Skip to main content" and makes it visible on screen`,
            isVisibleSkipLink(firstTab),
            firstTab,
          );

          await page.keyboard.press("Enter");
          const afterEnter = await page.evaluate(() => {
            const el = document.activeElement;
            return el ? { tag: el.localName, id: el.id, tabIndex: el.getAttribute("tabindex"), hash: location.hash } : null;
          });
          check(
            `${label}: Enter moves focus to #main-content`,
            afterEnter !== null &&
              afterEnter.tag === "main" &&
              afterEnter.id === "main-content" &&
              afterEnter.tabIndex === "-1" &&
              afterEnter.hash === "#main-content",
            afterEnter,
          );

          const hasFocusableInMain = await page.evaluate(() => {
            const main = document.getElementById("main-content");
            if (!main) return false;
            return Boolean(
              main.querySelector(
                'a[href], button:not([disabled]), input:not([disabled]):not([type="hidden"]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])',
              ),
            );
          });

          await page.keyboard.press("Tab");
          const afterTab = await page.evaluate(() => {
            const el = document.activeElement;
            const main = document.getElementById("main-content");
            const beforeMain = Boolean(
              el &&
                el !== document.body &&
                main &&
                (main.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_PRECEDING) !== 0,
            );
            return {
              tag: el ? el.localName : null,
              href: el ? el.getAttribute("href") : null,
              text: el ? el.textContent.trim() : null,
              inMain: Boolean(el && main && main.contains(el) && el !== main),
              beforeMain,
            };
          });
          check(
            hasFocusableInMain
              ? `${label}: next Tab lands inside #main-content, past navigation`
              : `${label}: next Tab bypasses navigation before #main-content`,
            hasFocusableInMain ? afterTab.inMain && !afterTab.beforeMain : !afterTab.beforeMain,
            afterTab,
          );
          check(`${label}: raised no error`, errors.length === 0, errors);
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
