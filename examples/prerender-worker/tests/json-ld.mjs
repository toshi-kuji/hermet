// Structured data (Markup::json_ld; Issue #145) in the pages of this sample, in Chromium against hermet dev:
//  - /about (generated at build time, a whole document): one block in <head>, whose name has what would end a
//    <script> element if it were written as it is
//  - /built (generated at build time, its load marked #[hermet::build_time], in the layout): one block after the content
//  - /on-request (rendered by the Worker, in the layout): two blocks
// In /built and /on-request a paragraph follows the last block, for the check that the page has what follows it
// For each: the blocks are where the template has them and as many as it has, JSON.parse gives the value the page's
// load wrote, the page still has the elements after the block, and the browser reports no error (a refusal by the
// page's Content-Security-Policy is one: the policy is the same with a data block, which is not run).
// Exits with status 1 if a check fails.
//
// Usage, in examples/prerender-worker after hermet build:
//   sh ../../scripts/with-hermet-dev.sh 8798 /on-request default node tests/json-ld.mjs http://127.0.0.1:8798
import { chromium } from "../../../scripts/playwright.mjs";

const base = process.argv[2];
if (!base) { console.error("usage: node tests/json-ld.mjs <base URL>"); process.exit(2); }

let failed = 0;
const check = (name, ok, detail) => { console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`); if (!ok) failed++; };

// An element after the last block, in the same parent: it is not there if a block took the rest of the page with it
// (the layout's <header> comes before <main>, so it would say nothing)
const AFTER = 'script[type="application/ld+json"] ~ p[data-after-data]';

const PAGES = [
  { path: "/about", gate: false, where: ["head"], values: [{ "@context": "https://schema.org", "@type": "AboutPage", name: "About </script><!-- & the sample" }], after: "main h1" },
  { path: "/built", gate: false, where: ["main"], values: [{ "@context": "https://schema.org", "@type": "Article", headline: "Converted at build time" }], after: AFTER },
  {
    path: "/on-request", gate: true, where: ["main", "main"], after: AFTER,
    // serde_json::json! writes the keys of an object in alphabetical order
    values: [
      { "@context": "https://schema.org", "@type": "Article", headline: "In the layout, on request" },
      { "@context": "https://schema.org", "@type": "BreadcrumbList", itemListElement: [{ "@type": "ListItem", name: "Home </script>", position: 1 }] },
    ],
  },
];

(async () => {
  const browser = await chromium.launch();
  for (const want of PAGES) {
    const page = await browser.newPage();
    const errors = [];
    page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
    page.on("pageerror", (e) => errors.push(String(e)));
    const res = await page.goto(base + want.path);
    const headers = res.headers();
    // The Gate marks what it answers with server-timing; a generated page comes from Static Assets, without it
    check(`${want.path} answers 200, ${want.gate ? "rendered by the Worker" : "from Static Assets"}`, res.status() === 200 && !!headers["server-timing"] === want.gate, [res.status(), headers["server-timing"] || "none"]);
    const got = await page.evaluate((after) => {
      const blocks = [...document.querySelectorAll('script[type="application/ld+json"]')];
      const parsed = blocks.map((b) => { try { return JSON.parse(b.textContent); } catch (e) { return String(e); } });
      return { where: blocks.map((b) => b.parentElement.localName), parsed, after: !!document.querySelector(after), body: document.body.innerText };
    }, want.after);
    check(`${want.path} has ${want.values.length} JSON-LD block(s), in <${want.where[0]}>`, JSON.stringify(got.where) === JSON.stringify(want.where), got.where);
    check(`${want.path}: JSON.parse of each block gives the value the page wrote`, JSON.stringify(got.parsed) === JSON.stringify(want.values), got.parsed);
    // A value that ended its element would leave the rest of the JSON as text the page shows, and could take what follows with it
    check(`${want.path}: nothing of a block is shown as text, and the page has what follows it`, got.after && !got.body.includes("schema.org"), got.body.slice(0, 200));
    const policy = headers["content-security-policy"] || "";
    check(`${want.path}: the policy allows scripts by hash only, and the browser reports no error`, /script-src 'sha256-/.test(policy) && !/unsafe-inline/.test(policy) && errors.length === 0, errors.length ? errors : policy.slice(0, 80));
    await page.close();
  }
  await browser.close();
  if (failed) { console.log(`${failed} check(s) failed`); process.exit(1); }
  console.log("All checks passed");
})();
