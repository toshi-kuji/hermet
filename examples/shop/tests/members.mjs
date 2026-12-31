// Checks members-only pages (plan 7.3) end to end in a real browser.
//  1. A guest who opens /members is sent to the login page (with ?next=/members)
//  2. Logging in with a name returns to /members
//  3. A regular member cannot enter /vip (403)
//  4. After logging out, the user is sent to the login page again
//  5. Logging in as vip allows /vip. A page with a query is returned to as is
//  6. No CSP violations
//
// Usage: with hermet dev --port 8788 running in the site folder,
//   node tests/members.mjs [http://127.0.0.1:8788]
import { chromium } from "../../../scripts/playwright.mjs";

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");
const local = base.startsWith("http://127.0.0.1");

(async () => {
  const proxy = !local && process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY } : undefined;
  const browser = await chromium.launch(proxy ? { proxy } : {});
  const context = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {});
  const page = await context.newPage();
  const errors = [];
  page.on("console", (m) => { if (m.type() === "error" && !m.text().includes("403")) errors.push(m.text()); });
  await page.addInitScript(() => {
    window.__violations = [];
    document.addEventListener("securitypolicyviolation", (e) => window.__violations.push(e.effectiveDirective));
  });
  const path = () => { const u = new URL(page.url()); return u.pathname + u.search; };
  const login = async (name) => {
    await page.fill('input[name="name"]', name);
    await Promise.all([page.waitForNavigation(), page.click('form[action="/login"] button')]);
  };
  const violations = [];
  const collect = async () => violations.push(...(await page.evaluate(() => window.__violations)));

  await page.goto(base + "/members");
  const guestLanded = path();
  const nextFilled = await page.inputValue('input[name="next"]');
  await collect();
  await login("alice");
  const afterLogin = path();
  const h1 = await page.textContent("h1");
  await collect();
  const vipAsRegular = (await page.goto(base + "/vip")).status();
  await page.goto(base + "/members");
  await Promise.all([page.waitForNavigation(), page.click('form[action="/logout"] button')]);
  const afterLogout = path();
  await page.goto(base + "/members");
  const guestAgain = path();

  await page.goto(base + "/vip?from=test");
  const vipLanded = path();
  await login("vip");
  const vipAfterLogin = path();
  const vipH1 = await page.textContent("h1");
  await collect();
  await browser.close();

  const checks = [
    ["A guest who opens /members is sent to the login page", guestLanded === "/login?next=/members"],
    ["The login form contains the return path (Client Island)", nextFilled === "/members"],
    ["Logging in returns to /members and shows the members page", afterLogin === "/members" && h1 === "Member news"],
    ["A regular member cannot enter /vip (403)", vipAsRegular === 403],
    ["Logging out returns to the login page, and /members redirects to the login page again", afterLogout === "/login" && guestAgain === "/login?next=/members"],
    ["A page with a query is returned to as is after login", vipLanded === "/login?next=/vip%3Ffrom%3Dtest" && vipAfterLogin === "/vip?from=test" && vipH1 === "VIP news"],
    ["No CSP violations and no console errors", violations.length === 0 && errors.length === 0],
  ];
  console.log(`url: ${base}`);
  console.log(JSON.stringify({ guestLanded, nextFilled, afterLogin, h1, vipAsRegular, afterLogout, guestAgain, vipLanded, vipAfterLogin, vipH1, violations, errors }));
  let ok = true;
  for (const [name, pass] of checks) { console.log(`${pass ? "OK  " : "NG  "} ${name}`); ok &&= pass; }
  process.exit(ok ? 0 : 1);
})().catch((e) => { console.error(e); process.exit(2); });
