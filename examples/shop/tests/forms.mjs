// Checks forms and the Origin check (plan chapter 12) in a real browser.
//  1. Clicking "Add to cart" on the site's own page returns with 303 and increases the cart count (PRG)
//  2. An automatic submit from a page on another site (localhost:9100) is refused with 403, and the cart does not grow
//  3. A submit from another origin on the same site (127.0.0.1:9100) is also refused with 403 (same-site is refused too)
//  4. fetch() on the site's own page can call the JSON API
//  5. The quantity counter's value (a form-associated custom element in Light DOM) is sent (ElementInternals). Anything other than 1 to 9 is 400
//  6. With JS, "Add to cart" sends through the JSON API without reloading, and the cart and header counts update in place (plan 9.1)
// The PRG in 1 and 2 is checked in a browser with JS off (with JS, the request takes the path in 6).
//
// Usage: with hermet dev --port 8788 running in the site folder,
//   node tests/forms.mjs [http://127.0.0.1:8788]
import http from "node:http";
import { chromium } from "../../../scripts/playwright.mjs";

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");
const local = base.startsWith("http://127.0.0.1");

// The attacker's page. When opened, it automatically submits a form to the target site's /cart/add
const attacker = http.createServer((req, res) => {
  res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
  res.end(`<!doctype html><title>attacker</title>
<form id="f" method="post" action="${base}/cart/add"><input type="hidden" name="product_id" value="2"></form>
<script>document.getElementById("f").submit();</script>`);
});

async function attack(context, from) {
  const page = await context.newPage();
  const posted = page.waitForResponse((r) => r.url() === `${base}/cart/add` && r.request().method() === "POST");
  await page.goto(from);
  const res = await posted;
  const site = (await res.request().allHeaders())["sec-fetch-site"];
  await page.close();
  return { status: res.status(), site };
}

(async () => {
  await new Promise((ok) => attacker.listen(9100, "127.0.0.1", ok));
  const proxy = !local && process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY, bypass: "localhost,127.0.0.1" } : undefined;
  const browser = await chromium.launch(proxy ? { proxy } : {});
  const context = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {});
  if (local) await context.setExtraHTTPHeaders({ "accept-encoding": "identity" });
  // The cart belongs to the logged-in user. Use a different user on each run (carts in D1 persist across runs)
  await context.request.post(base + "/login", { form: { name: `forms-${Date.now().toString(36)}`, next: "/about" }, maxRedirects: 0 });
  const page = await context.newPage();
  const count = async () => {
    await page.waitForSelector('[data-island="cart"][data-filled]');
    return Number(await page.getAttribute("[data-cart-count]", "data-cart-count"));
  };

  // A browser with JS off (same user): submits the form and returns with 303 (PRG). Islands are not inserted, so read inside the received fragments
  const noJs = await browser.newContext({ ...(proxy ? { ignoreHTTPSErrors: true } : {}), javaScriptEnabled: false, storageState: await context.storageState() });
  if (local) await noJs.setExtraHTTPHeaders({ "accept-encoding": "identity" });
  const plain = await noJs.newPage();
  const plainCount = async () => Number(await plain.getAttribute('hermet-patch[for="cart"] [data-cart-count]', "data-cart-count"));
  await plain.goto(base + "/products/1");
  const start = await plainCount();
  const statuses = [];
  plain.on("response", (r) => { if (r.url().endsWith("/cart/add")) statuses.push(r.status()); });
  await Promise.all([plain.waitForURL(base + "/products/1"), plain.click('form[action="/cart/add"] button[type="submit"]')]);
  const afterOne = await plainCount();
  await Promise.all([plain.waitForURL(base + "/products/1"), plain.click('form[action="/cart/add"] button[type="submit"]')]);
  const afterTwo = await plainCount();
  const formStatuses = [...statuses];
  await noJs.close();

  // A browser with JS: add with quantity 3 (+ twice). The page is not reloaded; it sends through the JSON API
  await page.goto(base + "/products/1");
  const beforeQty = await count();
  const statusBefore = await page.evaluate(() => {
    const status = document.querySelector("[data-cart-status]");
    return {
      statusCount: document.querySelectorAll('[role="status"]').length,
      cartLiveCount: document.querySelectorAll('x-cart[role="status"], x-cart[aria-live], x-cart [role="status"], x-cart [aria-live]').length,
      role: status?.getAttribute("role"),
      ariaLive: status?.getAttribute("aria-live"),
      ariaAtomic: status?.getAttribute("aria-atomic"),
      text: status?.textContent,
    };
  });
  await page.evaluate(() => { window.__stayed = true; }); // a marker that disappears on reload
  await page.click('x-counter button[data-step="1"]');
  await page.click('x-counter button[data-step="1"]');
  const qtySent = page.waitForRequest((r) => r.url().endsWith("/api/cart") && r.method() === "POST");
  await page.click('form[action="/cart/add"] button[type=submit]');
  const qtyBody = (await qtySent).postData();
  await page.waitForFunction((n) => document.querySelector("[data-cart-count]").dataset.cartCount === String(n), beforeQty + 3, { timeout: 10000 }).catch(() => {});
  const inPlace = await page.evaluate(() => ({
    stayed: window.__stayed === true,
    cart: Number(document.querySelector("[data-cart-count]").dataset.cartCount),
    cartText: document.querySelector('[data-island="cart"] [data-count-text]').textContent,
    header: Number(document.querySelector("[data-header-count]").dataset.headerCount),
    headerText: document.querySelector('[data-island="header"] [data-count-text]').textContent,
    statusText: document.querySelector("[data-cart-status]")?.textContent,
  }));
  const afterQty = inPlace.cart;

  // Guarding an assumption: the "Add to cart" JS (a module) starts only after the HTML is fully read, that is, after every Island has arrived.
  // A click before that is a plain form submit. So an Island that has not arrived yet never overwrites the new count with an old one
  // (the cart Island for product 1 deliberately waits 400 ms before arriving)
  const order = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {}).then(async (ctx) => {
    if (local) await ctx.setExtraHTTPHeaders({ "accept-encoding": "identity" });
    const p = await ctx.newPage();
    await p.addInitScript(() => {
      window.__t = {};
      customElements.whenDefined("x-buy").then(() => (window.__t.buy = performance.now()));
      new MutationObserver(() => {
        if (!window.__t.form && document.querySelector("x-buy form")) window.__t.form = performance.now();
        if (!window.__t.cart && document.querySelector('[data-island="cart"][data-filled]')) window.__t.cart = performance.now();
      }).observe(document, { childList: true, subtree: true, attributes: true });
    });
    await p.goto(base + "/products/1", { waitUntil: "load" });
    await p.waitForTimeout(200);
    const t = await p.evaluate(() => window.__t);
    await ctx.close();
    return t;
  });

  const counterAfter = await page.evaluate(() => document.querySelector("x-counter output").value);
  // A quantity outside the allowed range is 400 (sent with fetch from the same page; the count does not change)
  const badQty = await page.evaluate(async () => {
    const out = [];
    for (const qty of ["0", "10", "abc", "-1"]) {
      const r = await fetch("/cart/add", { method: "POST", body: new URLSearchParams({ product_id: "1", qty }), redirect: "manual" });
      out.push(r.status);
    }
    return out;
  });
  await page.reload();
  const afterBad = await count();

  const crossSite = await attack(context, "http://localhost:9100/");
  const sameSite = await attack(context, "http://127.0.0.1:9100/");
  await page.goto(base + "/products/1");
  const afterAttacks = await count();

  const api = await page.evaluate(async () => {
    const r = await fetch("/api/cart", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ product_id: "2" }) });
    return { status: r.status, body: await r.json() };
  });
  await page.reload();
  const afterApi = await count();
  await browser.close();
  attacker.close();

  const checks = [
    ["Without JS, \"Add to cart\" returns 303 back to the product page (PRG)", formStatuses.length === 2 && formStatuses.every((s) => s === 303)],
    ["Each click increases the cart count by one (PRG)", afterOne === start + 1 && afterTwo === start + 2],
    [`A form from another site is 403 (Sec-Fetch-Site: ${crossSite.site})`, crossSite.status === 403 && crossSite.site === "cross-site"],
    // Locally, 127.0.0.1:9100 and 127.0.0.1:8788 are the same site. In production they are different sites
    [`Another origin (127.0.0.1:9100) is also 403 (Sec-Fetch-Site: ${sameSite.site})`, sameSite.status === 403 && sameSite.site === (local ? "same-site" : "cross-site")],
    [`With JS, the quantity counter's value is sent through the API, and that many are added (${qtyBody})`, JSON.parse(qtyBody || "{}").qty === 3 && beforeQty === afterTwo && afterQty === afterTwo + 3],
    ["The page is not reloaded, and the cart and header counts update in place", inPlace.stayed && inPlace.cartText === String(afterQty) && inPlace.header === afterQty && inPlace.headerText === String(afterQty)],
    ["A single polite status live region starts empty and announces the added quantity and new count", statusBefore.statusCount === 1 && statusBefore.cartLiveCount === 0 && statusBefore.role === "status" && statusBefore.ariaLive === "polite" && statusBefore.ariaAtomic === "true" && statusBefore.text === "" && inPlace.statusText === `Added 3 items to cart. ${afterQty} items in cart.`],
    ["After adding, the counter goes back to 1", counterAfter === "1"],
    ["The \"Add to cart\" JS starts after the cart Island arrives (the form is visible before that)", order.form < order.cart && order.cart <= order.buy],
    ["A quantity outside 1 to 9 is 400, and the count does not change", badQty.every((s) => s === 400) && afterBad === afterQty],
    ["Refused submits do not increase the cart count", afterAttacks === afterQty],
    ["fetch() on the site's own page can call the JSON API", api.status === 200 && api.body.count === afterQty + 1 && afterApi === afterQty + 1],
  ];
  console.log(`url: ${base}`);
  console.log(JSON.stringify({ order, start, afterOne, afterTwo, formStatuses, qtyBody, beforeQty, statusBefore, inPlace, afterQty, counterAfter, badQty, afterBad, crossSite, sameSite, afterAttacks, api, afterApi }));
  let ok = true;
  for (const [name, pass] of checks) { console.log(`${pass ? "OK  " : "NG  "} ${name}`); ok &&= pass; }
  process.exit(ok ? 0 : 1);
})().catch((e) => { console.error(e); attacker.close(); process.exit(2); });
