// The footnotes page of the guide sample (content/guide/sample/footnotes.md), in Chromium against hermet dev.
// The page is Markdown converted by fhl and given to the template through hermet::built_html: the render program adds
// the c- prefix to the ids fhl writes and to the links to them, and writes two numeric character references as characters.
// Checks that a reader gets from each number in the text to its note and back:
//  - selecting the number goes to the note (the note is the page's :target)
//  - selecting the arrow after the note goes back to the number
//  - the roles fhl wrote are on the elements, and the page raises no error (a refusal by the policy is one)
// Exits with status 1 if a check fails.
//
// Usage, in examples/guide after hermet build:
//   sh ../../scripts/with-hermet-dev.sh 8799 / default node tests/footnotes.cjs http://127.0.0.1:8799
const { chromium } = require("playwright");

const base = process.argv[2];
if (!base) { console.error("usage: node tests/footnotes.cjs <base URL>"); process.exit(2); }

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
  check("the page raised no error", errors.length === 0, errors);
  await browser.close();
  console.log(failed ? `failed: ${failed}` : "passed: 0 NG");
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
