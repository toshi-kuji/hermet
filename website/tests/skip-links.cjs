// Keyboard skip-link regression checks for the Hermet website, in Chromium against hermet dev.
// Uses actual Tab and Enter key presses end to end across the four page templates (/, /guide, /guide/pages, /faq):
//  - on a fresh page, the first Tab focuses "Skip to main content" and makes it visible on screen
//  - Enter moves focus to #main-content, and the next Tab lands inside #main-content, past the header
//  - on /faq, activating "Skip to answers" moves focus to #faq-answers, and the next Tab reaches the first answer link,
//    bypassing the question index
// Exits with status 1 if a check fails.
//
// Usage, in website/ after hermet build:
//   sh ../scripts/with-hermet-dev.sh 8787 / default node tests/skip-links.cjs http://127.0.0.1:8787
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
    const cx = r.left + r.width / 2;
    const cy = r.top + r.height / 2;
    const hit = document.elementFromPoint(cx, cy);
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

const isVisibleSkipLink = (state, href, text) =>
  state !== null &&
  state.tag === "a" &&
  state.href === href &&
  state.text === text &&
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
    for (const path of ["/", "/guide", "/guide/pages", "/faq"]) {
      const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
      const errors = [];
      page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
      page.on("pageerror", (e) => errors.push(String(e)));

      try {
        const res = await page.goto(`${base}${path}`);
        check(`${path}: answers 200`, res !== null && res.status() === 200, res && res.status());

        const atRest = await page.evaluate(() => {
          const a = document.querySelector('a.hm-skip-link[href="#main-content"]');
          if (!a) return null;
          const s = getComputedStyle(a);
          const r = a.getBoundingClientRect();
          return { clipPath: s.clipPath, width: r.width, height: r.height };
        });
        check(
          `${path}: "Skip to main content" is visually hidden before Tab`,
          atRest !== null && atRest.clipPath !== "none" && atRest.width <= 1 && atRest.height <= 1,
          atRest,
        );

        await page.keyboard.press("Tab");
        const firstTab = await activeSkipLinkState(page);
        check(
          `${path}: first Tab focuses "Skip to main content" and makes it visible on screen`,
          isVisibleSkipLink(firstTab, "#main-content", "Skip to main content"),
          firstTab,
        );

        await page.keyboard.press("Enter");
        const afterMainEnter = await page.evaluate(() => {
          const el = document.activeElement;
          return el ? { tag: el.localName, id: el.id, hash: location.hash } : null;
        });
        check(
          `${path}: Enter moves focus to #main-content`,
          afterMainEnter !== null &&
            afterMainEnter.tag === "main" &&
            afterMainEnter.id === "main-content" &&
            afterMainEnter.hash === "#main-content",
          afterMainEnter,
        );

        await page.keyboard.press("Tab");
        const afterMainTab = await page.evaluate(() => {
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
          `${path}: next Tab lands inside #main-content, past the header`,
          afterMainTab.inMain && !afterMainTab.inHeader,
          afterMainTab,
        );

        if (path === "/faq") {
          const faqSkipState = await activeSkipLinkState(page);
          check(
            `/faq: Tab inside #main-content focuses "Skip to answers" and makes it visible on screen`,
            isVisibleSkipLink(faqSkipState, "#faq-answers", "Skip to answers"),
            faqSkipState,
          );

          await page.keyboard.press("Enter");
          const afterAnswersEnter = await page.evaluate(() => {
            const el = document.activeElement;
            return el ? { tag: el.localName, id: el.id, hash: location.hash } : null;
          });
          check(
            `/faq: Enter on "Skip to answers" moves focus to #faq-answers`,
            afterAnswersEnter !== null &&
              afterAnswersEnter.id === "faq-answers" &&
              afterAnswersEnter.hash === "#faq-answers",
            afterAnswersEnter,
          );

          await page.keyboard.press("Tab");
          const afterAnswersTab = await page.evaluate(() => {
            const el = document.activeElement;
            const answers = document.getElementById("faq-answers");
            const questions = document.querySelector("nav.questions");
            const firstAnswerLink = answers ? answers.querySelector("a[href]") : null;
            return {
              tag: el ? el.localName : null,
              href: el ? el.getAttribute("href") : null,
              text: el ? el.textContent.trim() : null,
              inAnswers: Boolean(el && answers && answers.contains(el) && el !== answers),
              inQuestions: Boolean(el && questions && questions.contains(el)),
              isFirstAnswerLink: Boolean(el && firstAnswerLink && el === firstAnswerLink),
            };
          });
          check(
            `/faq: next Tab reaches the first answer link, bypassing the question index`,
            afterAnswersTab.inAnswers &&
              !afterAnswersTab.inQuestions &&
              afterAnswersTab.isFirstAnswerLink &&
              afterAnswersTab.href === "#fit",
            afterAnswersTab,
          );
        }

        check(`${path}: raised no error`, errors.length === 0, errors);
      } finally {
        await page.close();
      }
    }

    const expectedNavLinks = ["Guide", "Book", "Q&A", "Docs", "GitHub"];
    for (const path of ["/", "/guide", "/guide/pages", "/faq"]) {
      const page = await browser.newPage({ viewport: { width: 320, height: 568 } });
      const errors = [];
      page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
      page.on("pageerror", (e) => errors.push(String(e)));

      try {
        const res = await page.goto(`${base}${path}`);
        check(`${path} (320x568): answers 200`, res !== null && res.status() === 200, res && res.status());

        const layout = await page.evaluate(() => {
          const links = [...document.querySelectorAll('header nav[aria-label="Site"] a')].map((a) => {
            const s = getComputedStyle(a);
            const r = a.getBoundingClientRect();
            return {
              text: a.textContent.trim(),
              href: a.getAttribute("href"),
              display: s.display,
              visibility: s.visibility,
              width: r.width,
              height: r.height,
              left: r.left,
              right: r.right,
              top: r.top,
              bottom: r.bottom,
            };
          });
          const header = document.querySelector("header");
          const nav = document.querySelector('header nav[aria-label="Site"]');
          const brand = document.querySelector("header a[href='/']");
          const tools = document.querySelector("header button");
          const headerRect = header ? header.getBoundingClientRect() : null;
          const navRect = nav ? nav.getBoundingClientRect() : null;
          const brandRect = brand ? brand.getBoundingClientRect() : null;
          const toolsRect = tools ? tools.getBoundingClientRect() : null;
          return {
            innerWidth: window.innerWidth,
            header: header && headerRect
              ? {
                  scrollWidth: header.scrollWidth,
                  clientWidth: header.clientWidth,
                  left: headerRect.left,
                  right: headerRect.right,
                }
              : null,
            nav: nav && navRect
              ? {
                  scrollWidth: nav.scrollWidth,
                  clientWidth: nav.clientWidth,
                  left: navRect.left,
                  right: navRect.right,
                }
              : null,
            links,
            brandAndToolsShareRow: Boolean(
              brandRect && toolsRect && toolsRect.top < brandRect.bottom && brandRect.top < toolsRect.bottom,
            ),
          };
        });

        check(
          `${path} (320x568): header and nav have no horizontal overflow`,
          layout.header !== null &&
            layout.nav !== null &&
            layout.header.scrollWidth <= layout.innerWidth &&
            layout.header.left >= 0 &&
            layout.header.right <= layout.innerWidth &&
            layout.nav.scrollWidth <= layout.nav.clientWidth &&
            layout.nav.left >= 0 &&
            layout.nav.right <= layout.innerWidth,
          { innerWidth: layout.innerWidth, header: layout.header, nav: layout.nav },
        );
        check(
          `${path} (320x568): all header nav links are visible and within viewport`,
          layout.links.length === expectedNavLinks.length &&
            expectedNavLinks.every((label, i) => {
              const link = layout.links[i];
              return (
                link &&
                link.text === label &&
                link.display !== "none" &&
                link.visibility === "visible" &&
                link.width > 0 &&
                link.height >= 44 &&
                link.left >= 0 &&
                link.right <= layout.innerWidth
              );
            }),
          layout.links,
        );
        check(
          `${path} (320x568): brand and tools remain on the top row`,
          layout.brandAndToolsShareRow,
        );
        check(`${path} (320x568): raised no error`, errors.length === 0, errors);
      } finally {
        await page.close();
      }
    }
    // On narrow Book pages the focusable region itself must scroll.
    for (const path of ["/book/chapter-01/01-01/", "/ja/book/chapter-01/01-01/"]) {
      const page = await browser.newPage({ viewport: { width: 320, height: 568 } });
      try {
        await page.goto(base + path);
        const region = page.locator(".bk-body .md-table").first();
        await region.waitFor({ state: "visible", timeout: 5000 });
        for (let i = 0; i < 30 && !(await region.evaluate(el => el === document.activeElement)); i++) {
          await page.keyboard.press("Tab");
        }
        check(path + " Tab reaches the table region", await region.evaluate(el => el === document.activeElement));
        await page.keyboard.press("ArrowRight");
        await page.waitForFunction(() => document.querySelector(".bk-body .md-table").scrollLeft > 0, null, { timeout: 3000 });
      } finally {
        await page.close();
      }
    }
    // Wide generated Book diagrams must be keyboard-focusable scrollable regions with localized labels.
    for (const [path, labelPattern] of [
      ["/book/appendices/c/", /^Figure /],
      ["/ja/book/appendices/c/", /^図/],
    ]) {
      const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
      try {
        await page.goto(base + path);
        await page.locator(".bk-body .md-figure").first().waitFor({ state: "visible", timeout: 5000 });
        const targetIndex = await page.evaluate(() => {
          const figs = [...document.querySelectorAll(".bk-body .md-figure")];
          const overflow = figs.findIndex((el) => el.scrollWidth > el.clientWidth);
          return overflow >= 0 ? overflow : 0;
        });
        const figure = page.locator(".bk-body .md-figure").nth(targetIndex);
        const meta = await figure.evaluate((el) => {
          const img = el.querySelector("img");
          return {
            role: el.getAttribute("role"),
            tabindex: el.getAttribute("tabindex"),
            label: el.getAttribute("aria-label") || "",
            alt: img ? img.getAttribute("alt") || "" : "",
            scrollWidth: el.scrollWidth,
            clientWidth: el.clientWidth,
          };
        });
        check(`${path} .md-figure exposes region role, tabindex=0, localized aria-label, and inner img alt`, meta.role === "region" && meta.tabindex === "0" && labelPattern.test(meta.label) && meta.alt.trim().length > 0, meta);
        for (let i = 0; i < 60 && !(await figure.evaluate((el) => el === document.activeElement)); i++) {
          await page.keyboard.press("Tab");
        }
        check(`${path} Tab reaches the figure region`, await figure.evaluate((el) => el === document.activeElement));
        if (meta.scrollWidth > meta.clientWidth) {
          await page.keyboard.press("ArrowRight");
          await page.waitForFunction(
            (idx) => document.querySelectorAll(".bk-body .md-figure")[idx].scrollLeft > 0,
            targetIndex,
            { timeout: 3000 },
          );
        }
      } finally {
        await page.close();
      }
    }
  } finally {
    await browser.close();
  }
  console.log(failed ? `failed: ${failed}` : "passed: 0 NG");
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
