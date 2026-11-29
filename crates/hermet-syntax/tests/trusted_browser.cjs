// Differential test of the trusted-HTML check (D29) against browsers.
// Loads the HTML that passed the check with the browser's DOMParser (Chromium by default) and checks that
//  - the element skeleton the check expects (depth, tag, attribute names) matches the one the browser builds (nothing is rearranged)
//  - every link resolves to https after the browser parses it (a same-site path becomes https://site.test)
// Exits with status 1 if there is any difference.
//
// Usage: HERMET_TRUSTED_OUT=/path/trusted.jsonl cargo test -p hermet-syntax --test trusted_fuzz
//        node crates/hermet-syntax/tests/trusted_browser.cjs /path/trusted.jsonl
const fs = require("fs");
// Choose the browser with HERMET_BROWSER=chromium|webkit|firefox (default chromium. V10)
const browserName = process.env.HERMET_BROWSER || "chromium";
if (!["chromium", "webkit", "firefox"].includes(browserName)) { console.error(`HERMET_BROWSER must be chromium, webkit, or firefox: ${browserName}`); process.exit(2); }
const browserType = require("playwright")[browserName];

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
    const same = sk.join("|") === c.skeleton.join("|");
    return { case: c.case, html: c.html, ok: same && !leaked && badLinks.length === 0, same, leaked, badLinks, browser: sk, checker: c.skeleton };
  }), cases);
  const version = browser.version();
  await browser.close();
  const bad = results.filter((r) => !r.ok);
  console.log(`browser: ${browserName} ${version}\ncases: ${results.length}, differences: ${bad.length}`);
  for (const r of bad.slice(0, 8)) console.log(JSON.stringify(r));
  process.exit(bad.length ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
