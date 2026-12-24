// Regression checks for Beginner's Book SVG figures in Chromium against hermet dev.
// Verifies:
//  - Wide generated diagrams fit within the reading column with zero horizontal overflow
//    on figure paragraphs at both desktop (1280x800) and narrow mobile (320x568) viewports.
//  - Figure paragraphs are not scrollable containers (overflow-x is neither auto nor scroll).
//  - Narrow generated diagrams smaller than the reading column render at their natural width
//    without upscaling.
//  - Illustrated -wide.svg / -small.svg figures keep their responsive swap at the 700px
//    breakpoint and fill the figure container cleanly.
// Exits with status 1 if a check fails.
//
// Usage, in website/ after hermet build:
//   sh ../scripts/with-hermet-dev.sh 8787 / default node tests/book-figures.cjs http://127.0.0.1:8787
const { chromium } = require("playwright");

const base = process.argv[2];
if (!base) { console.error("usage: node tests/book-figures.cjs <base URL>"); process.exit(2); }

const WIDE_PAGES = [
  "/book/appendices/c/",
  "/book/chapter-04/04-03/",
  "/book/chapter-23/23-06/",
  "/ja/book/appendices/c/",
];

const NARROW_PAGE = "/book/chapter-34/34-07/";
const NARROW_IMG = "/figures/en-34-9a.svg";

const ILLUSTRATED_PAGE = "/book/chapter-01/01-05/";
const ILLUSTRATED_WIDE = "/figures/en-1-11-wide.svg";
const ILLUSTRATED_SMALL = "/figures/en-1-11-small.svg";

const VIEWPORTS = [
  { name: "desktop", width: 1280, height: 800 },
  { name: "mobile", width: 320, height: 568 },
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
    for (const vp of VIEWPORTS) {
      const context = await browser.newContext({ viewport: { width: vp.width, height: vp.height } });
      const page = await context.newPage();
      try {
        for (const url of WIDE_PAGES) {
          const label = `${vp.name} (${vp.width}x${vp.height}) ${url}`;
          const res = await page.goto(`${base}${url}`, { waitUntil: "networkidle" });
          check(`${label}: answers 200`, res !== null && res.status() === 200, res && res.status());

          const metrics = await page.evaluate(() => {
            const ps = Array.from(document.querySelectorAll('.bk-body p:has(> img[src^="/figures/"])'));
            return {
              pageOverflow: document.documentElement.scrollWidth - window.innerWidth,
              count: ps.length,
              issues: ps.flatMap((p) => {
                const cs = getComputedStyle(p);
                const img = p.querySelector('img[src^="/figures/"]');
                const r = img.getBoundingClientRect();
                const bad = [];
                if (p.scrollWidth > p.clientWidth) {
                  bad.push({ kind: "paragraph-overflow", src: img.getAttribute("src"), scrollWidth: p.scrollWidth, clientWidth: p.clientWidth });
                }
                if (cs.overflowX === "auto" || cs.overflowX === "scroll") {
                  bad.push({ kind: "scrollable-overflow-x", src: img.getAttribute("src"), overflowX: cs.overflowX });
                }
                if (r.width > p.clientWidth + 0.5) {
                  bad.push({ kind: "img-wider-than-container", src: img.getAttribute("src"), imgWidth: r.width, clientWidth: p.clientWidth });
                }
                return bad;
              }),
            };
          });

          check(`${label}: has book figures`, metrics.count > 0, metrics.count);
          check(`${label}: zero horizontal page overflow`, metrics.pageOverflow <= 0, metrics.pageOverflow);
          check(`${label}: zero figure overflow or scrollable regions`, metrics.issues.length === 0, metrics.issues);
        }
      } finally {
        await context.close();
      }
    }

    // Narrow diagram intrinsic sizing on desktop
    {
      const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      const page = await context.newPage();
      try {
        const res = await page.goto(`${base}${NARROW_PAGE}`, { waitUntil: "networkidle" });
        check(`desktop ${NARROW_PAGE}: answers 200`, res !== null && res.status() === 200, res && res.status());
        const narrow = await page.evaluate((src) => {
          const img = document.querySelector(`img[src="${src}"]`);
          const r = img.getBoundingClientRect();
          return {
            naturalWidth: img.naturalWidth,
            renderedWidth: Math.round(r.width * 10) / 10,
            naturalHeight: img.naturalHeight,
            renderedHeight: Math.round(r.height * 10) / 10,
          };
        }, NARROW_IMG);
        check(
          `desktop ${NARROW_IMG}: renders at natural width without upscaling`,
          narrow.naturalWidth > 0 && narrow.naturalWidth < 740 && Math.abs(narrow.renderedWidth - narrow.naturalWidth) <= 0.5,
          narrow,
        );
      } finally {
        await context.close();
      }
    }

    // Illustrated -wide.svg / -small.svg responsive swap at 700px breakpoint
    for (const [vp, expectWide] of [
      [{ name: "desktop-701+", width: 1280, height: 800 }, true],
      [{ name: "mobile-320", width: 320, height: 568 }, false],
    ]) {
      const context = await browser.newContext({ viewport: { width: vp.width, height: vp.height } });
      const page = await context.newPage();
      try {
        const res = await page.goto(`${base}${ILLUSTRATED_PAGE}`, { waitUntil: "networkidle" });
        check(`${vp.name} ${ILLUSTRATED_PAGE}: answers 200`, res !== null && res.status() === 200, res && res.status());
        const ill = await page.evaluate(([wideSrc, smallSrc]) => {
          const wide = document.querySelector(`img[src="${wideSrc}"]`);
          const small = document.querySelector(`img[src="${smallSrc}"]`);
          const p = wide.parentElement;
          return {
            wideDisplay: getComputedStyle(wide).display,
            smallDisplay: getComputedStyle(small).display,
            wideWidth: Math.round(wide.getBoundingClientRect().width),
            smallWidth: Math.round(small.getBoundingClientRect().width),
            clientWidth: p.clientWidth,
            scrollWidth: p.scrollWidth,
          };
        }, [ILLUSTRATED_WIDE, ILLUSTRATED_SMALL]);
        check(
          `${vp.name} illustrated figure swap and full-width fit`,
          (expectWide
            ? ill.wideDisplay === "block" && ill.smallDisplay === "none" && ill.wideWidth === ill.clientWidth
            : ill.wideDisplay === "none" && ill.smallDisplay === "block" && ill.smallWidth === ill.clientWidth)
            && ill.scrollWidth <= ill.clientWidth,
          ill,
        );
      } finally {
        await context.close();
      }
    }
  } finally {
    await browser.close();
  }

  if (failed > 0) {
    console.error(`FAILED: ${failed} check(s)`);
    process.exit(1);
  }
  console.log("passed: 0 NG");
})();
