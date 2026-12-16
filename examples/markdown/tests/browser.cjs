// The pages of the folders of Markdown, in Chromium against hermet dev (Issue #347): what tests/markdown.cjs reads in
// the generated files, as a browser applies it under the policy the pages are served with.
//  - /blog/ (the standard page with a layout.html and a style.css): the <style> of layout.html styles the layout's
//    own elements, the folder's style.css styles the page, and the Client Island whose element the layout holds
//    (src/components/menu.html) runs: its button hides and shows the navigation
//  - /notes/ (Markdown alone): the standard CSS, and no script
//  - /docs/ (a page function of the site's own) and / (not from Markdown): no script, and nothing of the blog's CSS
//  - no page raises an error (a refusal by the policy is one)
// Exits with status 1 if a check fails.
//
// Usage, in examples/markdown after hermet build:
//   sh ../../scripts/with-hermet-dev.sh 8809 / default node tests/browser.cjs http://127.0.0.1:8809
const { chromium } = require("playwright");

const base = process.argv[2];
if (!base) { console.error("usage: node tests/browser.cjs <base URL>"); process.exit(2); }

let failed = 0;
const check = (name, ok, detail) => { console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`); if (!ok) failed++; };

(async () => {
  const browser = await chromium.launch();
  const open = async (url) => {
    const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
    const errors = [];
    page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
    page.on("pageerror", (e) => errors.push(String(e)));
    const res = await page.goto(base + url);
    check(`${url} answers 200`, res.status() === 200, res.status());
    return { page, errors, policy: res.headers()["content-security-policy"] || "" };
  };
  const style = (page, selector, property) => page.evaluate(([s, p]) => { const e = document.querySelector(s); return e ? getComputedStyle(e)[p] : null; }, [selector, property]);

  // The pages of the folder with a layout.html: every one of them
  for (const url of ["/blog/", "/blog/first-post/", "/blog/second-post/"]) {
    const { page, errors, policy } = await open(url);
    // The page is served under its policy: the checks below are of what that policy lets through
    const hashes = (name) => ((policy.split(";").map((d) => d.trim()).find((d) => d.startsWith(name + " ")) || "").match(/'sha256-[^']+'/g) || []).length;
    check(`${url}: it is served with its policy, which allows by hash alone (the JS; the site's CSS and the folder's)`, hashes("script-src") === 1 && hashes("style-src") === 2 && !policy.includes("'unsafe-inline'") && !/(script|style)-src[^;]*'self'/.test(policy), policy);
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
    const got = await page.evaluate(() => ({ scripts: document.scripts.length, menu: customElements.get("x-menu") !== undefined, body: getComputedStyle(document.body).maxWidth }));
    check(`${url}: no script, and nothing of the blog's CSS`, got.scripts === 0 && !got.menu && got.body !== "640px", got);
    check(`${url}: the page raised no error`, errors.length === 0, errors);
    await page.close();
  }

  await browser.close();
  console.log(failed ? `failed: ${failed}` : "passed: 0 NG");
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
