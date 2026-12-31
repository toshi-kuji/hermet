// WCAG 2.2 SC 1.4.12 (Text Spacing) regression checks for the Hermet website, in Chromium against hermet dev.
// Injects WCAG 1.4.12 text-spacing overrides on / across all three hero headline variants (#for-workers, #for-rust,
// #for-ai) at desktop (1280x800) and narrow mobile (320x568) viewports and verifies:
//  - zero horizontal page overflow (document.documentElement.scrollWidth <= window.innerWidth)
//  - zero clipped text inside .hm-window containers (including .hm-window__bar, [data-file-name], .hm-window__address)
//  - zero horizontal overflow inside .hm-workflow items
// Exits with status 1 if a check fails.
//
// Usage, in website/ after hermet build:
//   sh ../scripts/with-hermet-dev.sh 8787 / default node tests/text-spacing.mjs http://127.0.0.1:8787
import { chromium } from "../../scripts/playwright.mjs";

const base = process.argv[2];
if (!base) { console.error("usage: node tests/text-spacing.mjs <base URL>"); process.exit(2); }

const WCAG_TEXT_SPACING_CSS = `
  * {
    line-height: 1.5 !important;
    letter-spacing: 0.12em !important;
    word-spacing: 0.16em !important;
  }
  p {
    margin-bottom: 2em !important;
  }
`;

const VIEWPORTS = [
  { name: "desktop", width: 1280, height: 800 },
  { name: "mobile", width: 320, height: 568 },
];

const HEADLINES = ["workers", "rust", "ai"];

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
      for (const headline of HEADLINES) {
        const label = `${vp.name} (${vp.width}x${vp.height}) #for-${headline}`;
        const page = await browser.newPage({
          viewport: { width: vp.width, height: vp.height },
          bypassCSP: true,
        });
        const errors = [];
        page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
        page.on("pageerror", (e) => errors.push(String(e)));

        try {
          const res = await page.goto(`${base}/#for-${headline}`, { waitUntil: "networkidle" });
          check(`${label}: answers 200`, res !== null && res.status() === 200, res && res.status());

          // Wait for fonts to load so metrics reflect real typography
          await page.evaluate(() => document.fonts.ready);

          await page.addStyleTag({ content: WCAG_TEXT_SPACING_CSS });

          // Verify WCAG spacing overrides actually applied
          const applied = await page.evaluate(() => {
            const s = getComputedStyle(document.body);
            const fs = parseFloat(s.fontSize);
            return {
              fontSize: fs,
              lineHeightRatio: parseFloat(s.lineHeight) / fs,
              letterSpacingRatio: parseFloat(s.letterSpacing) / fs,
              wordSpacingRatio: parseFloat(s.wordSpacing) / fs,
            };
          });
          check(
            `${label}: WCAG 1.4.12 spacing overrides applied`,
            applied.lineHeightRatio >= 1.49 && applied.letterSpacingRatio >= 0.11 && applied.wordSpacingRatio >= 0.15,
            applied,
          );

          // 1. Check horizontal page overflow
          const pageOverflow = await page.evaluate(() => ({
            scrollWidth: document.documentElement.scrollWidth,
            innerWidth: window.innerWidth,
            overflow: document.documentElement.scrollWidth - window.innerWidth,
          }));
          check(
            `${label}: zero horizontal page overflow`,
            pageOverflow.scrollWidth <= pageOverflow.innerWidth,
            pageOverflow,
          );

          // 2. Check .hm-window clipping (bar text, filenames, address pill, and window bounds)
          const windowClips = await page.evaluate(() => {
            const clips = [];
            for (const win of document.querySelectorAll(".hm-window")) {
              const winRect = win.getBoundingClientRect();
              if (win.scrollWidth > win.clientWidth + 1) {
                clips.push({
                  kind: "window-scroll",
                  text: (win.querySelector(".hm-window__bar")?.textContent || "").trim(),
                  scrollWidth: win.scrollWidth,
                  clientWidth: win.clientWidth,
                  overflow: win.scrollWidth - win.clientWidth,
                });
              }
              const bar = win.querySelector(".hm-window__bar");
              if (bar) {
                const barRect = bar.getBoundingClientRect();
                for (const span of bar.querySelectorAll("span:not(.hm-window__lights)")) {
                  const s = getComputedStyle(span);
                  if (s.display === "none") continue;
                  const r = span.getBoundingClientRect();
                  const rightClip = Math.round(r.right - winRect.right);
                  const barRightClip = Math.round(r.right - barRect.right);
                  const selfOverflowX = span.scrollWidth - span.clientWidth;
                  const selfOverflowY = span.scrollHeight - span.clientHeight;
                  if (rightClip > 1 || barRightClip > 1 || selfOverflowX > 1 || selfOverflowY > 1) {
                    clips.push({
                      kind: "bar-span",
                      text: span.textContent.trim(),
                      rightClip,
                      barRightClip,
                      selfOverflowX,
                      selfOverflowY,
                    });
                  }
                }
              }
            }
            return clips;
          });
          check(
            `${label}: zero .hm-window text clipping`,
            windowClips.length === 0,
            windowClips,
          );

          // 3. Check .hm-workflow items for horizontal overflow
          const workflowOverflows = await page.evaluate(() => {
            const items = [];
            for (const li of document.querySelectorAll(".hm-workflow li")) {
              if (li.scrollWidth > li.clientWidth + 1) {
                items.push({
                  text: li.textContent.trim(),
                  scrollWidth: li.scrollWidth,
                  clientWidth: li.clientWidth,
                  overflow: li.scrollWidth - li.clientWidth,
                });
              }
            }
            return items;
          });
          check(
            `${label}: zero .hm-workflow item overflow`,
            workflowOverflows.length === 0,
            workflowOverflows,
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
