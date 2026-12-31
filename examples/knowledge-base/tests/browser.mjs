// Chromium checks of the knowledge base on a deployed Worker (stage 1). Needs Playwright.
// Usage: node tests/browser.mjs [base URL] [folder for the screenshots and the downloaded CSV]
// It logs in as alice (a session in the Worker's KV); it writes nothing else.
//  1. With JS: the search form appears; a search shows the matches and hides the full list, keeps the words in ?q=, and a
//     reload shows them again; typed markup stays text; a search that fails (the API made to fail) leaves no earlier
//     results, only the full list; an empty search brings the full list back
//  2. Logged in as alice: "My posts (CSV)" in the header downloads my-posts.csv with her rows only
//  2b. A tag's page: with ?sort=oldest the Island replaces the listing, Next keeps the order, and without a query the
//      Shared Renderer's listing stays
//  3. No JS errors (the CSP and Trusted Types allow the Islands); with JS off, no search form on screen and the full list
import { chromium } from "../../../scripts/playwright.mjs";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
const B = (process.argv[2] || "https://hermet-knowledge-base.zushi323.workers.dev").replace(/\/$/, "");
const out = process.argv[3] || fs.mkdtempSync(path.join(os.tmpdir(), "kb-"));
(async () => {
  const browser = await chromium.launch();
  const ctx = await browser.newContext({ viewport: { width: 390, height: 900 }, acceptDownloads: true });
  const page = await ctx.newPage();
  const errors = [];
  // The one request the test aborts on purpose (the failed search) logs "Failed to load resource: net::ERR_FAILED" with its
  // URL: only that message, for that URL, is not an error of the site. Any other failed load still counts
  const ABORTED = B + "/api/search?q=forms";
  page.on("console", (m) => {
    if (m.type() !== "error") return;
    if (m.text().includes("net::ERR_FAILED") && m.location().url === ABORTED) return;
    errors.push(m.text() + " " + m.location().url);
  });
  page.on("pageerror", (e) => errors.push(String(e)));
  const apiCalls = [];
  page.on("request", (r) => { if (r.url().includes("/api/search")) apiCalls.push(r.url()); });
  let ng = 0;
  const check = (name, ok, extra = "") => { if (!ok) ng++; console.log(`${ok ? "OK  " : "NG  "} ${name}${extra ? " | " + extra : ""}`); };
  const state = () => page.evaluate(() => ({
    formShown: !!document.querySelector(".search-form").offsetParent,
    allShown: !!document.querySelector("[data-all]").offsetParent,
    results: [...document.querySelectorAll("[data-results] li")].map((li) => [li.querySelector("a").textContent, li.querySelector("a").getAttribute("href")]),
    status: document.querySelector("[data-status]").textContent,
    url: location.search,
  }));
  await page.goto(B + "/");
  let s = await state();
  check("JS on: the search form is shown, the full list too", s.formShown && s.allShown && s.results.length === 0, JSON.stringify(s));
  await page.fill("#search-q", "cache purge");
  await page.press("#search-q", "Enter");
  await page.waitForFunction(() => document.querySelector("[data-status]").textContent.includes("match"));
  s = await state();
  check("search 'cache purge': 2 results, full list hidden, ?q= kept", s.results.length === 2 && !s.allShown && s.url === "?q=cache%20purge" && s.results[0][1] === "/articles/purging-by-tag", JSON.stringify(s));
  await page.screenshot({ path: out + "/search-390.png", fullPage: true });
  await page.reload();
  await page.waitForFunction(() => document.querySelector("[data-status]").textContent.includes("match"));
  s = await state();
  check("reload with ?q=: the same results again", s.results.length === 2, JSON.stringify(s.results.map((r) => r[1])));
  await page.fill("#search-q", "<img src=x onerror=alert(1)>");
  await page.press("#search-q", "Enter");
  await page.waitForFunction(() => document.querySelector("[data-status]").textContent.includes("No articles"));
  s = await state();
  check("markup typed in the search is shown as text, no match", s.results.length === 0 && s.allShown === false && s.status.includes("<img"), s.status);
  // A search that fails after one that succeeded: nothing of the first stays, the full list is back, ?q= is the new words
  await page.fill("#search-q", "cache purge");
  await page.press("#search-q", "Enter");
  await page.waitForFunction(() => document.querySelectorAll("[data-results] li").length === 2);
  await page.route(ABORTED, (route) => route.abort());
  await page.fill("#search-q", "forms");
  await page.press("#search-q", "Enter");
  await page.waitForFunction(() => document.querySelector("[data-status]").textContent.includes("not available"));
  s = await state();
  check("a failed search after a good one: no old results, the full list, ?q= the new words", s.results.length === 0 && s.allShown && s.url === "?q=forms", JSON.stringify(s));
  await page.unroute(ABORTED);
  await page.fill("#search-q", "");
  await page.press("#search-q", "Enter");
  await page.waitForTimeout(300);
  s = await state();
  check("empty search: back to the full list, ?q= removed", s.allShown && s.results.length === 0 && s.url === "", JSON.stringify(s));
  // Login as alice, then download the CSV from the header link
  await page.goto(B + "/login?next=/");
  const loginHint = await page.evaluate(() => {
    const input = document.querySelector("#login-name");
    const hint = document.querySelector("#login-name-hint");
    return {
      describedBy: input?.getAttribute("aria-describedby"),
      title: input?.getAttribute("title") || "",
      invalid: input?.getAttribute("aria-invalid"),
      hintVisible: Boolean(hint && hint.offsetParent !== null),
      hintText: hint?.textContent?.trim() || "",
      hasError: Boolean(document.querySelector("#login-name-error")),
    };
  });
  check("login page: #login-name exposes aria-describedby, title, and visible #login-name-hint",
    loginHint.describedBy === "login-name-hint" && loginHint.title.includes("ASCII") && loginHint.invalid === "false"
      && loginHint.hintVisible && loginHint.hintText.includes("1 to 32 ASCII") && !loginHint.hasError,
    JSON.stringify(loginHint));
  for (const bad of ["alice smith", "太郎"]) {
    const res = await ctx.request.post(B + "/login", {
      headers: { origin: B },
      form: { name: bad, next: "/tags/cache" },
      maxRedirects: 0,
    });
    const body = await res.text();
    check(`POST /login invalid name (${bad}): 422 with format guidance, preserved next, and no session cookie`,
      res.status() === 422 && !res.headers()["set-cookie"] && body.includes('aria-invalid="true"')
        && body.includes('aria-describedby="login-name-error login-name-hint"') && body.includes('id="login-name-error"')
        && body.includes("1 to 32 ASCII") && body.includes('name="next" value="/tags/cache"'),
      `${res.status()}`);
  }
  await page.fill("#login-name", "alice");
  await Promise.all([page.waitForURL(B + "/"), page.click(".login button")]);
  await page.waitForSelector(".account a[href='/my/posts.csv']");
  const [dl] = await Promise.all([page.waitForEvent("download"), page.click(".account a[href='/my/posts.csv']")]);
  const file = out + "/" + dl.suggestedFilename();
  await dl.saveAs(file);
  const text = fs.readFileSync(file, "utf8");
  check("CSV downloaded from the header link as my-posts.csv, alice's 4 posts", dl.suggestedFilename() === "my-posts.csv" && text.split("\r\n").filter(Boolean).length === 5 && !text.includes("bob"), text.split("\r\n")[1]);
  await page.screenshot({ path: out + "/logged-in-390.png" });
  await page.goto(B + "/articles/downloads-for-one-user");
  await page.screenshot({ path: out + "/article-390.png", fullPage: true });
  console.log("search API calls:", apiCalls.length);
  // A tag's page with a query: the Island replaces the default listing; the pager's links carry the query
  const first = () => page.evaluate(() => [...document.querySelectorAll('[data-island="articles"] .row-title')].map((a) => a.textContent));
  await page.goto(B + "/tags/cache?sort=oldest");
  await page.waitForSelector('[data-island="articles"][data-filled]');
  check("/tags/cache?sort=oldest: the listing is replaced by the oldest two", JSON.stringify(await first()) === JSON.stringify(["Shared HTML and Islands", "Caching until the next deploy"]), JSON.stringify(await first()));
  await Promise.all([page.waitForURL(B + "/tags/cache?sort=oldest&page=2"), page.click('.pager a:has-text("Next")')]);
  await page.waitForSelector('[data-island="articles"][data-filled]');
  check("Next keeps the order: ?sort=oldest&page=2 shows the third", JSON.stringify(await first()) === JSON.stringify(["Purging cached pages by tag"]), JSON.stringify(await first()));
  await page.goto(B + "/tags/cache");
  await page.waitForSelector('[data-island="header"][data-filled]');
  const kept = await page.evaluate(() => !document.querySelector('[data-island="articles"]').hasAttribute("data-filled"));
  check("/tags/cache without a query: the listing is the Shared Renderer's, not replaced", kept && JSON.stringify(await first()) === JSON.stringify(["Purging cached pages by tag", "Caching until the next deploy"]), JSON.stringify(await first()));
  // After everything done in this context (the search, the login, the article and the tag pages)
  check("no JS errors (CSP, Trusted Types)", errors.length === 0, errors.join(" / "));
  // JS off: the search form is not on screen, the full list is
  const off = await (await browser.newContext({ javaScriptEnabled: false, viewport: { width: 390, height: 800 } })).newPage();
  await off.goto(B + "/");
  const o = await off.evaluate(() => ({ form: !!document.querySelector(".search-form").offsetParent, rows: [...document.querySelectorAll("[data-all] li")].filter((li) => li.offsetParent).length }));
  check("JS off: no search form on screen, the full list of 7", !o.form && o.rows === 7, JSON.stringify(o));
  await off.goto(B + "/tags/cache?sort=oldest");
  const offTag = await off.evaluate(() => [...document.querySelectorAll('[data-island="articles"] .row-title')].filter((a) => a.offsetParent).map((a) => a.textContent));
  check("JS off, /tags/cache?sort=oldest: the default listing is there (the Island's view needs Hermet's JS)", offTag.length === 2 && offTag[0] === "Purging cached pages by tag", JSON.stringify(offTag));
  await browser.close();
  process.exit(ng ? 1 : 0);
})();
