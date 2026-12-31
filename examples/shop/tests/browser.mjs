// Step 1 browser check. Covers the page, Server Islands, Client Islands, and the hash-only CSP end to end.
//
// Usage: with hermet dev --port 8788 running in the site folder,
//   ENCODING=identity node tests/browser.mjs [http://127.0.0.1:8788]
// hermet dev does not compress, so ENCODING is not needed there. wrangler dev buffers the stream when compressing:
// set ENCODING=identity when the site is served by it (plan 8.5).
// HERMET_BROWSER=chromium|webkit|firefox selects the browser (chromium if omitted; V10)
import * as playwright from "../../../scripts/playwright.mjs";
const browserName = process.env.HERMET_BROWSER || "chromium";
if (!["chromium", "webkit", "firefox"].includes(browserName)) { console.error(`HERMET_BROWSER must be chromium, webkit, or firefox: ${browserName}`); process.exit(2); }
const browserType = playwright[browserName];

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");

(async () => {
  const local = base.startsWith("http://127.0.0.1");
  const proxy = !local && process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY } : undefined;
  const browser = await browserType.launch(proxy ? { proxy } : {});
  const context = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {});
  if (process.env.ENCODING) await context.setExtraHTTPHeaders({ "accept-encoding": process.env.ENCODING });
  // Use a different user on each run (carts in D1 persist across runs)
  const user = `alice-${Date.now().toString(36)}`;
  // Really log in (POST /login). The session cookie goes into this browser
  await context.request.post(base + "/login", { form: { name: user, next: "/about" }, maxRedirects: 0 });
  const page = await context.newPage();
  const errors = [];
  page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.addInitScript(() => {
    window.__violations = [];
    document.addEventListener("securitypolicyviolation", (e) => window.__violations.push(e.effectiveDirective));
    // Record the Island placeholder's content the moment it appears, inside the page (reading from the test side would race with the insertion)
    new MutationObserver((_, o) => {
      const el = document.querySelector('[data-island="cart"]');
      if (el && el.textContent.trim()) { window.__placeholder = el.textContent; o.disconnect(); }
    }).observe(document, { childList: true, subtree: true });
  });

  const t0 = Date.now();
  await page.goto(base + "/products/1?utm_source=test", { waitUntil: "commit" });
  await page.waitForSelector("h1");
  const tSharedRenderer = Date.now() - t0;
  await page.waitForSelector('[data-island="cart"][data-filled]');
  const tIsland = Date.now() - t0;
  await page.waitForLoadState("load");

  const before = await page.evaluate(() => document.querySelector("x-counter output").value);
  await page.click('x-counter button[data-step="1"]');
  await page.click('x-counter button[data-step="1"]');
  await page.click('x-counter button[data-step="-1"]');
  const r = await page.evaluate(() => {
    const counter = document.querySelector("x-counter");
    return {
      h1: document.querySelector("h1").textContent,
      cart: document.querySelector('[data-island="cart"]').textContent.replace(/\s+/g, " ").trim(),
      count: document.querySelector("[data-cart-count]")?.dataset.cartCount,
      counterValue: counter.querySelector("output").value,
      counterStyled: getComputedStyle(counter).display,
      // Local classes become price_<hash> (plan 11.1, D39)
      pageStyled: getComputedStyle(document.querySelector('[class^="price_"]')).fontWeight,
      styleTags: document.querySelectorAll("style").length,
      headStyles: document.querySelectorAll("head > style").length,
      stylesheetLinks: document.querySelectorAll('link[rel="stylesheet"]').length,
      sheets: [...document.styleSheets].map((s) => s.href && new URL(s.href).pathname),
      counterButtonPadding: getComputedStyle(counter.querySelector("button")).paddingLeft,
      counterButtonBackground: getComputedStyle(counter.querySelector("button")).backgroundColor,
      toc: [...document.querySelectorAll("x-toc nav:not([hidden]) a")].map((a) => [a.getAttribute("href"), a.textContent]),
      tocStyled: getComputedStyle(document.querySelector("x-toc nav")).borderLeftStyle,
      tocShadow: document.querySelector("x-toc").shadowRoot === null,
      navLabels: [...document.querySelectorAll("nav:not([hidden])")].map((n) => (n.getAttribute("aria-label") || "").trim()),
      leftovers: document.querySelectorAll("hermet-patch, hermet-end, template[shadowrootmode]").length,
      violations: window.__violations,
      placeholder: window.__placeholder || "",
      // Measured with the page's clock: from the first byte of the response until the Island is inserted
      responseStart: Math.round(performance.getEntriesByType("navigation")[0].responseStart),
      filledAt: Number(document.querySelector('[data-island="cart"]').dataset.filled),
    };
  });
  // Badges in the product list (new and sold out): written with data-kind, not classes; the CSS reads the attribute
  const listPage = await page.context().newPage();
  await listPage.goto(base + "/products/all", { waitUntil: "load" });
  const badges = await listPage.evaluate(() => [...document.querySelectorAll(".badge")].map((b) => [b.dataset.kind, getComputedStyle(b).backgroundColor]));
  await listPage.close();

  // Open as another person: the Shared Renderer is the same; only the Islands change
  const other = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {});
  if (process.env.ENCODING) await other.setExtraHTTPHeaders({ "accept-encoding": process.env.ENCODING });
  const anon = await other.newPage();
  await anon.goto(base + "/products/1");
  await anon.waitForSelector('[data-island="cart"][data-filled]');
  const anonCart = (await anon.textContent('[data-island="cart"]')).replace(/\s+/g, " ").trim();
  // Trusted Types (D36): does the browser block assigning strings to innerHTML and creating policies?
  // This causes violations on purpose, so it runs on a different page from the "no CSP violations" check above
  const tt = await anon.evaluate(() => {
    const tryIt = (f) => { try { f(); return "allowed"; } catch (e) { return e.name; } };
    const div = document.createElement("div");
    return {
      supported: typeof window.trustedTypes !== "undefined",
      innerHTML: tryIt(() => { div.innerHTML = "<img src=x>"; }),
      insertAdjacentHTML: tryIt(() => div.insertAdjacentHTML("beforeend", "<b>x</b>")),
      policy: tryIt(() => trustedTypes.createPolicy("escape-hatch", { createHTML: (s) => s })),
      textContent: tryIt(() => { div.textContent = "<b>x</b>"; }),
    };
  });
  await browser.close();

  const checks = [
    ["The page (Shared Renderer) is shown", r.h1 === "Roasted coffee beans 200g"],
    ["Before the Island arrives, the placeholder written in the Shared Renderer is shown", r.placeholder.includes("Checking your cart")],
    ["The Server Island is inserted with the logged-in user's content", r.cart.includes(`${user}'s cart`) && r.count === "0"],
    ["Different content is inserted for a user who is not logged in", anonCart.includes("Guest cart")],
    // The Island streams after waiting 400ms. Islands start at the same time as the Shared Renderer call, so when the Shared Renderer misses the cache,
    // the gap shrinks by the Shared Renderer's render time (about 100ms). If the Island is inserted 200ms or more after the first byte, nothing was buffered
    ["The Shared Renderer arrives first, and the Island is inserted later", r.filledAt - r.responseStart >= 200],
    ["The Client Island works (1 → +1 +1 −1 → 2)", before === "1" && r.counterValue === "2"],
    ["The site CSS is one <style> in <head>; no component <style> or <link> remains (D39)", r.styleTags === 1 && r.headStyles === 1 && r.stylesheetLinks === 0 && r.sheets.length === 1 && r.sheets[0] === null],
    ["The site CSS applies to the Light DOM Client Island (the CSP style-src is that CSS's hash)", r.counterStyled === "inline-flex"],
    ["The component layer wins over global (the Counter buttons override global's form button padding and background)", r.counterButtonPadding === "0px" && r.counterButtonBackground === "rgb(255, 255, 255)"],
    ["Badge kinds use data-kind and the CSS reads the attribute (declarative styling; new and sold out in the product list)", badges.length > 0 && new Set(badges.map(([k]) => k)).size === 2 && badges.every(([kind, bg]) => kind && bg !== "rgba(0, 0, 0, 0)")],
    ["The page style applies", r.pageStyled === "700"],
    ["The Light DOM Client Island builds a table of contents from the body headings (#c-taste → Taste)", JSON.stringify(r.toc) === JSON.stringify([["#c-taste", "Taste"]]) && r.tocShadow],
    ["The Light DOM Island's style applies (the Toc CSS is also in the site CSS)", r.tocStyled === "solid"],
    ["Visible navigation landmarks have unique, non-empty aria-label names", r.navLabels.length === 2 && r.navLabels.every((l) => l.length > 0) && new Set(r.navLabels).size === r.navLabels.length],
    ["Trusted Types: the browser blocks strings passed to innerHTML and insertAdjacentHTML", tt.supported && tt.innerHTML === "TypeError" && tt.insertAdjacentHTML === "TypeError"],
    ["Trusted Types: site JS is also blocked from creating policies (trusted-types 'none')", tt.policy !== "allowed"],
    ["Trusted Types: textContent still works", tt.textContent === "allowed"],
    ["No hermet-patch, hermet-end, or DSD template remains", r.leftovers === 0],
    ["No CSP violations and no console errors", r.violations.length === 0 && errors.length === 0],
  ];
  console.log(`url: ${base}  accept-encoding: ${process.env.ENCODING || "(browser default)"}`);
  console.log(`Times (test side): Shared Renderer visible ${tSharedRenderer}ms / Island inserted ${tIsland}ms`);
  console.log(`Times (in the page): first byte ${r.responseStart}ms / Island inserted ${r.filledAt}ms`);
  console.log(JSON.stringify({ ...r, anonCart, tt, errors }));
  let ok = true;
  for (const [name, pass] of checks) { console.log(`${pass ? "OK  " : "NG  "} ${name}`); ok &&= pass; }
  process.exit(ok ? 0 : 1);
})().catch((e) => { console.error(e); process.exit(2); });
