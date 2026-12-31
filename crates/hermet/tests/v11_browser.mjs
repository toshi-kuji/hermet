// V11: differential test against the browser (plan 10.3).
// Reads the material written by v11_fuzz.rs (pairs of HTML rendered with harmless markers and with dangerous values) with the browser's DOMParser (Chromium by default).
//  - Is the skeleton (elements, attribute names, node types) the same in both? If not, an inserted value changed the HTML structure (a security hole)
//  - Does the dangerous value appear as plain text where the marker was? If not, the output renders wrong (a correctness problem)
//
// In CI, differences in skeleton, value, or comment, and values that disappeared outside nested <form>, fail the run.
//
// Usage: HERMET_V11_OUT=/path/cases.jsonl cargo test -p hermet --test v11_fuzz
//        node crates/hermet/tests/v11_browser.mjs /path/cases.jsonl
import fs from "node:fs";
import * as playwright from "../../../scripts/playwright.mjs";
// HERMET_BROWSER=chromium|webkit|firefox selects the browser (chromium if omitted. V10)
const browserName = process.env.HERMET_BROWSER || "chromium";
if (!["chromium", "webkit", "firefox"].includes(browserName)) { console.error(`HERMET_BROWSER must be chromium, webkit, or firefox: ${browserName}`); process.exit(2); }
const browserType = playwright[browserName];

const file = process.argv[2];
const cases = fs.readFileSync(file, "utf8").trim().split("\n").map((l) => JSON.parse(l));

(async () => {
  const browser = await browserType.launch();
  const page = await browser.newPage();
  await page.setContent("<!doctype html><title>v11</title>");
  const results = [];
  for (let i = 0; i < cases.length; i += 300) {
    const batch = cases.slice(i, i + 300);
    results.push(...(await page.evaluate((batch) => {
      const danger = (m) => `${m}"'<>&</p></title></textarea></script></style><script>alert(1)</script><!--x--><img src=x onerror=alert(1)>&amp;&lt;${m}E`;
      const walk = (root, fn, path = "") => {
        let i = 0;
        for (const n of root.childNodes) {
          const p = `${path}/${i++}`;
          fn(n, p);
          if (n.nodeType === 1 && n.localName === "template" && n.content) walk(n.content, fn, p + "#t");
          walk(n, fn, p);
        }
      };
      const read = (html) => {
        const doc = new DOMParser().parseFromString(html, "text/html");
        const skeleton = [];
        const values = new Map();
        walk(doc, (n, p) => {
          if (n.nodeType === 1) {
            const names = [...n.attributes].map((a) => a.name).sort();
            skeleton.push(`${p} E:${n.namespaceURI === "http://www.w3.org/1999/xhtml" ? "" : n.namespaceURI + ":"}${n.localName}[${names}]`);
            for (const a of n.attributes) values.set(`${p}@${a.name}`, a.value);
          } else if (n.nodeType === 3) {
            skeleton.push(`${p} T`);
            values.set(`${p}#text`, n.data);
          } else if (n.nodeType === 8) {
            skeleton.push(`${p} C`);
            values.set(`${p}#comment`, n.data);
          } else {
            skeleton.push(`${p} N${n.nodeType}`);
          }
        });
        return { skeleton: skeleton.join("\n"), values };
      };
      return batch.map((c) => {
        const b = read(c.benign);
        const d = read(c.danger);
        if (b.skeleton !== d.skeleton) {
          const bl = b.skeleton.split("\n"), dl = d.skeleton.split("\n");
          const at = bl.findIndex((l, i) => l !== dl[i]);
          return { case: c.case, template: c.template, kind: "skeleton", where: [bl[at] ?? null, dl[at] ?? null] };
        }
        for (const [key, bv] of b.values) {
          const expected = bv.replace(/ZQ\d+x\d+Z/g, (m) => danger(m));
          const dv = d.values.get(key);
          if (dv !== expected) return { case: c.case, template: c.template, kind: key.endsWith("#comment") ? "comment" : "value", where: [key, bv.slice(0, 80), (dv ?? "").slice(0, 120)] };
        }
        // Markers that appear nowhere (the inserted value disappeared)
        const seen = [...b.values.values()].join(" ");
        const lost = (c.benign.match(/ZQ\d+x\d+Z/g) || []).filter((m) => !seen.includes(m));
        if (lost.length) return { case: c.case, template: c.template, kind: "lost", where: lost.slice(0, 3) };
        return { case: c.case, kind: "ok" };
      });
    }, batch)));
  }
  const version = browser.version();
  await browser.close();
  const by = {};
  for (const r of results) (by[r.kind] ||= []).push(r);
  console.log(`browser: ${browserName} ${version}\ncases: ${results.length}`);
  for (const [k, list] of Object.entries(by)) console.log(`${k}: ${list.length}`);
  for (const k of ["skeleton", "comment", "value", "lost"]) {
    for (const r of (by[k] || []).slice(0, 6)) console.log(`\n[${k}] case ${r.case}\n  template: ${JSON.stringify(r.template)}\n  ${JSON.stringify(r.where)}`);
  }
  fs.writeFileSync(file.replace(/\.jsonl$/, `.${browserName}.result.json`), JSON.stringify(by, null, 1));
  // Failures: the skeleton changed (a security hole), a value changed, or a value ended up in a comment (correctness),
  // or a value disappeared (except in nested <form>, a known limitation: the browser drops the inner <form> tag)
  const knownLost = (r) => (r.template.match(/<form/g) || []).length >= 2;
  const failures = [...(by.skeleton || []), ...(by.value || []), ...(by.comment || []), ...(by.lost || []).filter((r) => !knownLost(r))];
  console.log(`\nfailures: ${failures.length} (known limitation: values lost in nested <form>: ${(by.lost || []).filter(knownLost).length})`);
  process.exit(failures.length ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
