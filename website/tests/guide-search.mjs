// Guide search live-region and keyboard-focus regression checks, in Chromium against hermet dev.
// Verifies x-guide-search on /guide and /guide/pages:
//  - persistent [data-status] live region (role="status", aria-live="polite", aria-atomic="true") stays unhidden
//    and updates on plural matches, singular match, zero matches, and cleared input
//  - .hm-search__empty stays a visual fallback without role="status"
//  - ArrowDown and ArrowUp from .hm-search__close move focus to the first/last result when results exist,
//    and to .hm-search__input when no results exist
//  - .hm-search__close exposes visible text and accessible name "Close", meets the 24x24 CSS px target size,
//    closes the dialog on click, and stays unclipped without overflow under WCAG 1.4.12 text spacing at 320px width
// Exits with status 1 if a check fails.
//
// Usage, in website/ after hermet build:
//   sh ../scripts/with-hermet-dev.sh 8787 / default node tests/guide-search.mjs http://127.0.0.1:8787
import { chromium } from "../../scripts/playwright.mjs";

const base = process.argv[2];
if (!base) { console.error("usage: node tests/guide-search.mjs <base URL>"); process.exit(2); }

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

let failed = 0;
const check = (name, ok, detail) => {
  console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`);
  if (!ok) failed++;
};

const readSearchState = (page) =>
  page.evaluate(() => {
    const dialog = document.querySelector("dialog.hm-search");
    const status = dialog && dialog.querySelector("[data-status]");
    const empty = dialog && dialog.querySelector(".hm-search__empty");
    const list = dialog && dialog.querySelector(".hm-search__results");
    const results = list ? [...list.querySelectorAll("a.hm-search__result")].map((a) => ({
      href: a.getAttribute("href"),
      title: a.querySelector(".hm-search__title")?.textContent ?? "",
    })) : [];
    const active = document.activeElement;
    return {
      open: Boolean(dialog && dialog.open),
      status: status ? {
        role: status.getAttribute("role"),
        ariaLive: status.getAttribute("aria-live"),
        ariaAtomic: status.getAttribute("aria-atomic"),
        hidden: status.hidden,
        text: status.textContent,
      } : null,
      empty: empty ? {
        role: empty.getAttribute("role"),
        hidden: empty.hidden,
        text: empty.textContent,
      } : null,
      listHidden: list ? list.hidden : null,
      results,
      activeClass: active ? active.className : null,
      activeHref: active ? active.getAttribute("href") : null,
    };
  });

(async () => {
  const launchOpts = process.env.CHROMIUM_PATH ? { executablePath: process.env.CHROMIUM_PATH } : {};
  const browser = await chromium.launch(launchOpts);
  try {
    for (const path of ["/guide", "/guide/pages"]) {
      const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
      const errors = [];
      page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
      page.on("pageerror", (e) => errors.push(String(e)));

      try {
        const res = await page.goto(`${base}${path}`);
        check(`${path}: answers 200`, res !== null && res.status() === 200, res && res.status());

        await page.waitForFunction(() => {
          const el = document.querySelector("x-guide-search");
          return el && !el.hidden && el.dataset.ready === "1";
        });

        await page.click("x-guide-search > button");
        const opened = await readSearchState(page);
        check(
          `${path}: dialog opens with persistent empty live region and non-status visual empty state`,
          opened.open &&
            opened.status !== null &&
            opened.status.role === "status" &&
            opened.status.ariaLive === "polite" &&
            opened.status.ariaAtomic === "true" &&
            !opened.status.hidden &&
            opened.status.text === "" &&
            opened.empty !== null &&
            opened.empty.role === null &&
            opened.empty.hidden &&
            opened.activeClass === "hm-search__input",
          opened,
        );

        // Multiple matches
        await page.fill(".hm-search__input", "what");
        const multi = await readSearchState(page);
        check(
          `${path}: multiple matches update persistent live region with plural count and query`,
          !multi.listHidden &&
            multi.results.length > 1 &&
            multi.empty.hidden &&
            !multi.status.hidden &&
            multi.status.text === `${multi.results.length} results for "what".`,
          multi,
        );

        // Singular match
        await page.fill(".hm-search__input", "glossary");
        const single = await readSearchState(page);
        check(
          `${path}: single match uses singular wording in live region`,
          !single.listHidden &&
            single.results.length === 1 &&
            single.empty.hidden &&
            !single.status.hidden &&
            single.status.text === '1 result for "glossary".',
          single,
        );

        // Zero matches
        await page.fill(".hm-search__input", "zzzznoresult");
        const zero = await readSearchState(page);
        check(
          `${path}: zero matches show visual empty fallback and announce no-match message`,
          zero.listHidden &&
            zero.results.length === 0 &&
            !zero.empty.hidden &&
            zero.empty.text === 'No pages match "zzzznoresult".' &&
            !zero.status.hidden &&
            zero.status.text === 'No pages match "zzzznoresult".',
          zero,
        );

        // ArrowDown and ArrowUp from .hm-search__close when no results exist -> focus input
        await page.focus(".hm-search__close");
        await page.keyboard.press("ArrowDown");
        const emptyDown = await readSearchState(page);
        check(
          `${path}: ArrowDown from close button with no results focuses search input`,
          emptyDown.activeClass === "hm-search__input",
          emptyDown.activeClass,
        );

        await page.focus(".hm-search__close");
        await page.keyboard.press("ArrowUp");
        const emptyUp = await readSearchState(page);
        check(
          `${path}: ArrowUp from close button with no results focuses search input`,
          emptyUp.activeClass === "hm-search__input",
          emptyUp.activeClass,
        );

        // Cleared input
        await page.fill(".hm-search__input", "");
        const cleared = await readSearchState(page);
        check(
          `${path}: clearing input empties live region and hides empty fallback`,
          cleared.listHidden &&
            cleared.empty.hidden &&
            cleared.empty.text === "" &&
            !cleared.status.hidden &&
            cleared.status.text === "",
          cleared,
        );

        // ArrowDown and ArrowUp from .hm-search__close when results exist
        await page.fill(".hm-search__input", "what");
        await page.keyboard.press("Tab");
        const onClose = await readSearchState(page);
        check(
          `${path}: Tab from input focuses .hm-search__close`,
          onClose.activeClass === "hm-search__close",
          onClose.activeClass,
        );

        await page.keyboard.press("ArrowDown");
        const closeDown = await readSearchState(page);
        check(
          `${path}: ArrowDown from close button focuses first result`,
          closeDown.activeClass === "hm-search__result" &&
            closeDown.activeHref === closeDown.results[0].href,
          { activeClass: closeDown.activeClass, activeHref: closeDown.activeHref, first: closeDown.results[0] },
        );

        await page.focus(".hm-search__close");
        await page.keyboard.press("ArrowUp");
        const closeUp = await readSearchState(page);
        const last = closeUp.results[closeUp.results.length - 1];
        check(
          `${path}: ArrowUp from close button focuses last result`,
          closeUp.activeClass === "hm-search__result" &&
            closeUp.activeHref === last.href,
          { activeClass: closeUp.activeClass, activeHref: closeUp.activeHref, last },
        );

        // Wrap-around from last result on ArrowDown returns to input, and Escape closes dialog
        await page.keyboard.press("ArrowDown");
        const wrapped = await readSearchState(page);
        check(
          `${path}: ArrowDown from last result wraps back to search input`,
          wrapped.activeClass === "hm-search__input",
          wrapped.activeClass,
        );

        await page.keyboard.press("Escape");
        const closed = await readSearchState(page);
        check(`${path}: Escape closes the search dialog`, !closed.open, closed.open);

        // Close button label, accessible name, 24x24 target size, and click dismissal
        await page.click("x-guide-search > button");
        const closeMeta = await page.evaluate(() => {
          const btn = document.querySelector("dialog.hm-search .hm-search__close");
          if (!btn) return null;
          const rect = btn.getBoundingClientRect();
          return {
            text: btn.textContent.trim(),
            ariaLabel: btn.getAttribute("aria-label"),
            width: Math.round(rect.width * 100) / 100,
            height: Math.round(rect.height * 100) / 100,
          };
        });
        check(
          `${path}: .hm-search__close has visible label "Close" without conflicting aria-label`,
          closeMeta !== null &&
            closeMeta.text === "Close" &&
            closeMeta.ariaLabel === null,
          closeMeta,
        );
        check(
          `${path}: .hm-search__close target size is at least 24x24 CSS px`,
          closeMeta !== null && closeMeta.width >= 24 && closeMeta.height >= 24,
          closeMeta,
        );

        const cdp = await page.context().newCDPSession(page);
        const { nodes } = await cdp.send("Accessibility.getFullAXTree");
        const closeAx = nodes.find(
          (n) =>
            n.role &&
            n.role.value === "button" &&
            n.name &&
            n.name.value === "Close",
        );
        check(
          `${path}: AX tree exposes .hm-search__close as button with accessible name "Close"`,
          Boolean(closeAx),
          closeAx ? { role: closeAx.role.value, name: closeAx.name.value } : null,
        );

        await page.click("dialog.hm-search .hm-search__close");
        const clickClosed = await readSearchState(page);
        check(
          `${path}: clicking .hm-search__close closes the search dialog`,
          !clickClosed.open,
          clickClosed.open,
        );

        check(`${path}: raised no error`, errors.length === 0, errors);
      } finally {
        await page.close();
      }

      // 320px mobile viewport with WCAG 1.4.12 text-spacing overrides
      const mobilePage = await browser.newPage({
        viewport: { width: 320, height: 568 },
        bypassCSP: true,
      });
      const mobileErrors = [];
      mobilePage.on("console", (m) => { if (m.type() === "error") mobileErrors.push(m.text()); });
      mobilePage.on("pageerror", (e) => mobileErrors.push(String(e)));

      try {
        const res = await mobilePage.goto(`${base}${path}`, { waitUntil: "networkidle" });
        check(`${path} (320px text-spacing): answers 200`, res !== null && res.status() === 200, res && res.status());
        await mobilePage.evaluate(() => document.fonts.ready);
        await mobilePage.waitForFunction(() => {
          const el = document.querySelector("x-guide-search");
          return el && !el.hidden && el.dataset.ready === "1";
        });
        await mobilePage.addStyleTag({ content: WCAG_TEXT_SPACING_CSS });

        await mobilePage.click("x-guide-search > button");
        const layout = await mobilePage.evaluate(() => {
          const dialog = document.querySelector("dialog.hm-search");
          const field = dialog && dialog.querySelector(".hm-search__field");
          const input = dialog && dialog.querySelector(".hm-search__input");
          const btn = dialog && dialog.querySelector(".hm-search__close");
          if (!dialog || !field || !input || !btn) return null;
          const dialogRect = dialog.getBoundingClientRect();
          const fieldRect = field.getBoundingClientRect();
          const inputRect = input.getBoundingClientRect();
          const btnRect = btn.getBoundingClientRect();
          const style = getComputedStyle(btn);
          const fontSize = parseFloat(style.fontSize);
          return {
            open: dialog.open,
            pageScrollWidth: document.documentElement.scrollWidth,
            innerWidth: window.innerWidth,
            dialogScrollWidth: dialog.scrollWidth,
            dialogClientWidth: dialog.clientWidth,
            fieldScrollWidth: field.scrollWidth,
            fieldClientWidth: field.clientWidth,
            btnWidth: Math.round(btnRect.width * 100) / 100,
            btnHeight: Math.round(btnRect.height * 100) / 100,
            btnScrollWidth: btn.scrollWidth,
            btnClientWidth: btn.clientWidth,
            btnScrollHeight: btn.scrollHeight,
            btnClientHeight: btn.clientHeight,
            btnRightOverflow: Math.round((btnRect.right - dialogRect.right) * 100) / 100,
            btnBottomOverflow: Math.round((btnRect.bottom - fieldRect.bottom) * 100) / 100,
            inputWidth: Math.round(inputRect.width * 100) / 100,
            lineHeightRatio: Math.round((parseFloat(style.lineHeight) / fontSize) * 100) / 100,
            letterSpacingRatio: Math.round((parseFloat(style.letterSpacing) / fontSize) * 100) / 100,
          };
        });
        check(
          `${path} (320px text-spacing): WCAG 1.4.12 spacing overrides applied to .hm-search__close`,
          layout !== null &&
            layout.open &&
            layout.lineHeightRatio >= 1.49 &&
            layout.letterSpacingRatio >= 0.11,
          layout,
        );
        check(
          `${path} (320px text-spacing): .hm-search__close meets 24x24 target size with no clipping or overflow`,
          layout !== null &&
            layout.btnWidth >= 24 &&
            layout.btnHeight >= 24 &&
            layout.btnScrollWidth <= layout.btnClientWidth + 1 &&
            layout.btnScrollHeight <= layout.btnClientHeight + 1 &&
            layout.btnRightOverflow <= 1 &&
            layout.btnBottomOverflow <= 1 &&
            layout.fieldScrollWidth <= layout.fieldClientWidth + 1 &&
            layout.dialogScrollWidth <= layout.dialogClientWidth + 1 &&
            layout.pageScrollWidth <= layout.innerWidth &&
            layout.inputWidth >= 100,
          layout,
        );
        check(`${path} (320px text-spacing): raised no error`, mobileErrors.length === 0, mobileErrors);
      } finally {
        await mobilePage.close();
      }
    }
  } finally {
    await browser.close();
  }
  console.log(failed ? `failed: ${failed}` : "passed: 0 NG");
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
