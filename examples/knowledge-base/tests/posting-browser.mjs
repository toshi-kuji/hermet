// The posting form in Chromium, on the sample served by hermet dev with local storage (run it with
// `sh tests/local.sh`; not for the public demo: it saves a post). Needs Playwright.
// Usage: node tests/posting-browser.mjs [base URL] [folder for screenshots]
// It logs in as a new writer and saves one post. Then, as the editor (KB_EDITOR, set by tests/local.sh), it rejects one.
// The sequence, once with JS off and once with JS on: a title of spaces with a 3,000-character body -> the form's own
// answer (422) is the posting page again, with the body and the reason -> the title fixed -> the post is saved.
// Then on /review: a post rejected with its confirmation ticked -> the browser's Back button -> no other post is ticked.
import { chromium } from "../../../scripts/playwright.mjs";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
const B = (process.argv[2] || "http://127.0.0.1:8790").replace(/\/$/, "");
const out = process.argv[3] || fs.mkdtempSync(path.join(os.tmpdir(), "kb-posting-"));
(async () => {
  const browser = await chromium.launch();
  let ng = 0;
  const check = (name, ok, extra = "") => { if (!ok) ng++; console.log(`${ok ? "OK  " : "NG  "} ${name}${extra ? " | " + extra : ""}`); };
  const body = ("本文です。Body text.\n".repeat(200)).slice(0, 3000);
  for (const js of [false, true]) {
    const label = js ? "JS on" : "JS off";
    const page = await (await browser.newContext({ viewport: { width: 390, height: 900 }, javaScriptEnabled: js })).newPage();
    const errors = [];
    // A 422 for the document is logged by Chromium as a failed resource: that is the answer being checked, not an error
    page.on("console", (m) => { if (m.type() === "error" && !m.text().includes("status of 422")) errors.push(m.text() + " " + m.location().url); });
    page.on("pageerror", (e) => errors.push(String(e)));
    await page.goto(B + "/login?next=/posts/new");
    await page.fill("#login-name", js ? "mika" : "mika-nojs");
    // The login page's return to ?next= is a Client Island: with JS off the login goes to the list, so open the page after it
    await Promise.all([page.waitForURL(js ? B + "/posts/new" : B + "/"), page.click(".login button")]);
    if (!js) await page.goto(B + "/posts/new");
    await page.fill("#post-title", "   ");
    await page.fill("#post-summary", "A summary.");
    await page.fill("#post-body", body);
    const [res] = await Promise.all([page.waitForResponse((r) => r.request().method() === "POST"), page.click(".post-form button")]);
    await page.waitForSelector(".notice");
    const s = await page.evaluate(() => ({
      body: document.querySelector("#post-body").value, title: document.querySelector("#post-title").value,
      invalid: document.querySelector("#post-title").getAttribute("aria-invalid"),
      described: document.getElementById(document.querySelector("#post-title").getAttribute("aria-describedby"))?.textContent || "",
      notice: document.querySelector(".notice")?.textContent || "",
      h1: document.querySelector("h1")?.textContent || "",
    }));
    check(`${label}: a title of spaces is answered with the posting page itself (422, the address stays /posts/new)`, res.status() === 422 && page.url() === B + "/posts/new" && s.h1 === "New post", `${res.status()} ${page.url()}`);
    check(`${label}: the form has the whole body and the title as sent, and the reason is tied to the title`,
      s.body.trim() === body.trim() && s.title === "   " && s.invalid === "true" && s.described.includes("spaces alone") && s.notice.includes("Not saved yet"), JSON.stringify({ chars: s.body.length, described: s.described }));
    if (js) {
      // The layout's Server Island runs on this page too: the header shows who is logged in
      await page.waitForSelector('[data-island="header"][data-filled]');
      check("JS on: the header Island of the 422 page shows the name", (await page.textContent('[data-island="header"]')).includes("mika"));
    }
    await page.screenshot({ path: `${out}/refused-390-${js ? "js" : "nojs"}.png` });
    await page.fill("#post-title", js ? "Notes from the browser" : "Notes from the browser, JS off");
    await Promise.all([page.waitForURL(B + "/posts/saved"), page.click(".post-form button")]);
    check(`${label}: with the title fixed, the saved page`, (await page.textContent("h1")) === "Sent for review");
    check(`${label}: no JS errors (CSP, Trusted Types)`, errors.length === 0, errors.join(" / "));
  }
  // Chromium restores a checkbox by its place in the list, so after Back the tick could move to the next post
  {
    const page = await (await browser.newContext()).newPage();
    await page.goto(B + "/login");
    await page.fill("#login-name", process.env.KB_EDITOR || "local-editor");
    await Promise.all([page.waitForURL(B + "/"), page.click(".login button")]);
    const ids = async () => {
      await page.waitForSelector(".reject-form");
      return page.locator('.reject-form input[name="id"]').evaluateAll((inputs) => inputs.map((i) => i.value));
    };
    await page.goto(B + "/review");
    const before = await ids();
    await page.locator(".reject-confirm").first().click();
    await Promise.all([page.waitForNavigation(), page.locator(".reject").first().click()]);
    const after = await ids();
    await page.goBack();
    const back = await ids();
    // The browser restores the form after the page has loaded
    await page.waitForTimeout(500);
    const ticked = await page.locator('.reject-form input[name="confirm"]:checked').count();
    check("review: a confirmed rejection deletes that post, and after Back no other post is confirmed",
      before.length > 1 && !after.includes(before[0]) && after.includes(before[1]) && back[0] === before[1] && ticked === 0,
      JSON.stringify({ rejected: before[0], next: before[1], firstAfterBack: back[0], ticked }));
  }
  console.log("screenshots:", out);
  await browser.close();
  process.exit(ng ? 1 : 0);
})();
