// End-to-end browser check of the law sample.
//  1. Statute list → contents → article. The text (paragraphs and items) is rendered, and you can move to the previous and next articles
//  2. On an article page, a guest sees "Log in" in the favorite placeholder, and the link carries the current article in next
//  3. Logging in from there returns to the article page, and the header shows the name
//  4. Add to favorites → it appears under "Your favorites" on the contents page → removing it makes it disappear
//  5. The shared HTML (Shared Renderer) does not contain the logged-in user's name
//  6. No CSP violations and no console errors
//
// Usage: node tests/law.mjs [http://127.0.0.1:8789]
import * as playwright from "../../../scripts/playwright.mjs";
const browserName = process.env.HERMET_BROWSER || "chromium";
const browserType = playwright[browserName];
const base = (process.argv[2] || "http://127.0.0.1:8789").replace(/\/$/, "");

(async () => {
  const local = base.startsWith("http://127.0.0.1");
  const proxy = !local && process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY } : undefined;
  const browser = await browserType.launch(proxy ? { proxy } : {});
  const context = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {});
  if (local) await context.setExtraHTTPHeaders({ "accept-encoding": "identity" });
  const page = await context.newPage();
  const errors = [];
  page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.addInitScript(() => {
    window.__violations = [];
    document.addEventListener("securitypolicyviolation", (e) => window.__violations.push(e.effectiveDirective));
  });
  const results = [];
  const check = (label, ok, detail) => { results.push(ok); console.log(`${ok ? "OK  " : "NG  "} ${label}${detail ? "  " + JSON.stringify(detail) : ""}`); };
  const island = (name) => page.locator(`[data-island="${name}"]`);
  const user = `reader-${Date.now().toString(36)}`;

  // 1
  await page.goto(base + "/laws");
  await Promise.all([page.waitForURL(/\/law\/kenpo$/), page.click('a[href="/law/kenpo"]')]);
  const tocCount = await page.locator(".toc li, [class^='toc'] li").count();
  check("list → contents: the contents of the Constitution (11 chapters) and the preamble appear", (await page.locator("h1").textContent()) === "日本国憲法" && tocCount === 11 && (await page.locator("main").textContent()).includes("日本国民は、正当に選挙された"), { tocCount });
  await page.goto(base + "/law/kenpo/7");
  const items = await page.locator('main p[data-depth="0"]').count();
  check("article: the text of article 7 and its ten items are rendered", (await page.locator("h1").textContent()).startsWith("第七条") && items === 10, { items });
  const next = await page.locator('nav a[rel="next"]').getAttribute("href");
  const prev = await page.locator('nav a[rel="prev"]').getAttribute("href");
  check("links to the previous and next articles (articles 6 and 8)", prev === "/law/kenpo/6" && next === "/law/kenpo/8", { prev, next });
  const navLandmarks = await page.evaluate(() => [...document.querySelectorAll("nav")].map((n) => ({
    label: (n.getAttribute("aria-label") || "").trim(),
    lang: n.getAttribute("lang"),
  })));
  const pagerLinkLangs = await page.evaluate(() => [...document.querySelectorAll('nav[aria-label="Previous and next"] a')].map((a) => a.getAttribute("lang")));
  check(
    "navigation landmarks have unique, non-empty aria-label names and pager links carry lang=ja",
    navLandmarks.length === 2
      && navLandmarks.every((n) => n.label.length > 0 && n.lang === null)
      && new Set(navLandmarks.map((n) => n.label)).size === navLandmarks.length
      && pagerLinkLangs.length === 2
      && pagerLinkLangs.every((l) => l === "ja"),
    { navLandmarks, pagerLinkLangs },
  );

  // 2
  const guestLink = island("favorite").locator("a");
  await guestLink.waitFor({ timeout: 10000 });
  const href = await guestLink.getAttribute("href");
  check("guest: the favorite placeholder has a login link carrying the current article in next", href === "/login?next=/law/kenpo/7", { href });

  // 3
  await Promise.all([page.waitForURL(/\/login/), guestLink.click()]);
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
  check(
    "login page: #login-name exposes aria-describedby, title, and visible #login-name-hint",
    loginHint.describedBy === "login-name-hint"
      && loginHint.title.includes("ASCII")
      && loginHint.invalid === "false"
      && loginHint.hintVisible
      && loginHint.hintText.includes("1 to 32 ASCII")
      && !loginHint.hasError,
    loginHint,
  );
  for (const bad of ["山田", "alice smith"]) {
    const res = await context.request.post(base + "/login", {
      headers: { origin: base },
      form: { name: bad, next: "/law/kenpo/7" },
      maxRedirects: 0,
    });
    const body = await res.text();
    check(
      `POST /login invalid name (${bad}): 422 with format guidance, preserved next, and no session cookie`,
      res.status() === 422
        && !res.headers()["set-cookie"]
        && body.includes('aria-invalid="true"')
        && body.includes('aria-describedby="login-name-error login-name-hint"')
        && body.includes('id="login-name-error"')
        && body.includes("1 to 32 ASCII")
        && body.includes('name="next" value="/law/kenpo/7"'),
      { status: res.status() },
    );
  }
  await page.fill('input[name="name"]', user);
  await Promise.all([page.waitForURL((u) => u.pathname === "/law/kenpo/7"), page.click('form[action="/login"] button[type="submit"]')]);
  await island("header").locator("span").waitFor({ timeout: 10000 });
  check("after login: back on the article page, and the header shows the name", (await island("header").textContent()).includes(`Logged in as ${user}`));

  // 4
  const toggle = island("favorite").locator("form");
  check("after login: no favorite yet (data-state=off)", (await toggle.getAttribute("data-state")) === "off");
  await Promise.all([page.waitForNavigation(), toggle.locator("button").click()]);
  await island("favorite").locator("form").waitFor();
  check("adding sets data-state=on", (await island("favorite").locator("form").getAttribute("data-state")) === "on");
  await page.goto(base + "/law/kenpo");
  await island("my-favorites").locator("ul, p").first().waitFor();
  const favText = await island("my-favorites").textContent();
  check("article 7 appears under \"Your favorites\" on the contents page", favText.includes("第七条"), { favText: favText.trim() });
  await page.goto(base + "/law/kenpo/7");
  await Promise.all([page.waitForNavigation(), island("favorite").locator("button").click()]);
  await page.goto(base + "/law/kenpo");
  await island("my-favorites").locator("p").first().waitFor();
  check("after removing, it disappears from the contents page", (await island("my-favorites").textContent()).includes("No favorites in this statute yet"));

  // 5
  const sharedRendererHtml = await page.evaluate(async (url) => {
    const res = await fetch(url, { headers: { "accept-encoding": "identity" } });
    const text = await res.text();
    return text.slice(0, text.indexOf("<hermet-patch"));
  }, base + "/law/kenpo/7");
  check("the shared HTML (the Shared Renderer part) does not contain the logged-in user's name", sharedRendererHtml.length > 0 && !sharedRendererHtml.includes(user));

  // 6
  const violations = await page.evaluate(() => window.__violations);
  check("no CSP violations and no console errors", violations.length === 0 && errors.length === 0, { violations, errors });

  await browser.close();
  console.log(`url: ${base}  browser: ${browserName}`);
  process.exit(results.every(Boolean) ? 0 : 1);
})().catch((e) => { console.error(e); process.exit(2); });
