// WCAG 2.2 SC 2.5.8 (Target Size (Minimum)) regression checks for the Book header and cover reading-route links.
// Verifies on /book/ and /ja/book/ across mobile and desktop sizes that:
//  - both brand links are at least 24x24px and the stacked links have room for the focus outline
//  - all four links inside .bk-route-links measure at least 24x24 CSS pixels
//  - no pair of .bk-route-links a bounding boxes overlap
//  - decorative separators inside .bk-route-row have aria-hidden="true" and do not inherit kicker monospace styling
//  - the page has zero horizontal overflow
// Exits with status 1 if a check fails.
//
// Usage, in website/ after hermet build:
//   sh ../scripts/with-hermet-dev.sh 8787 / default node tests/book-route-targets.mjs http://127.0.0.1:8787
import { chromium } from "../../scripts/playwright.mjs";

const base = process.argv[2];
if (!base) { console.error("usage: node tests/book-route-targets.mjs <base URL>"); process.exit(2); }

const MIN_TARGET = 24;
const ROUTES = ["/book/", "/ja/book/"];
const VIEWPORTS = [
  { name: "mobile-320", width: 320, height: 568 },
  { name: "mobile-375", width: 375, height: 812 },
  { name: "stacked-560", width: 560, height: 800 },
  { name: "inline-561", width: 561, height: 800 },
  { name: "desktop-1280", width: 1280, height: 800 },
];

let failed = 0;
const check = (name, ok, detail) => {
  console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`);
  if (!ok) failed++;
};

(async () => {
  const launchOpts = process.env.CHROMIUM_PATH ? { executablePath: process.env.CHROMIUM_PATH } : {};
  const browser = await chromium.launch(launchOpts);
  try {
    for (const route of ROUTES) {
      for (const vp of VIEWPORTS) {
        const label = `${route} ${vp.name} (${vp.width}x${vp.height})`;
        const page = await browser.newPage({
          viewport: { width: vp.width, height: vp.height },
          bypassCSP: true,
        });
        const errors = [];
        page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
        page.on("pageerror", (e) => errors.push(String(e)));

        try {
          const res = await page.goto(`${base}${route}`, { waitUntil: "networkidle" });
          check(`${label}: answers 200`, res !== null && res.status() === 200, res && res.status());
          await page.evaluate(() => document.fonts.ready);

          const brand = await page.locator(".bk-brand a").evaluateAll(links => links.map(a => {
            const { width, height, top, bottom } = a.getBoundingClientRect();
            return { width, height, top, bottom };
          }));
          check(`${label}: both brand links >= 24x24px`,
            brand.length === 2 && brand.every(a => a.width >= MIN_TARGET && a.height >= MIN_TARGET), brand);
          if (vp.width <= 560 && brand.length === 2) {
            check(`${label}: room for focus outline between stacked links`, brand[1].top - brand[0].bottom >= 6, brand);
          }

          const result = await page.evaluate((minTarget) => {
            const links = Array.from(document.querySelectorAll(".bk-route-links a")).map((a) => {
              const r = a.getBoundingClientRect();
              return {
                text: a.textContent.trim(),
                href: a.getAttribute("href"),
                width: Number(r.width.toFixed(2)),
                height: Number(r.height.toFixed(2)),
                left: Number(r.left.toFixed(2)),
                right: Number(r.right.toFixed(2)),
                top: Number(r.top.toFixed(2)),
                bottom: Number(r.bottom.toFixed(2)),
              };
            });

            const undersized = links.filter((l) => l.width < minTarget - 0.01 || l.height < minTarget - 0.01);

            const overlaps = [];
            for (let i = 0; i < links.length; i++) {
              for (let j = i + 1; j < links.length; j++) {
                const a = links[i];
                const b = links[j];
                const overlapX = Math.min(a.right, b.right) - Math.max(a.left, b.left);
                const overlapY = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
                if (overlapX > 0.01 && overlapY > 0.01) {
                  overlaps.push({
                    a: a.text,
                    b: b.text,
                    overlapX: Number(overlapX.toFixed(2)),
                    overlapY: Number(overlapY.toFixed(2)),
                  });
                }
              }
            }

            const separators = Array.from(document.querySelectorAll(".bk-route-row > span")).map((s) => {
              const cs = getComputedStyle(s);
              return {
                text: s.textContent.trim(),
                ariaHidden: s.getAttribute("aria-hidden"),
                fontSize: cs.fontSize,
                fontFamily: cs.fontFamily,
              };
            });

            const pageOverflow = {
              scrollWidth: document.documentElement.scrollWidth,
              innerWidth: window.innerWidth,
            };

            return { links, undersized, overlaps, separators, pageOverflow };
          }, MIN_TARGET);

          check(`${label}: renders 4 route links`, result.links.length === 4, result.links.length);
          check(`${label}: all route links >= 24x24px`, result.undersized.length === 0, result.undersized);
          check(`${label}: zero bounding-box overlap between route links`, result.overlaps.length === 0, result.overlaps);
          check(
            `${label}: decorative separators are aria-hidden and inherit 14px body style`,
            result.separators.length === 2 &&
              result.separators.every((s) => s.ariaHidden === "true" && s.fontSize === "14px"),
            result.separators,
          );
          check(
            `${label}: zero horizontal page overflow`,
            result.pageOverflow.scrollWidth <= result.pageOverflow.innerWidth,
            result.pageOverflow,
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
