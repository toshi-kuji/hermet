// The pages of the folders of Markdown, in Chromium against hermet dev (Issues #347 and #350): what tests/markdown.mjs reads in
// the generated files, as a browser applies it under the policy the pages are served with.
//  - /blog/ (the standard page with a layout.html and a style.css): the <style> of layout.html styles the layout's
//    own elements, the folder's style.css styles the page, and the Client Island whose element the layout holds
//    (src/components/menu.html) runs: its button hides and shows the navigation. The <script> of layout.html runs
//    too, from a file of the folder's pages (/assets/hermet/markdown.<hash>.js), beside the site's own JS
//  - /notes/ (Markdown alone): the standard CSS, and no script
//  - /docs/ (a page function of the site's own) and / (not from Markdown): no script, and nothing of the blog's CSS.
//    Under the policy of those pages a browser does not run the JS of the blog's layout
//  - no page raises an error (a refusal by the policy is one)
// Exits with status 1 if a check fails.
//
// Usage, in examples/markdown after hermet build:
//   sh ../../scripts/with-hermet-dev.sh 8809 / default node tests/browser.mjs http://127.0.0.1:8809
import { chromium } from "../../../scripts/playwright.mjs";

const base = process.argv[2];
if (!base) { console.error("usage: node tests/browser.mjs <base URL>"); process.exit(2); }

let failed = 0;
const check = (name, ok, detail) => { console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`); if (!ok) failed++; };

(async () => {
  const browser = await chromium.launch();
  const open = async (url, viewport = { width: 1280, height: 800 }) => {
    const page = await browser.newPage({ viewport });
    const errors = [];
    page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
    page.on("pageerror", (e) => errors.push(String(e)));
    const res = await page.goto(base + url);
    check(`${url} answers 200`, res.status() === 200, res.status());
    return { page, errors, policy: res.headers()["content-security-policy"] || "" };
  };
  const style = (page, selector, property) => page.evaluate(([s, p]) => { const e = document.querySelector(s); return e ? getComputedStyle(e)[p] : null; }, [selector, property]);
  const checkSkipLink = async (url, { hasFocusableInMain, bypassedSelector }) => {
    const { page, errors } = await open(url);
    try {
      const atRest = await page.evaluate(() => {
        const a = document.querySelector('a.skip-link[href="#main-content"]');
        if (!a) return null;
        const s = getComputedStyle(a);
        const r = a.getBoundingClientRect();
        return { clipPath: s.clipPath, width: r.width, height: r.height };
      });
      check(
        `${url}: "Skip to main content" is visually hidden before Tab`,
        atRest !== null && atRest.clipPath !== "none" && atRest.width <= 1 && atRest.height <= 1,
        atRest,
      );

      await page.keyboard.press("Tab");
      const firstTab = await page.evaluate(() => {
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
      check(
        `${url}: first Tab focuses "Skip to main content" and makes it visible on screen`,
        firstTab !== null &&
          firstTab.tag === "a" &&
          firstTab.href === "#main-content" &&
          firstTab.text === "Skip to main content" &&
          firstTab.clipPath === "none" &&
          firstTab.display !== "none" &&
          firstTab.visibility === "visible" &&
          firstTab.opacity > 0 &&
          firstTab.width > 1 &&
          firstTab.height > 1 &&
          firstTab.inViewport &&
          firstTab.unobscured,
        firstTab,
      );

      await page.keyboard.press("Enter");
      const afterEnter = await page.evaluate(() => {
        const el = document.activeElement;
        return el ? { tag: el.localName, id: el.id, tabIndex: el.getAttribute("tabindex"), hash: location.hash } : null;
      });
      check(
        `${url}: Enter moves focus to <main id="main-content" tabindex="-1">`,
        afterEnter !== null &&
          afterEnter.tag === "main" &&
          afterEnter.id === "main-content" &&
          afterEnter.tabIndex === "-1" &&
          afterEnter.hash === "#main-content",
        afterEnter,
      );

      await page.keyboard.press("Tab");
      const afterTab = await page.evaluate((sel) => {
        const el = document.activeElement;
        const main = document.getElementById("main-content");
        const bypassed = document.querySelector(sel);
        const afterMain = Boolean(
          el && main && (main.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0,
        );
        return {
          tag: el ? el.localName : null,
          href: el ? el.getAttribute("href") : null,
          text: el ? el.textContent.trim() : null,
          inMain: Boolean(el && main && main.contains(el) && el !== main),
          inBypassed: Boolean(el && bypassed && bypassed.contains(el)),
          afterMain,
        };
      }, bypassedSelector);
      check(
        hasFocusableInMain
          ? `${url}: next Tab lands inside #main-content, past ${bypassedSelector}`
          : `${url}: next Tab bypasses ${bypassedSelector} and moves past #main-content`,
        hasFocusableInMain
          ? afterTab.inMain && !afterTab.inBypassed
          : !afterTab.inBypassed && afterTab.afterMain,
        afterTab,
      );
      check(`${url}: skip-link flow raised no error`, errors.length === 0, errors);
    } finally {
      await page.close();
    }
  };

  // The pages of the folder with a layout.html: every one of them
  let layoutUrl = "";
  for (const url of ["/blog/", "/blog/first-post/", "/blog/second-post/"]) {
    const { page, errors, policy } = await open(url);
    // The page is served under its policy: the checks below are of what that policy lets through
    const hashes = (name) => ((policy.split(";").map((d) => d.trim()).find((d) => d.startsWith(name + " ")) || "").match(/'sha256-[^']+'/g) || []).length;
    check(`${url}: it is served with its policy, which allows by hash alone (the site's JS and the layout's; the site's CSS and the folder's)`, hashes("script-src") === 2 && hashes("style-src") === 2 && !policy.includes("'unsafe-inline'") && !/(script|style)-src[^;]*'self'/.test(policy), policy);
    check(`${url}: the <style> of layout.html styles the layout's own elements`, (await style(page, "header", "borderBottomWidth")) === "2px" && (await style(page, "article h1", "fontSize")) === "36px", { header: await style(page, "header", "borderBottomWidth"), h1: await style(page, "article h1", "fontSize") });
    check(`${url}: the folder's style.css styles the page`, (await style(page, "body", "maxWidth")) === "640px" && (await style(page, "nav.md-nav ul", "display")) === "flex", { body: await style(page, "body", "maxWidth"), nav: await style(page, "nav.md-nav ul", "display") });
    // The Client Island: the element is defined, and its button hides and shows the navigation
    await page.waitForFunction(() => customElements.get("x-menu") !== undefined && "ready" in document.querySelector("x-menu").dataset, null, { timeout: 10000 }).catch(() => {});
    const state = () => page.evaluate(() => ({ defined: customElements.get("x-menu") !== undefined, hidden: document.querySelector("x-menu nav").hidden, expanded: document.querySelector("x-menu button").getAttribute("aria-expanded") }));
    const first = await state();
    check(`${url}: the Client Island of the layout is defined, and the navigation is shown`, first.defined && first.hidden === false && first.expanded === "true", first);
    await page.locator("x-menu button").click();
    const closed = await state();
    check(`${url}: its button hides the navigation`, closed.hidden === true && closed.expanded === "false" && !(await page.locator("x-menu nav").isVisible()), closed);
    await page.locator("x-menu button").click();
    const again = await state();
    check(`${url}: and shows it again`, again.hidden === false && again.expanded === "true" && (await page.locator("x-menu nav").isVisible()), again);
    // The <script> of layout.html: its element is defined once, and it wrote what it counted in the page
    await page.waitForFunction(() => "words" in (document.querySelector("x-reading-time") || { dataset: {} }).dataset, null, { timeout: 10000 }).catch(() => {});
    const layoutJs = await page.evaluate(() => ({ defined: customElements.get("x-reading-time") !== undefined, words: Number(document.querySelector("x-reading-time").dataset.words), text: document.querySelector("x-reading-time").textContent, src: [...document.scripts].map((s) => new URL(s.src).pathname) }));
    check(`${url}: the JS of layout.html runs, from a file under /assets/hermet/, after the site's own`, layoutJs.defined && layoutJs.words > 0 && layoutJs.text.startsWith(`${layoutJs.words} words`) && layoutJs.src.length === 2 && /^\/assets\/menu\.[0-9a-f]{16}\.js$/.test(layoutJs.src[0]) && /^\/assets\/hermet\/markdown\.[0-9a-f]{16}\.js$/.test(layoutJs.src[1]), layoutJs);
    const file = await page.request.get(base + layoutJs.src[1]);
    check(`${url}: the file is served as JavaScript, kept by a browser for a year`, file.status() === 200 && /javascript/.test(file.headers()["content-type"] || "") && file.headers()["cache-control"] === "public, max-age=31536000, immutable" && file.headers()["x-content-type-options"] === "nosniff", file.headers());
    layoutUrl = layoutJs.src[1];
    check(`${url}: the page raised no error`, errors.length === 0, errors);
    await page.close();
  }

  // Markdown alone: the standard CSS (the navigation beside the content on a wide screen), and no script
  {
    const { page, errors } = await open("/notes/");
    const got = await page.evaluate(() => ({ scripts: document.scripts.length, scheme: getComputedStyle(document.documentElement).colorScheme, nav: document.querySelector("nav.md-nav").getBoundingClientRect().right, main: document.querySelector("main.md-content").getBoundingClientRect().left, menu: customElements.get("x-menu") !== undefined }));
    check("/notes/: the standard CSS is applied", got.scheme === "light dark" && got.nav <= got.main, got);
    check("/notes/: no script, and the Client Island of the blog's layout is not there", got.scripts === 0 && !got.menu, got);
    check("/notes/: the page raised no error", errors.length === 0, errors);
    await page.close();
  }

  // A page function of the site's own, and the page that is not from Markdown
  for (const url of ["/docs/", "/"]) {
    const { page, errors } = await open(url);
    const got = await page.evaluate(() => ({ scripts: document.scripts.length, menu: customElements.get("x-menu") !== undefined, reading: customElements.get("x-reading-time") !== undefined, body: getComputedStyle(document.body).maxWidth }));
    check(`${url}: no script, and nothing of the blog's CSS`, got.scripts === 0 && !got.menu && !got.reading && got.body !== "640px", got);
    // The JS of the blog's layout is allowed by the policy of the blog's pages alone: put in this page, a browser stops it
    const stopped = await page.evaluate((src) => new Promise((done) => {
      document.addEventListener("securitypolicyviolation", (e) => done({ directive: e.effectiveDirective, blocked: new URL(e.blockedURI).pathname }), { once: true });
      import(src).then(() => done({ loaded: true }), () => {});
      setTimeout(() => done({ timeout: true }), 5000);
    }), layoutUrl);
    check(`${url}: the policy of this page does not let the JS of the blog's layout run`, /^script-src/.test(stopped.directive || "") && stopped.blocked === layoutUrl && !(await page.evaluate(() => customElements.get("x-reading-time") !== undefined)), stopped);
    errors.length = 0;
    check(`${url}: the page raised no error`, errors.length === 0, errors);
    await page.close();
  }

  // Keyboard skip-link checks across /blog/* and /docs/*
  for (const [url, hasFocusableInMain] of [["/blog/", true], ["/blog/first-post/", false], ["/blog/second-post/", false]]) {
    await checkSkipLink(url, { hasFocusableInMain, bypassedSelector: "header" });
  }
  for (const url of ["/docs/", "/docs/writing/"]) {
    await checkSkipLink(url, { hasFocusableInMain: true, bypassedSelector: 'nav[aria-label="Pages"]' });
  }

  // Reflow and aspect-ratio checks for /docs/writing/ images (WCAG 2.2 SC 1.4.10 Reflow / Technique C37)
  for (const width of [320, 641, 768, 800, 1280]) {
    const { page, errors } = await open("/docs/writing/", { width, height: 800 });
    try {
      const images = page.locator("main img");
      const count = await images.count();
      for (let i = 0; i < count; i++) {
        await images.nth(i).scrollIntoViewIfNeeded();
      }
      await page.waitForFunction(() => {
        const imgs = [...document.querySelectorAll("main img")];
        return imgs.length > 0 && imgs.every((img) => img.complete && img.naturalWidth > 0 && img.naturalHeight > 0);
      }, null, { timeout: 10000 });
      const metrics = await page.evaluate(() => {
        const main = document.querySelector("main");
        const mainRect = main.getBoundingClientRect();
        const imgs = [...main.querySelectorAll("img")].map((img) => {
          const rect = img.getBoundingClientRect();
          return {
            src: new URL(img.currentSrc || img.src).pathname,
            naturalWidth: img.naturalWidth,
            naturalHeight: img.naturalHeight,
            width: rect.width,
            height: rect.height,
            fitsContainer: rect.width <= mainRect.width + 0.5 && rect.right <= window.innerWidth + 0.5,
          };
        });
        return {
          viewportWidth: window.innerWidth,
          docScrollWidth: document.documentElement.scrollWidth,
          imgs,
        };
      });
      check(
        `/docs/writing/ (${width}px): no horizontal overflow`,
        metrics.docScrollWidth <= metrics.viewportWidth,
        { viewportWidth: metrics.viewportWidth, docScrollWidth: metrics.docScrollWidth },
      );
      const expectedDiagramRatio = width <= 640 ? 320 / 200 : 800 / 400;
      const expectedDiagramSrc = width <= 640 ? "/images/diagram-small.svg" : "/images/diagram-wide.svg";
      const diagram = metrics.imgs.find((img) => img.src === expectedDiagramSrc);
      check(
        `/docs/writing/ (${width}px): responsive diagram fits container and preserves intrinsic aspect ratio`,
        Boolean(diagram) &&
          diagram.fitsContainer &&
          diagram.width > 0 &&
          diagram.height > 0 &&
          Math.abs(diagram.width / diagram.height - expectedDiagramRatio) < 0.02,
        { expectedDiagramSrc, expectedDiagramRatio, diagram },
      );
      const plain = metrics.imgs.find((img) => img.src === "/images/plain.svg");
      check(
        `/docs/writing/ (${width}px): plain image keeps natural size and aspect ratio without upscaling`,
        Boolean(plain) &&
          plain.fitsContainer &&
          plain.width === plain.naturalWidth &&
          plain.height === plain.naturalHeight &&
          Math.abs(plain.width / plain.height - 120 / 80) < 0.02,
        plain,
      );
      check(`/docs/writing/ (${width}px): reflow check raised no error`, errors.length === 0, errors);
    } finally {
      await page.close();
    }
  }

  await browser.close();
  console.log(failed ? `failed: ${failed}` : "passed: 0 NG");
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
