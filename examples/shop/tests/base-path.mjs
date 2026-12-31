// The same shop at /, at /blog/ and at /products/blog/ (Config::base_path, Issue #625): nothing but the base path of
// cloudflare.rs is different, and every page, form, Island and API works at each place.
//   1. Every link, form, script and stylesheet of every page a guest and a member reach is a URL of the site, with the
//      base path once. (The site has the path /products, and one of its base paths is /products/blog)
//   2. The three have the same pages: the same paths of the site, with the same status
//   3. /blog goes to /blog/ with its query, and a path outside the base path is not the site's
//   4. The session cookie of each has its own name, the same one as in the build before; a login or a logout at one
//      leaves the cookies of the others as they are, and works with them in the same request
//   5. In Chromium: a login, and "Add to cart" without a reload, whose JS asks hermet.siteUrl("/api/cart")
//
// Usage (in examples/shop, with hermet on PATH): node tests/base-path.mjs
// It runs itself under hermet dev exec, once for each place, with SHOP_BASE_PATH set.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const self = fileURLToPath(import.meta.url);
let failed = 0;
const check = (name, ok, detail = "") => {
  if (!ok) failed++;
  console.log(`${ok ? "OK  " : "NG  "} ${name}${ok ? "" : `  ${typeof detail === "string" ? detail : JSON.stringify(detail)}`}`);
};

if (process.env.BASE_PATH_RESULT) await oneSite();
else allSites();
console.log(failed ? `\n${failed} failed` : "\nall passed");
process.exit(failed ? 1 : 0);

function allSites() {
  const folder = mkdtempSync(join(tmpdir(), "hermet-base-path-"));
  const results = [];
  try {
    // The first place again at the end: a build after others leaves nothing of theirs, and has the names it had
    for (const base of ["", "/blog", "/products/blog", ""]) {
      const file = join(folder, "result.json");
      rmSync(file, { force: true });
      const env = { ...process.env, SHOP_BASE_PATH: base, BASE_PATH_RESULT: file, OTHER_COOKIES: results.map((r) => r.cookie).join("; ") };
      console.log(`\n--- ${base || "/"}`);
      const run = spawnSync("hermet", ["dev", "exec", "--fresh", "--mode", "local-checks", "--", "node", self], { cwd: join(self, "../.."), env, encoding: "utf8", maxBuffer: 1 << 26 });
      const lines = run.stdout.split("\n");
      console.log(lines.filter((line) => /^(OK|NG) /.test(line)).join("\n"));
      check(`${base || "/"}: hermet dev exec ended well`, run.status === 0, (run.stdout + run.stderr).slice(-3000));
      if (run.status !== 0) return;
      const said = lines.filter((line) => line.includes("[base_path.fetch]"));
      check(`${base || "/"}: no JS of the shop asks the root of the host`, said.length === 0, said);
      results.push(JSON.parse(readFileSync(file, "utf8")));
    }
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
  const [root, blog, deep, again] = results;
  for (const [name, site] of [["/blog", blog], ["/products/blog", deep], ["/ built again", again]]) {
    const missing = Object.keys({ ...root.pages, ...site.pages }).filter((path) => root.pages[path] !== site.pages[path]);
    check(`${name}: the pages of the site at /, with the same status (${Object.keys(site.pages).length})`, missing.length === 0, missing.map((path) => [path, root.pages[path], site.pages[path]]));
  }
  const names = results.map((r) => r.cookie.split("=")[0]);
  check("The session cookie at / has the name it always had", names[0] === "__Host-hermet-session" && names[3] === names[0], names);
  check("Each base path has a name of its own", new Set(names).size === 3 && names.every((name) => name.startsWith("__Host-hermet-session")), names);
}

function ask(url, { method = "GET", cookie, form, json, headers = {} } = {}) {
  const body = form ? new URLSearchParams(form).toString() : json && JSON.stringify(json);
  const type = form ? "application/x-www-form-urlencoded" : "application/json";
  return new Promise((resolve, reject) => {
    const req = request(url, { method, signal: AbortSignal.timeout(20_000), headers: { ...(cookie && { cookie }), ...(body && { "content-type": type, "content-length": Buffer.byteLength(body), "sec-fetch-site": "same-origin" }), ...headers } }, (res) => {
      const parts = [];
      res.on("data", (part) => parts.push(part)).on("end", () => resolve({ status: res.statusCode, location: res.headers.location, set: res.headers["set-cookie"] ?? [], type: res.headers["content-type"] ?? "", text: Buffer.concat(parts).toString() })).on("error", reject);
    });
    req.on("error", reject).end(body);
  });
}

async function oneSite() {
  const site = process.env.HERMET_DEV_URL;
  const base = process.env.SHOP_BASE_PATH;
  const origin = new URL(site).origin;
  check("HERMET_DEV_URL has the base path", site === origin + base, site);
  // A URL of the site as a path of the site, or undefined when it is not one
  const inSite = (url) => (url === undefined ? undefined : new URL(url, origin).pathname.startsWith(`${base}/`) ? new URL(url, origin).pathname.slice(base.length) : undefined);

  // 4. The login, with the cookies of the other places in the same request
  const others = process.env.OTHER_COOKIES;
  const login = await ask(`${site}/login`, { method: "POST", cookie: others, form: { name: "vip", next: "/about" } });
  const cookie = login.set[0]?.split(";")[0] ?? "";
  check("A login goes to a page of the site", login.status === 303 && login.location === `${base}/about`, login);
  check("The cookie is __Host-, for the whole host", login.set.length === 1 && /^__Host-hermet-session(-[0-9a-f]{16})?=.+; Path=\/; HttpOnly; Secure; SameSite=Lax/.test(login.set[0]), login.set);
  const own = cookie.split("=")[0];
  const jar = [...others.split("; ").filter((c) => c && c.split("=")[0] !== own), cookie].join("; ");
  const vip = (sent) => ask(`${site}/vip`, { cookie: sent }).then((r) => r.status);
  check("The member is let in with the cookies of all places, and not with those of the others", (await vip(jar)) === 200 && (await vip(jar.split("; ").filter((c) => c !== cookie).join("; "))) === 302);
  const gate = await ask(`${site}/vip?a=1`);
  check("A guest goes to the login of the site, which knows where to return", gate.status === 302 && gate.location.startsWith(`${base}/login?next=/vip`), gate.location);

  // 1. Every page, from the links of the ones before it
  const pages = {};
  const outside = [];
  const doubled = [];
  const queue = ["/", "/products", "/about", "/login", "/cart", "/vip"];
  const seen = new Set(queue);
  while (queue.length > 0) {
    const path = queue.shift();
    const page = await ask(site + path, { cookie: jar });
    // The hash in a file's name is of its content, which has the base path
    pages[path.replace(/\.[0-9a-f]{16}\./, ".<hash>.")] = page.status;
    if (page.location) {
      if (inSite(page.location) === undefined) outside.push([path, page.location]);
      else if (!seen.has(inSite(page.location))) seen.add(inSite(page.location)), queue.push(inSite(page.location));
    }
    if (!page.type.startsWith("text/html")) continue;
    const html = page.text.replace(/<script[^>]*>[^]*?<\/script>/g, (all) => all.slice(0, all.indexOf(">") + 1));
    for (const [, name, url] of html.matchAll(/\s(href|src|action|formaction|poster)="(\/[^"]*)"/g)) {
      const to = inSite(url.replaceAll("&amp;", "&"));
      if (to === undefined) outside.push([path, url]);
      else if (base && to.startsWith(`${base}/`)) doubled.push([path, url]);
      else if (name !== "action" && name !== "formaction" && !seen.has(to)) seen.add(to), queue.push(to);
    }
  }
  check(`Every URL in the ${Object.keys(pages).length} pages and files is under ${base}/`, outside.length === 0 && Object.keys(pages).length > 15, outside.slice(0, 5));
  check("The base path is there once", doubled.length === 0, doubled.slice(0, 5));

  // 3. Beside the site
  if (base) {
    const bare = await ask(`${origin}${base}?q=1&r=%2F`);
    check(`${base} goes to ${base}/ with its query`, bare.status === 307 && bare.location === `${base}/?q=1&r=%2F`, bare);
    for (const path of ["/", "/about", `${base}er`, `${base}${base}/about`]) check(`${path} is not a page of the site`, (await ask(origin + path)).status === 404);
  }

  // 5. The JS of a Client Island
  const { chromium } = createRequire(import.meta.url)("playwright");
  const browser = await chromium.launch();
  try {
    const page = await browser.newPage();
    const errors = [];
    page.on("pageerror", (e) => errors.push(String(e)));
    page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
    await page.context().request.post(`${site}/login`, { form: { name: "alice", next: "/about" }, maxRedirects: 0 });
    await page.goto(`${site}/products/1`);
    const asked = page.waitForRequest((r) => r.method() === "POST");
    await page.click('x-buy button[type="submit"]');
    check("Add to cart asks the API of the site", (await asked).url() === `${site}/api/cart`, (await asked).url());
    await page.waitForFunction(() => /in cart/.test(document.querySelector("[data-cart-status]").textContent));
    check("The cart is updated without a reload, and nothing is refused", page.url() === `${site}/products/1` && errors.length === 0, errors);
  } finally {
    await browser.close();
  }

  // 4. The logout ends this session alone
  const out = await ask(`${site}/logout`, { method: "POST", cookie: jar, form: { from: "test" } });
  check("A logout deletes the cookie of this site and no other", out.set.length === 1 && out.set[0].startsWith(`${own}=;`), out);
  check("The session is over", (await vip(jar)) === 302);
  if (!failed) writeFileSync(process.env.BASE_PATH_RESULT, JSON.stringify({ base, cookie, pages }));
}
