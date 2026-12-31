// V14: after logout, does "Back" show the previous user's Islands (name, cart)? (plan 7.3, D4)
//
// Flow: log in → /products/1 → /about → "Log out" in the header (POST /logout → 303 /login) → Back → Back
// On each page reached with Back, check whether it came from the bfcache (back/forward cache; persisted in pageshow) and
// whether the previous user's name is visible. For comparison, it also goes back without logging out (to confirm the bfcache works in that browser).
//
// Playwright disables the bfcache by default. In Chromium, with the new headless mode (channel: "chromium") and
// --disable-back-forward-cache removed, it works as in regular Chrome (confirmed on 2026-11-18).
// In WebKit and Firefox, the bfcache could not be enabled inside Playwright, so they cannot be measured (the "without logout" row shows this).
//
// Usage: HERMET_BROWSER=chromium|webkit|firefox node tests/bfcache.mjs [https://...workers.dev]
import * as playwright from "../../../scripts/playwright.mjs";
const browserName = process.env.HERMET_BROWSER || "chromium";
if (!["chromium", "webkit", "firefox"].includes(browserName)) { console.error(`HERMET_BROWSER must be chromium, webkit, or firefox: ${browserName}`); process.exit(2); }
const browserType = playwright[browserName];

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");

(async () => {
  const local = base.startsWith("http://127.0.0.1");
  const proxy = !local && process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY } : undefined;
  const bf = browserName === "chromium" ? { channel: "chromium", ignoreDefaultArgs: ["--disable-back-forward-cache"] } : {};
  const browser = await browserType.launch({ ...bf, ...(proxy ? { proxy } : {}) });
  const context = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {});
  // Each time a page is shown, record whether it came from the bfcache (sessionStorage persists within the tab across navigations)
  await context.addInitScript(() => {
    addEventListener("pageshow", (e) => {
      try {
        const log = JSON.parse(sessionStorage.getItem("__shows") || "[]");
        log.push({ path: location.pathname, persisted: e.persisted });
        sessionStorage.setItem("__shows", JSON.stringify(log));
      } catch {}
    });
  });
  const page = await context.newPage();
  const lastShow = () => page.evaluate(() => JSON.parse(sessionStorage.getItem("__shows") || "[]").at(-1));
  const settle = () => page.waitForTimeout(1500);
  const view = async (label, name) => {
    const show = await lastShow();
    const text = await page.evaluate(() => document.body.innerText);
    return { label, path: new URL(page.url()).pathname, bfcache: !!show?.persisted, nameVisible: text.includes(name) };
  };

  const rows = [];
  // 1. For comparison: go back without logging out
  {
    const name = `bf-${Date.now().toString(36)}`;
    await page.goto(base + "/login");
    await page.fill('input[name="name"]', name);
    await Promise.all([page.waitForNavigation(), page.click('form[action="/login"] button[type="submit"], form[action="/login"] [type="submit"]')]);
    await page.goto(base + "/products/1"); await settle();
    await page.goto(base + "/about"); await settle();
    await page.goBack({ waitUntil: "commit" }); await settle();
    rows.push(await view("Back without logout (/about → /products/1)", name));
    // Clean up: log out
    await page.goto(base + "/about"); await settle();
    await Promise.all([page.waitForNavigation(), page.click('form[action="/logout"] button')]);
  }
  // 2. Log out, then go back
  {
    const name = `bf-${Date.now().toString(36)}`;
    await page.goto(base + "/login");
    await page.fill('input[name="name"]', name);
    await Promise.all([page.waitForNavigation(), page.click('form[action="/login"] [type="submit"]')]);
    await page.goto(base + "/products/1"); await settle();
    const before = await view("Before logout (/products/1)", name);
    rows.push(before);
    await page.goto(base + "/about"); await settle();
    await Promise.all([page.waitForNavigation(), page.click('form[action="/logout"] button')]);
    await settle();
    rows.push(await view("Right after logout", name));
    await page.goBack({ waitUntil: "commit" }); await settle();
    rows.push(await view("Back, first time", name));
    await page.goBack({ waitUntil: "commit" }); await settle();
    rows.push(await view("Back, second time", name));
  }
  console.log(`browser: ${browserName} ${browser.version()}  url: ${base}`);
  for (const r of rows) console.log(`${r.label.padEnd(30)} ${r.path.padEnd(12)} bfcache=${r.bfcache ? "yes" : "no "}  name visible=${r.nameVisible ? "YES" : "no"}`);
  await browser.close();
  const leaked = rows.slice(2).some((r) => r.nameVisible);
  if (!rows[0].bfcache) { console.log("\nNot measured: the bfcache did not work even when going back without logout (cannot be checked in this browser)"); process.exit(3); }
  if (!rows[1].nameVisible) { console.log("\nAssumption broken: the name was not visible before logout"); process.exit(2); }
  console.log(leaked ? "\nNG: the previous user's name is visible after logout" : "\nOK: the previous user's name is not visible after logout");
  process.exit(leaked ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
