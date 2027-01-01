// The return path after login (deps.login_url(); plan 7.3).
//  1. When a guest opens /products?sort=price, the header's login link puts the current page (path and query) in next
//  2. Logging in from that link returns to /products?sort=price, not the default /members
//  3. A next that is not same-site (//evil.example and so on) is ignored, and the user goes to the default /members
// The header is a Server Island, so JS is required (plan 8.3).
//
// Usage: node tests/login-next.mjs [http://127.0.0.1:8788]
import * as playwright from "../../../scripts/playwright.mjs";
const browserName = process.env.HERMET_BROWSER || "chromium";
const browserType = playwright[browserName];

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");

(async () => {
  const local = base.startsWith("http://127.0.0.1");
  const proxy = !local && process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY } : undefined;
  const browser = await browserType.launch(proxy ? { proxy } : {});
  const results = [];
  const check = (label, ok, detail) => { results.push(ok); console.log(`${ok ? "OK  " : "NG  "} ${label}${detail ? "  " + JSON.stringify(detail) : ""}`); };
  const newPage = async () => {
    const context = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {});
    if (local) await context.setExtraHTTPHeaders({ "accept-encoding": "identity" });
    return context.newPage();
  };
  const login = async (page) => {
    await page.fill('input[name="name"]', `next-${Date.now().toString(36)}`);
    await Promise.all([page.waitForURL((u) => !u.pathname.startsWith("/login")), page.click('form[action="/login"] button[type="submit"]')]);
    return new URL(page.url());
  };

  // 1 and 2: from the header link
  {
    const page = await newPage();
    await page.goto(base + "/products?sort=price");
    const link = page.locator('[data-island="header"] a', { hasText: "Log in" });
    await link.waitFor({ timeout: 10000 });
    const href = await link.getAttribute("href");
    check("The header's login link puts the current page (path and query) in next", href === "/login?next=/products%3Fsort%3Dprice", { href });
    await Promise.all([page.waitForURL(/\/login/), link.click()]);
    const loginHint = await page.evaluate(() => {
      const input = document.querySelector("#login-name");
      const hint = document.querySelector("#login-name-hint");
      const logoutOthers = document.querySelector('input[name="logout_others"]');
      return {
        describedBy: input?.getAttribute("aria-describedby"),
        title: input?.getAttribute("title") || "",
        invalid: input?.getAttribute("aria-invalid"),
        hintVisible: Boolean(hint && hint.offsetParent !== null),
        hintText: hint?.textContent?.trim() || "",
        hasError: Boolean(document.querySelector("#login-name-error")),
        logoutOthersChecked: Boolean(logoutOthers?.checked),
        mainText: document.querySelector("main")?.textContent || "",
      };
    });
    check(
      "login page: #login-name exposes aria-describedby, title, visible #login-name-hint, unchecked logout_others, and no 'any name' copy",
      loginHint.describedBy === "login-name-hint"
        && loginHint.title.includes("ASCII")
        && loginHint.invalid === "false"
        && loginHint.hintVisible
        && loginHint.hintText.includes("1 to 32 ASCII")
        && !loginHint.hasError
        && !loginHint.logoutOthersChecked
        && !loginHint.mainText.includes("any name"),
      { describedBy: loginHint.describedBy, title: loginHint.title, hintVisible: loginHint.hintVisible, logoutOthersChecked: loginHint.logoutOthersChecked },
    );
    for (const bad of ["alice smith", "太郎"]) {
      const res = await page.context().request.post(base + "/login", {
        headers: { origin: base },
        form: { name: bad, next: "/products?sort=price" },
        maxRedirects: 0,
      });
      const body = await res.text();
      check(
        `POST /login invalid name (${bad}): 422 with format guidance, preserved next, unchecked logout_others, and no session cookie`,
        res.status() === 422
          && !res.headers()["set-cookie"]
          && body.includes('aria-invalid="true"')
          && body.includes('aria-describedby="login-name-error login-name-hint"')
          && body.includes('id="login-name-error"')
          && body.includes("1 to 32 ASCII")
          && body.includes('name="next" value="/products?sort=price"')
          && body.includes('<input type="checkbox" name="logout_others" value="1">'),
        { status: res.status() },
      );
    }
    // Bypass client pattern once to verify the 422 page preserves next and logout_others through a real browser resubmit
    await page.evaluate(() => document.querySelector('form[action="/login"]').setAttribute("novalidate", ""));
    await page.fill("#login-name", "bad name");
    await page.check('input[name="logout_others"]');
    const [errRes] = await Promise.all([
      page.waitForResponse((r) => r.url().endsWith("/login") && r.request().method() === "POST"),
      page.click('form[action="/login"] button[type="submit"]'),
    ]);
    await page.waitForSelector("#login-name-error");
    check(
      "Browser resubmit after HTTP 422 shows inline error and preserves next and logout_others",
      errRes.status() === 422
        && (await page.getAttribute("#login-name", "aria-invalid")) === "true"
        && (await page.getAttribute("#login-name", "aria-describedby")) === "login-name-error login-name-hint"
        && (await page.inputValue('input[name="next"]')) === "/products?sort=price"
        && (await page.isChecked('input[name="logout_others"]')),
      { status: errRes.status(), next: await page.inputValue('input[name="next"]'), logoutOthers: await page.isChecked('input[name="logout_others"]') },
    );
    const after = await login(page);
    check("Logging in from that link returns to /products?sort=price, not the default /members", after.pathname + after.search === "/products?sort=price", { url: after.pathname + after.search });
    await page.context().close();
  }
  // 3: a next that is not same-site
  for (const bad of ["//evil.example/x", "https://evil.example/x", "/\\evil.example"]) {
    const page = await newPage();
    await page.goto(base + "/login?next=" + encodeURIComponent(bad));
    const after = await login(page);
    check(`A next that is not same-site (${bad}) is ignored, and the user goes to the default /members`, after.origin === new URL(base).origin && after.pathname === "/members", { url: after.href });
    await page.context().close();
  }
  await browser.close();
  console.log(`url: ${base}  browser: ${browserName}`);
  process.exit(results.every(Boolean) ? 0 : 1);
})().catch((e) => { console.error(e); process.exit(2); });
