// Checks the shop's whole flow (step 2-1 in plan chapter 17) in a real browser.
//  list → product → add to cart → contents and total on the cart page → remove one → empty
//  Also: sold-out products cannot be bought, the header's cart count changes, and there are no CSP violations
//
// Usage: with hermet dev --port 8788 running in the site folder,
//   ENCODING=identity node tests/shop.mjs [http://127.0.0.1:8788]
import { chromium } from "../../../scripts/playwright.mjs";

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");
const local = base.startsWith("http://127.0.0.1");

(async () => {
  const proxy = !local && process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY } : undefined;
  const browser = await chromium.launch(proxy ? { proxy } : {});
  const context = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {});
  if (process.env.ENCODING) await context.setExtraHTTPHeaders({ "accept-encoding": process.env.ENCODING });
  const page = await context.newPage();
  const errors = [];
  page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
  await page.addInitScript(() => {
    window.__violations = [];
    document.addEventListener("securitypolicyviolation", (e) => window.__violations.push(e.effectiveDirective));
  });
  const violations = [];
  const collect = async () => violations.push(...(await page.evaluate(() => window.__violations)));
  const headerCount = async () => {
    await page.waitForSelector('[data-island="header"][data-filled]');
    return Number(await page.getAttribute("[data-header-count]", "data-header-count"));
  };
  const cart = async () => {
    await page.waitForSelector('[data-island="cart-detail"][data-filled]');
    return page.evaluate(() => ({
      rows: [...document.querySelectorAll("[data-cart-row]")].map((r) => [r.dataset.cartRow, r.children[2].textContent.trim()]),
      total: document.querySelector("[data-cart-total]")?.dataset.cartTotal ?? null,
      empty: !!document.querySelector("[data-cart-empty]"),
    }));
  };
  const submit = (selector) => Promise.all([page.waitForNavigation(), page.click(selector)]);
  // With JS, "Add to cart" sends without reloading the page (plan 9.1). Wait for the header count to go up
  const add = async () => {
    const before = await headerCount();
    await page.click('form[action="/cart/add"] button[type=submit]');
    await page.waitForFunction((n) => Number(document.querySelector("[data-header-count]").dataset.headerCount) > n, before, { timeout: 10000 });
  };

  // The cart belongs to the logged-in user. A guest who clicks "Add to cart" is sent to the login page
  await page.goto(base + "/products/1");
  await Promise.all([page.waitForURL((u) => u.pathname === "/login"), page.click('form[action="/cart/add"] button[type=submit]')]);
  const guestLanded = new URL(page.url()).pathname + new URL(page.url()).search;
  // As a guest, it first posts to the JSON API, gets a 401, and resubmits the form (plan 9.1). The browser logs that 401 to the console, so errors up to here are not counted
  errors.length = 0;
  // Use a different user on each run (carts in D1 persist across runs)
  const user = `shop-${Date.now().toString(36)}`;
  await context.request.post(base + "/login", { form: { name: user, next: "/about" }, maxRedirects: 0 });
  await page.goto(base + "/products");
  const listCount = await page.locator('[class^="products_"] li').count();
  const soldOutBadges = await page.locator('[class^="products_"] .badge[data-kind="soldout"]').count();
  const newBadges = await page.locator('[class^="products_"] .badge[data-kind="new"]').count();
  const start = await headerCount();
  await collect();

  await submit('[class^="products_"] a[href="/products/1"]');
  await add();
  await add();
  const afterTwo = await headerCount();
  await page.goto(base + "/products/3");
  await add();
  await page.goto(base + "/products/4");
  const soldOutPage = (await page.locator('form[action="/cart/add"]').count()) === 0 && (await page.textContent("main")).includes("back in stock");
  await collect();

  await page.goto(base + "/cart");
  const full = await cart();
  const headerOnCart = await headerCount();
  const origViewport = page.viewportSize();
  await page.setViewportSize({ width: 320, height: 568 });
  const cartA11y = await page.evaluate(() => {
    const region = document.querySelector('[data-island="cart-detail"] .table-scroll');
    const headThs = [...document.querySelectorAll('[data-island="cart-detail"] table thead th')];
    const footThs = [...document.querySelectorAll('[data-island="cart-detail"] table tfoot th')];
    return {
      overflowX: Math.max(0, document.documentElement.scrollWidth - document.documentElement.clientWidth),
      region: region ? {
        role: region.getAttribute("role"),
        ariaLabel: region.getAttribute("aria-label"),
        tabindex: region.getAttribute("tabindex"),
      } : null,
      headScopes: headThs.map((th) => th.getAttribute("scope")),
      fifthHeader: headThs[4]?.textContent.trim() ?? "",
      footScopes: footThs.map((th) => th.getAttribute("scope")),
    };
  });
  if (origViewport) await page.setViewportSize(origViewport);
  await collect();
  await submit('[data-cart-row="1"] form button');
  const afterRemove = await cart();
  await submit('form[action="/cart/clear"] button');
  const afterClear = await cart();
  const headerAfterClear = await headerCount();
  await collect();
  await browser.close();

  const checks = [
    ["A guest who clicks \"Add to cart\" is sent to the login page (with the return path)", guestLanded === "/login?next=/products/1"],
    // The products are the 6 samples plus 100 for measurement (V12) (db/catalog-large.sql; new: ids that are multiples of 11, sold out: multiples of 7)
    ["The list shows 106 products and badges (new 2+9, sold out 2+15)", listCount === 106 && newBadges === 11 && soldOutBadges === 17],
    ["Each add to cart increases the header's cart count", start === 0 && afterTwo === 2],
    ["Sold-out products have no add-to-cart button", soldOutPage],
    ["The cart page shows the quantity per product and the total (two of 1, one of 3, ¥3,940)",
      JSON.stringify(full.rows) === JSON.stringify([["1", "2"], ["3", "1"]]) && full.total === "3940" && headerOnCart === 3],
    ["At 320x568 the cart page has no horizontal overflow and wraps the table in a focusable scroll region",
      cartA11y.overflowX === 0 && cartA11y.region?.role === "region" && Boolean(cartA11y.region?.ariaLabel?.trim()) && cartA11y.region?.tabindex === "0"],
    ["The cart table exposes scope on all th elements and labels the fifth column header",
      cartA11y.headScopes.length === 5 && cartA11y.headScopes.every((s) => s === "col") && cartA11y.fifthHeader.length > 0 && cartA11y.footScopes.length === 1 && cartA11y.footScopes[0] === "row"],
    ["\"Remove one\" leaves one of 1 and a total of ¥2,660", JSON.stringify(afterRemove.rows) === JSON.stringify([["1", "1"], ["3", "1"]]) && afterRemove.total === "2660"],
    ["\"Empty the cart\" empties it, and the header count goes to 0", afterClear.empty && headerAfterClear === 0],
    ["No CSP violations and no console errors", violations.length === 0 && errors.length === 0],
  ];
  console.log(`url: ${base}`);
  console.log(JSON.stringify({ guestLanded, listCount, newBadges, soldOutBadges, start, afterTwo, soldOutPage, full, headerOnCart, cartA11y, afterRemove, afterClear, headerAfterClear, violations, errors }));
  let ok = true;
  for (const [name, pass] of checks) { console.log(`${pass ? "OK  " : "NG  "} ${name}`); ok &&= pass; }
  process.exit(ok ? 0 : 1);
})().catch((e) => { console.error(e); process.exit(2); });
