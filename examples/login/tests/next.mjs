// The page to go back to (`next`), carried through the login pages by a browser. Needs Playwright.
// Usage (in examples/login, with hermet dev --mode local running, after tests/local.mjs or on its own):
//   node tests/next.mjs http://127.0.0.1:8801
//
// tests/local.mjs posts `next` itself. Here the browser does what a visitor does:
//  1. A guest opens a members-only page with a query and is sent to the login page, with that page in ?next=
//  2. The login page's form has it in its hidden field
//  3. Something that is not an address: the page shown again (422, no query in its URL) still has it
//  4. An address, then the code from the email: the browser is back on the page the guest asked for, logged in
import fs from "node:fs";
import path from "node:path";
import { chromium } from "../../../scripts/playwright.mjs";

const base = (process.argv[2] || "http://127.0.0.1:8801").replace(/\/$/, "");
const MAIL = path.join(import.meta.dirname, "..", ".hermet", "dev", "local", "mail", "MAIL");
const ADDRESS = "nell@example.com";
let ng = 0;
function check(name, ok, extra) {
  if (!ok) ng += 1;
  console.log((ok ? "OK  " : "NG  ") + name + (extra ? " | " + extra : ""));
}
function codeTo(address) {
  const mails = fs
    .readdirSync(MAIL)
    .filter((f) => f.endsWith(".json"))
    .map((f) => ({ at: fs.statSync(path.join(MAIL, f)).mtimeMs, mail: JSON.parse(fs.readFileSync(path.join(MAIL, f), "utf8")) }))
    .filter((m) => JSON.stringify(m.mail.to) === JSON.stringify([{ email: address }]))
    .sort((a, b) => a.at - b.at);
  const found = mails.length ? mails[mails.length - 1].mail.text.match(/^\d{6}$/m) : null;
  return found ? found[0] : null;
}

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  // The 422 of step 3 is an answer this test asks for; the browser reports it as a failed resource
  page.on("console", (m) => m.type() === "error" && !/status of 422/.test(m.text()) && errors.push(m.text()));

  const wanted = "/account?from=mail";
  await page.goto(base + wanted);
  const at = new URL(page.url());
  check("a guest at a members-only page: on the login page, with that page in next", at.pathname === "/login" && at.searchParams.get("next") === wanted, page.url());
  check("the form's hidden field has it", (await page.inputValue('input[name="next"]')) === wanted, await page.inputValue('input[name="next"]'));

  // The browser's own check of type="email" would stop this before it is sent: the server's answer is what is shown here
  await page.evaluate(() => document.querySelector("form").setAttribute("novalidate", ""));
  await page.fill("#email", "nell at example");
  const [refused] = await Promise.all([page.waitForResponse((r) => r.request().method() === "POST"), page.click('button[type="submit"]')]);
  await page.waitForSelector("#email-error");
  check("not an address: the page shown again (422), with no query", refused.status() === 422 && new URL(page.url()).search === "", `${refused.status()} ${page.url()}`);
  check("the page shown again still has it in the hidden field", (await page.inputValue('input[name="next"]')) === wanted, await page.inputValue('input[name="next"]'));

  await page.fill("#email", ADDRESS);
  await Promise.all([page.waitForURL(base + "/login/code"), page.click('button[type="submit"]')]);
  const code = codeTo(ADDRESS);
  check("the code is in the email kept as a file", code !== null, MAIL);
  await page.fill("#code", code || "000000");
  await Promise.all([page.waitForURL((u) => u.pathname !== "/login/code"), page.click('button[type="submit"]')]);
  const back = new URL(page.url());
  check("the right code: back on the page the guest asked for", back.pathname + back.search === wanted, page.url());
  await page.waitForFunction((a) => document.body.textContent.includes(a), ADDRESS, { timeout: 15000 }).catch(() => {});
  check("logged in: the page shows the address", (await page.textContent("body")).includes(ADDRESS));
  check("no error in the browser", errors.length === 0, errors.join(" / "));

  await browser.close();
  console.log("NG:", ng);
  process.exit(ng ? 1 : 0);
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
