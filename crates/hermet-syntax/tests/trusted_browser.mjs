// Differential test of the trusted-HTML check (D29) against browsers.
// Loads the HTML that passed the check with the browser's DOMParser (Chromium by default) and checks that
//  - the element skeleton the check expects (depth, tag, attribute names) matches the one the browser builds (nothing is rearranged)
//  - every link resolves to https after the browser parses it (a same-site path becomes https://site.test)
//  - a link written as #c-… stays on the page and names that id, and where the id is in the HTML, it is the element the
//    browser goes to (Issue #128: an id may hold letters of any script and : . _; Issue #217: an emoji, a combining mark, other punctuation)
//  - every image is loaded from the same site
// Exits with status 1 if there is any difference.
//
// Usage: HERMET_TRUSTED_OUT=/path/trusted.jsonl cargo test -p hermet-syntax --test trusted_fuzz
//        node crates/hermet-syntax/tests/trusted_browser.mjs /path/trusted.jsonl
import fs from "node:fs";
import * as playwright from "../../../scripts/playwright.mjs";
// Choose the browser with HERMET_BROWSER=chromium|webkit|firefox (default chromium. V10)
const browserName = process.env.HERMET_BROWSER || "chromium";
if (!["chromium", "webkit", "firefox"].includes(browserName)) { console.error(`HERMET_BROWSER must be chromium, webkit, or firefox: ${browserName}`); process.exit(2); }
const browserType = playwright[browserName];

const cases = fs.readFileSync(process.argv[2], "utf8").trim().split("\n").filter(Boolean).map((l) => JSON.parse(l));

(async () => {
  const browser = await browserType.launch();
  const page = await browser.newPage();
  await page.setContent("<!doctype html><title>trusted</title>");
  const results = await page.evaluate((cases) => cases.map((c) => {
    const doc = new DOMParser().parseFromString(`<!doctype html><base href="https://site.test/page"><body><div id="root">${c.html}</div>`, "text/html");
    const root = doc.getElementById("root");
    const sk = [];
    const walk = (el, depth) => {
      for (const n of el.children) {
        sk.push(`${depth}:${n.localName}[${[...n.attributes].map((a) => a.name).sort()}]`);
        walk(n, depth + 1);
      }
    };
    walk(root, 0);
    // Check that nothing leaked outside root (no elements after root)
    const leaked = root.nextElementSibling !== null || doc.body.children.length !== 1;
    // Links must be https. And if the value after the browser decodes character references (getAttribute) does not start with https://,
    // it must point to the same site (site.test), not turn into another site like //evil.example
    const badLinks = [...root.querySelectorAll("a[href]")]
      .map((a) => ({ raw: a.getAttribute("href"), url: new URL(a.href) }))
      .filter(({ raw, url }) => url.protocol !== "https:" || (!raw.startsWith("https://") && url.host !== "site.test"))
      .map(({ raw, url }) => `${raw} -> ${url.href}`);
    // A link to a place on the page: the browser stays on the page, and the fragment it goes to is the id as written.
    // Where an element has that id, it is the one found (the first, as for any id written twice)
    const badFragments = [...root.querySelectorAll("a[href]")]
      .map((a) => ({ raw: a.getAttribute("href"), a }))
      .filter(({ raw }) => raw.startsWith("#"))
      .filter(({ raw, a }) => {
        const id = raw.slice(1);
        const first = [...root.querySelectorAll("[id]")].find((e) => e.getAttribute("id") === id);
        return a.href.split("#")[0] !== "https://site.test/page" || decodeURIComponent(a.hash) !== raw || (first && doc.getElementById(id) !== first);
      })
      .map(({ raw, a }) => `${raw} -> ${a.href}`);
    const badImages = [...root.querySelectorAll("img")]
      .map((img) => ({ raw: img.getAttribute("src"), url: new URL(img.src) }))
      .filter(({ raw, url }) => url.origin !== "https://site.test" || !raw.startsWith("/"))
      .map(({ raw, url }) => `${raw} -> ${url.href}`);
    const same = sk.join("|") === c.skeleton.join("|");
    const ok = same && !leaked && badLinks.length === 0 && badFragments.length === 0 && badImages.length === 0;
    return { case: c.case, html: c.html, ok, same, leaked, badLinks, badFragments, badImages, browser: sk, checker: c.skeleton };
  }), cases);
  // Going to a link in a real page (not DOMParser): the element with that id becomes the target
  const ids = ["c-見出し-2", "c-fn:1", "c-fnref:1", "c-Section_2.1", "c-1721-ストレージが2種類あった理由", "c-제목", "c-заголовок", "c-عنوان", "c-x1",
    // Headings as people write them (Issue #217): an emoji with its variation selector, an emoji sequence joined with
    // U+200D, a combining voiced sound mark, Devanagari with a virama, a combining accent, other punctuation
    "c-お問い合わせ-☎\uFE0F", "c-家族-👨\u200D👩\u200D👧", "c-か\u3099いと\u3099", "c-हिन्दी-शीर्षक", "c-cafe\u0301", "c-1.2(a)/b?c=d"];
  const notReached = [];
  for (const id of ids) {
    await page.setContent(`<!doctype html><title>t</title><p><a href="#${id}">go</a></p><p id="c-other">x</p><h2 id="${id}">h</h2>`);
    await page.click("a");
    const target = await page.evaluate(() => document.querySelector(":target")?.getAttribute("id") ?? null);
    if (target !== id) notReached.push(`${id} -> ${target}`);
  }
  const version = browser.version();
  await browser.close();
  const bad = results.filter((r) => !r.ok);
  console.log(`browser: ${browserName} ${version}\ncases: ${results.length}, differences: ${bad.length}\nlinks followed to an id: ${ids.length}, not reached: ${notReached.length}`);
  for (const n of notReached) console.log(n);
  for (const r of bad.slice(0, 8)) console.log(JSON.stringify(r));
  process.exit(bad.length || notReached.length ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
