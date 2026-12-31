// Form redirects to external sites (form_redirects in Cargo.toml; 2026-11-20).
//  1. The page CSP's form-action contains the declared origin (next to 'self')
//  2. Redirect::external (a 303 from a form): 303 for a declared target, 500 for an undeclared one (no Location)
//  3. Flow::RedirectExternal (middleware): a 303 for a form submission (POST, Sec-Fetch-Mode: navigate);
//     500 for an undeclared target. GET stays 302 (only the 303 for form submissions is checked)
//  4. Real browser: submitting a form on a Hermet page reaches the external site's page without being blocked by CSP (both paths).
//     For an undeclared target the browser also stops at the 500 page (it does not leave the site)
//     CSP violations are counted with page.on("console"), which survives navigation (so violations on the starting page are caught too).
//     As a control, a form posting directly to an undeclared external site must be blocked by CSP and counted as a violation
//
// Usage: node tests/form-redirect.mjs [http://127.0.0.1:8789]
import { execFileSync } from "node:child_process";
import * as playwright from "../../../scripts/playwright.mjs";
const browserName = process.env.HERMET_BROWSER || "chromium";
const browserType = playwright[browserName];
const base = (process.argv[2] || "http://127.0.0.1:8789").replace(/\/$/, "");
const declaredOrigin = "https://hermet-shop-step1.zushi323.workers.dev";
const declared = declaredOrigin + "/products?from=law";

// Sends one request with curl and returns the status code, headers (lowercase names) and body
function curl(url, args = []) {
  const out = execFileSync("curl", ["-sS", "-i", "--max-time", "20", ...args, url], { encoding: "utf8" });
  const blocks = out.split(/\r?\n\r?\n/);
  while (blocks.length > 1 && /^HTTP\/\S+ (200 Connection established|1\d\d)/i.test(blocks[0])) blocks.shift();
  const [head, ...rest] = blocks;
  const lines = head.split(/\r?\n/);
  const status = Number(lines[0].split(" ")[1]);
  const headers = {};
  for (const l of lines.slice(1)) { const i = l.indexOf(":"); if (i > 0) headers[l.slice(0, i).trim().toLowerCase()] = l.slice(i + 1).trim(); }
  return { status, headers, body: rest.join("\n\n") };
}

(async () => {
  const local = base.startsWith("http://127.0.0.1");
  const results = [];
  const check = (label, ok, detail) => { results.push(ok); console.log(`${ok ? "OK  " : "NG  "} ${label}${detail ? "  " + JSON.stringify(detail) : ""}`); };

  // 1. CSP
  const login = curl(base + "/login");
  const csp = login.headers["content-security-policy"] || "";
  const formAction = (csp.match(/form-action ([^;]*)/) || [])[1];
  check("the page CSP's form-action is 'self' plus the declared origin", formAction === `'self' ${declaredOrigin}`, { formAction });

  // 2. Form (Redirect::external)
  const post = (p, extra = []) => curl(base + p, ["-X", "POST", "-H", "sec-fetch-site: same-origin", "-H", "content-type: application/x-www-form-urlencoded", "--data", "a=1", ...extra]);
  const ok = post("/checks/go-external");
  check("Redirect::external: a declared target is a 303 to that URL", ok.status === 303 && ok.headers["location"] === declared, { status: ok.status, location: ok.headers["location"] });
  const ng = post("/checks/go-undeclared");
  check("Redirect::external: an undeclared target is 500 with no Location", ng.status === 500 && !ng.headers["location"], { status: ng.status, location: ng.headers["location"] });

  // 3. Middleware (Flow::RedirectExternal)
  const nav = ["-H", "sec-fetch-mode: navigate"];
  const mwOk = post("/checks/mw-external", nav);
  check("Flow::RedirectExternal: a form submission to a declared target is 303", mwOk.status === 303 && mwOk.headers["location"] === declared, { status: mwOk.status, location: mwOk.headers["location"] });
  const mwNg = post("/checks/mw-undeclared", nav);
  check("Flow::RedirectExternal: a form submission to an undeclared target is 500 with no Location", mwNg.status === 500 && !mwNg.headers["location"], { status: mwNg.status, location: mwNg.headers["location"] });
  const mwGet = curl(base + "/checks/mw-undeclared");
  check("Flow::RedirectExternal: GET stays 302 (only the 303 for form submissions is checked)", mwGet.status === 302 && mwGet.headers["location"] === "https://example.com/checkout?demo=1", { status: mwGet.status });

  // 4. Real browser
  const proxy = !local && process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY } : undefined;
  // The target is the production shop, so go through the proxy even for local checks (127.0.0.1 bypasses the proxy)
  const launchProxy = process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY, bypass: "127.0.0.1" } : proxy;
  const browser = await browserType.launch(launchProxy ? { proxy: launchProxy } : {});
  const context = await browser.newContext(launchProxy ? { ignoreHTTPSErrors: true } : {});
  if (local) await context.setExtraHTTPHeaders({ "accept-encoding": "identity" });
  const page = await context.newPage();
  // CSP violations are counted from console messages. page.on survives navigation, so violations on the starting page are caught too
  // (an array inside the page is recreated on the next page and loses the starting page's entries; fixed on 2026-11-20 after review)
  let cspMessages = [];
  page.on("console", (m) => { if (/Content Security Policy/i.test(m.text())) cspMessages.push(m.text().slice(0, 200)); });
  // Put a form that goes on to the payment page into a Hermet page (/login) and submit it (submitted under the page's CSP)
  const submit = async (action) => {
    // Count from opening the starting page (keep violations both from opening it and from submitting)
    cspMessages = [];
    await page.goto(base + "/login");
    const nav = page.waitForNavigation({ timeout: 20000 }).catch(() => null);
    await page.evaluate((action) => {
      const f = document.createElement("form");
      f.method = "post";
      f.action = action;
      const i = document.createElement("input");
      i.name = "a";
      i.value = "1";
      f.append(i);
      document.body.append(f);
      f.submit();
    }, action);
    const res = await nav;
    await page.waitForTimeout(300);
    return { url: page.url(), status: res ? res.status() : null, violations: cspMessages };
  };
  for (const path of ["/checks/go-external", "/checks/mw-external"]) {
    const r = await submit(path);
    check(`browser: submitting the form for ${path} reaches the external site's page (not blocked by CSP)`, r.url === declared && r.status === 200 && r.violations.length === 0, r);
  }
  // Control: a form posting directly to an undeclared external site. CSP blocks it, and the violation is counted (proof that the counting works)
  {
    const r = await submit("https://example.com/checkout");
    check("control: a direct form to an undeclared external site is blocked by CSP, and the violation is counted", r.url === base + "/login" && r.violations.some((v) => v.includes("form-action")), r);
  }
  for (const path of ["/checks/go-undeclared", "/checks/mw-undeclared"]) {
    const r = await submit(path);
    check(`browser: ${path} stops at the 500 page and does not leave the site`, r.url === base + path && r.status === 500 && r.violations.length === 0, r);
  }

  await browser.close();
  console.log(`url: ${base}  browser: ${browserName}`);
  process.exit(results.every(Boolean) ? 0 : 1);
})().catch((e) => { console.error(e); process.exit(2); });
