// Checks a large statute (the Civil Code: 1,173 articles, 192 TOC entries, 5 levels of part, chapter, section, subsection, division) in the law sample (ToDo law-big).
//  1. The Civil Code appears in the list. The contents have 5 levels, each indented deeper (depth counts from the statute's top level).
//     The contents of the Constitution (chapters only) stay at 11 rows of depth 0
//  2. Forms not in the constitution: branch numbers (3_2 → article 3-2), deleted ranges (38:84), columns (Column, article 252), subitems (i and ro of article 465_6),
//     ruby (in the caption of article 30; base text only). Previous and next articles link across branch numbers and deleted ranges
//  3. 404 for an article that does not exist. The sitemap contains every article (Constitution 103, Civil Code 1,173)
//  4. Size and time: size of the contents and the sitemap, Shared Renderer render time (hermet-shared-renderer in Server-Timing), the second request from the Shared Renderer cache
//  5. No CSP violations and no console errors
//
// Usage: node tests/law-big.mjs [http://127.0.0.1:8789]
//   Load the Civil Code into D1 first (the statute data section of the README)
import { execFileSync } from "node:child_process";
import * as playwright from "../../../scripts/playwright.mjs";
const browserName = process.env.HERMET_BROWSER || "chromium";
const base = (process.argv[2] || "http://127.0.0.1:8789").replace(/\/$/, "");
const local = base.startsWith("http://127.0.0.1");

function head(path) {
  const out = execFileSync("curl", ["-sS", "--max-time", "60", "-o", "/dev/null", "-D", "-", "-w", "##size=%{size_download} time=%{time_total}\n", base + path], { encoding: "utf8", maxBuffer: 1 << 26 });
  const h = out.split(/\r?\n\r?\n/).filter((b) => /^HTTP\/\S+ \d/.test(b) && !/Connection established/i.test(b)).pop() || "";
  const get = (n) => (h.match(new RegExp(`^${n}:\\s*(.*)$`, "mi")) || [])[1]?.trim();
  const m = /##size=(\d+) time=([\d.]+)/.exec(out);
  const sharedRenderer = /hermet-shared-renderer;dur=(\d+)/.exec(get("server-timing") || "");
  return { status: Number((h.match(/^HTTP\/\S+ (\d+)/) || [])[1]), size: Number(m[1]), ms: Math.round(Number(m[2]) * 1000), sharedRendererMs: sharedRenderer ? Number(sharedRenderer[1]) : null, cache: get("x-hermet-shared-renderer-cache") || "-" };
}

(async () => {
  const results = [];
  const check = (label, ok, detail) => { results.push(ok); console.log(`${ok ? "OK  " : "NG  "} ${label}${detail ? "  " + JSON.stringify(detail) : ""}`); };
  const proxy = !local && process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY } : undefined;
  const browser = await playwright[browserName].launch(proxy ? { proxy } : {});
  const context = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {});
  const page = await context.newPage();
  const errors = [];
  page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.addInitScript(() => { window.__violations = []; document.addEventListener("securitypolicyviolation", (e) => window.__violations.push(e.effectiveDirective)); });

  // 1
  await page.goto(base + "/laws");
  check("the list shows the Civil Code and the Constitution", (await page.locator('a[href="/law/minpo"]').count()) === 1 && (await page.locator('a[href="/law/kenpo"]').count()) === 1);
  await page.goto(base + "/law/minpo");
  const toc = await page.evaluate(() => [...document.querySelectorAll("[class^='toc'] li")].map((li) => ({ d: li.dataset.depth, pad: parseFloat(getComputedStyle(li).paddingLeft), t: li.textContent.trim() })));
  const byDepth = [0, 1, 2, 3, 4].map((d) => toc.find((r) => r.d === String(d)));
  check("contents of the Civil Code: 192 rows, with depths 0 to 4 (part, chapter, section, subsection, division) all present", toc.length === 192 && byDepth.every(Boolean), { rows: toc.length, first: byDepth.map((r) => r && r.t.slice(0, 8)) });
  check("each level is indented deeper (chapters to the right of parts)", byDepth.every((r, i) => i === 0 || r.pad > byDepth[i - 1].pad), { pad: byDepth.map((r) => r && r.pad) });
  check("parts start at Part 1 and chapters at Chapter 1", byDepth[0].t.startsWith("第一編") && byDepth[1].t.startsWith("第一章"), { top: byDepth[0].t, ch: byDepth[1].t });
  await page.goto(base + "/law/kenpo");
  const kenpo = await page.evaluate(() => [...document.querySelectorAll("[class^='toc'] li")].map((li) => li.dataset.depth));
  check("the contents of the Constitution stay at 11 rows of depth 0", kenpo.length === 11 && kenpo.every((d) => d === "0"), { kenpo });

  // 2
  // In the text, collapse only half-width whitespace (\s also matches the full-width space U+3000, which would erase the column separators)
  const article = async (num) => {
    await page.goto(`${base}/law/minpo/${num}`);
    return page.evaluate(() => ({ h1: document.querySelector("h1")?.textContent.trim(), main: document.querySelector("main")?.textContent.replace(/[ \t\r\n]+/g, " "), nav: [...document.querySelectorAll("main a")].map((a) => a.getAttribute("href")).filter((h) => /\/law\/minpo\//.test(h)) }));
  };
  const a3 = await article("3_2");
  check("branch number: 3_2 is article 3-2; previous is article 3, next is article 4", a3.h1.startsWith("第三条の二") && a3.nav.includes("/law/minpo/3") && a3.nav.includes("/law/minpo/4"), { h1: a3.h1, nav: a3.nav });
  const del = await article("38:84");
  check("deleted range: 38:84 is articles 38 to 84, marked deleted; previous is article 37, next is article 85", del.h1.startsWith("第三十八条から第八十四条まで") && del.main.includes("削除") && del.nav.includes("/law/minpo/37") && del.nav.includes("/law/minpo/85"), { h1: del.h1, nav: del.nav });
  const col = await article("252");
  check("columns: the columns of article 252 are separated by a full-width space", col.main.includes("山林の賃借権等　十年"), {});
  const sub = await article("465_6");
  check("subitems: article 465_6 shows subitems i and ro (Subitem1)", /イ\s*保証契約/.test(sub.main) && /ロ\s*根保証契約/.test(sub.main), {});
  const ruby = await article("30");
  check("ruby: the caption of article 30 shows the base text only (the reading is not shown)", ruby.main.includes("失踪の宣告") && !ruby.main.includes("踪そう"), {});
  const last = await article("1050");
  check("last article (1050): only a link to the previous article 1049, no next", last.h1.startsWith("第千五十条") && JSON.stringify(last.nav.filter((h) => !h.startsWith("/login"))) === JSON.stringify(["/law/minpo/1049"]), { h1: last.h1, nav: last.nav });

  // 3
  check("404 for an article that does not exist", head("/law/minpo/9999").status === 404);
  const sm = execFileSync("curl", ["-sS", "--max-time", "60", base + "/sitemap.xml"], { encoding: "utf8", maxBuffer: 1 << 26 });
  const urls = (sm.match(/<url>/g) || []).length;
  check("sitemap: 1,279 entries: /laws, 2 statutes, 1,276 articles (103 + 1,173). Branch numbers and deleted ranges are included", urls === 1279 && sm.includes("/law/minpo/3_2<") && sm.includes("/law/minpo/38:84<"), { urls });

  // 4 (measurement only; not part of pass/fail)
  const sizes = {};
  for (const p of ["/law/minpo", "/law/kenpo", "/law/minpo/465_6", "/sitemap.xml"]) { const a = head(p), b = head(p); sizes[p] = { first: a, second: b }; }
  console.log("Size and time (bytes, milliseconds; sharedRendererMs is the Shared Renderer render, cache is the Shared Renderer cache)");
  for (const [p, v] of Object.entries(sizes)) console.log(`  ${p.padEnd(18)} ${String(v.first.size).padStart(7)}B  1st ${v.first.ms} ms (Shared Renderer ${v.first.sharedRendererMs ?? "-"} ms, ${v.first.cache})  2nd ${v.second.ms} ms (Shared Renderer ${v.second.sharedRendererMs ?? "-"} ms, ${v.second.cache})`);

  // 5
  const violations = await page.evaluate(() => window.__violations);
  check("no CSP violations and no console errors", violations.length === 0 && errors.length === 0, { violations, errors: errors.slice(0, 3) });
  await browser.close();
  console.log(`url: ${base}  browser: ${browserName}`);
  process.exit(results.every(Boolean) ? 0 : 1);
})().catch((e) => { console.error(String(e.message || e).split("\n")[0]); process.exit(2); });
