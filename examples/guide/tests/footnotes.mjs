// The footnotes page of the guide sample (content/guide/sample/footnotes.md), in Chromium against hermet dev.
// The page is Markdown converted by fhl and given to the template through hermet::built_html: the render program adds
// the c- prefix to the ids fhl writes and to the links to them, and writes two numeric character references as characters.
// Checks that a reader gets from each number in the text to its note and back:
//  - selecting the number goes to the note (the note is the page's :target)
//  - selecting the arrow after the note goes back to the number
//  - the roles fhl wrote are on the elements, and the page raises no error (a refusal by the policy is one)
//  - the links to headings in Japanese, with an emoji and in Devanagari lead to those headings, inside the page and
//    with the page's path
// Exits with status 1 if a check fails.
//
// Usage, in examples/guide after hermet build:
//   sh ../../scripts/with-hermet-dev.sh 8799 / default node tests/footnotes.mjs http://127.0.0.1:8799
import { chromium } from "../../../scripts/playwright.mjs";

const base = process.argv[2];
if (!base) { console.error("usage: node tests/footnotes.mjs <base URL>"); process.exit(2); }

let failed = 0;
const check = (name, ok, detail) => { console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`); if (!ok) failed++; };
const target = (page) => page.evaluate(() => { const t = document.querySelector(":target"); return t ? { id: t.id, tag: t.localName } : null; });

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage();
  const errors = [];
  page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
  page.on("pageerror", (e) => errors.push(String(e)));
  const res = await page.goto(`${base}/guide/sample/footnotes/`);
  check("the footnotes page answers 200", res.status() === 200, res.status());

  const refs = await page.locator('sup > a[role="doc-noteref"]').count();
  check("the text has 2 footnote numbers (role doc-noteref)", refs === 2, refs);
  check("the notes are in one section (role doc-endnotes)", (await page.locator('div.footnotes[role="doc-endnotes"]').count()) === 1);

  for (let n = 1; n <= refs; n++) {
    await page.locator(`#c-fnref\\:${n} > a`).click();
    const note = await target(page);
    check(`number ${n}: selecting it goes to its note`, note !== null && note.id === `c-fn:${n}` && note.tag === "li" && new URL(page.url()).hash === `#c-fn:${n}`, { note, url: page.url() });
    const back = page.locator(`#c-fn\\:${n} a[role="doc-backlink"]`);
    check(`note ${n}: the link back is the arrow, kept as text`, (await back.textContent()) === "↩︎", await back.textContent());
    await back.click();
    const ref = await target(page);
    check(`note ${n}: selecting the arrow goes back to the number`, ref !== null && ref.id === `c-fnref:${n}` && ref.tag === "sup" && new URL(page.url()).hash === `#c-fnref:${n}`, { ref, url: page.url() });
  }
  // Headings in other scripts: each link leads to its heading, written as the id itself (a link inside the page) and
  // percent-encoded after the page's path (the form a link from another page has). hermet::rewrite_content_anchors
  // wrote both forms
  const headings = ["c-日本語の見出し", "c-call-us-\ufe0f", "c-हिन्दी-शीर्षक"];
  const links = await page.locator("main a").evaluateAll((all) => all.map((a) => a.getAttribute("href")));
  for (const id of headings) {
    const forms = [["inside the page", `#${id}`], ["with the page's path", `/guide/sample/footnotes/#${encodeURIComponent(id)}`]];
    for (const [form, href] of forms) {
      const n = links.filter((l) => l === href).length;
      check(`heading ${JSON.stringify(id)}: one link ${form} is written ${href}`, n === 1, { n, links: links.filter((l) => l.includes("#c-") && !l.includes("fn")) });
      if (n !== 1) continue;
      await page.goto(`${base}/guide/sample/footnotes/`);
      await page.locator(`a[href="${href}"]`).click();
      const at = await target(page);
      check(`heading ${JSON.stringify(id)}: selecting the link ${form} goes to the heading`, at !== null && at.id === id && at.tag === "h3", { at, url: page.url() });
    }
  }
  check("the page raised no error", errors.length === 0, errors);
  await browser.close();
  console.log(failed ? `failed: ${failed}` : "passed: 0 NG");
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
