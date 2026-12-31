// Public text (Api::get at shared(…) and bundled(…); plan 12.1, D32 stage 2): /robots.txt, /sitemap.xml
//  1. robots.txt: text/plain, has a Sitemap line
//  2. sitemap.xml: application/xml, parses with the browser's XML parser, and the URL count matches "list 1 + statutes + articles"
//  3. Headers: CSP default-src 'none'; sandbox, nosniff, no-cache for the browser. No Set-Cookie
//  4. Cached by the Shared Renderer: the Shared Renderer's Cache-Control (until deploy, TTL). In production the second request is a HIT (with the same CSP)
//  5. The query is ignored (only the path reaches the Shared Renderer). HEAD has no body. POST is 405 (Allow: GET, HEAD)
//  6. Opening an XML document with a deliberate <script> (/checks/xml-script.xml) directly in a browser does not run the script.
//     For comparison, it also checks that the same XML served without CSP does run it (proof that the protection works)
//
// Usage: HERMET_BROWSER=chromium|webkit|firefox node tests/text.mjs [http://127.0.0.1:8789]
import { execFileSync } from "node:child_process";
import http from "node:http";
import * as playwright from "../../../scripts/playwright.mjs";
const browserName = process.env.HERMET_BROWSER || "chromium";
const browserType = playwright[browserName];
const base = (process.argv[2] || "http://127.0.0.1:8789").replace(/\/$/, "");
const local = base.startsWith("http://127.0.0.1");

function curl(url, args = []) {
  const out = execFileSync("curl", ["-sS", "-i", "--max-time", "20", ...args, url], { encoding: "utf8" });
  const blocks = out.split(/\r?\n\r?\n/);
  // Through a proxy, the proxy's "200 Connection established" comes first, so skip it
  while (blocks.length > 1 && /^HTTP\/\S+ (200 Connection established|1\d\d)/i.test(blocks[0])) blocks.shift();
  const [head, ...rest] = blocks;
  const lines = head.split(/\r?\n/);
  const headers = {};
  for (const l of lines.slice(1)) { const i = l.indexOf(":"); if (i > 0) headers[l.slice(0, i).trim().toLowerCase()] = l.slice(i + 1).trim(); }
  return { status: Number(lines[0].split(" ")[1]), headers, body: rest.join("\n\n") };
}

(async () => {
  const results = [];
  const check = (label, ok, detail) => { results.push(ok); console.log(`${ok ? "OK  " : "NG  "} ${label}${detail ? "  " + JSON.stringify(detail) : ""}`); };
  const CSP = "default-src 'none'; sandbox";
  const headersOk = (h) => h["content-security-policy"] === CSP && h["x-content-type-options"] === "nosniff" && h["cache-control"] === "no-cache" && !h["set-cookie"];

  // 1
  const robots = curl(base + "/robots.txt");
  check("robots.txt: 200, text/plain, Sitemap line", robots.status === 200 && robots.headers["content-type"] === "text/plain; charset=utf-8" && /^Sitemap: https:\/\/\S+\/sitemap\.xml$/m.test(robots.body), { status: robots.status, ct: robots.headers["content-type"] });
  check("robots.txt headers: CSP sandbox, nosniff, no-cache, no Set-Cookie", headersOk(robots.headers), robots.headers);
  check("robots.txt is cached by the Shared Renderer until the next deploy", robots.headers["x-hermet-shared-renderer-cache-control"] === "public, max-age=31536000", { sharedRenderer: robots.headers["x-hermet-shared-renderer-cache-control"] });

  // 2
  const sm = curl(base + "/sitemap.xml");
  const urls = (sm.body.match(/<url><loc>/g) || []).length;
  check("sitemap.xml: 200, application/xml", sm.status === 200 && sm.headers["content-type"] === "application/xml; charset=utf-8", { status: sm.status, ct: sm.headers["content-type"] });
  check("sitemap.xml headers: CSP sandbox, nosniff, no-cache, no Set-Cookie", headersOk(sm.headers), sm.headers);
  check("sitemap.xml is cached by the Shared Renderer with a TTL (3600 seconds)", sm.headers["x-hermet-shared-renderer-cache-control"] === "public, max-age=3600", { sharedRenderer: sm.headers["x-hermet-shared-renderer-cache-control"] });

  // Do not send the local comparison server (127.0.0.1) through the proxy
  const browser = await browserType.launch(!local && process.env.HTTPS_PROXY ? { proxy: { server: process.env.HTTPS_PROXY, bypass: "127.0.0.1,localhost" } } : {});
  const context = await browser.newContext(!local && process.env.HTTPS_PROXY ? { ignoreHTTPSErrors: true } : {});
  const page = await context.newPage();
  // Hermet pages cannot pass strings to DOMParser because of Trusted Types, so parse on a blank page
  const blank = await context.newPage();
  const parsed = await blank.evaluate((xml) => {
    const doc = new DOMParser().parseFromString(xml, "application/xml");
    return { error: !!doc.querySelector("parsererror"), root: doc.documentElement.localName, ns: doc.documentElement.namespaceURI, locs: [...doc.getElementsByTagName("loc")].map((e) => e.textContent) };
  }, sm.body);
  await blank.close();
  await page.goto(base + "/laws");
  // Count statutes and articles from the list page and the contents (do not read D1 directly)
  const lawLinks = await page.locator('main a[href^="/law/"]').count();
  // The article count is the sum of "N articles" for each statute on the list (fixed on 2026-11-20 when the Civil Code was added; before, it only looked at the 103 articles of the Constitution)
  const articleCount = [...(await page.locator("main").textContent()).matchAll(/(\d+)\s*articles/g)].reduce((n, m) => n + Number(m[1]), 0);
  check("sitemap.xml parses with the browser's XML parser, and the urlset namespace is correct", !parsed.error && parsed.root === "urlset" && parsed.ns === "http://www.sitemaps.org/schemas/sitemap/0.9", { root: parsed.root, error: parsed.error });
  check("URL count matches list 1 + statutes + articles, and all are same-site https", urls === 1 + lawLinks + articleCount && parsed.locs.length === urls && parsed.locs.every((u) => /^https:\/\/[^/]+\/(laws|law\/[^/]+(\/[^/]+)?)$/.test(u)), { urls, lawLinks, articleCount });

  // 4: in production the second request is a HIT, with the same CSP
  if (!local) {
    const again = curl(base + "/sitemap.xml");
    check("the second request hits the Shared Renderer cache (HIT) and has the same CSP", again.headers["x-hermet-shared-renderer-cache"] === "HIT" && again.headers["content-security-policy"] === CSP, { cache: again.headers["x-hermet-shared-renderer-cache"] });
  }

  // 5
  const q = curl(base + "/sitemap.xml?x=%3Cscript%3E");
  check("the query is ignored (same content)", q.status === 200 && q.body === sm.body);
  const head = curl(base + "/sitemap.xml", ["-I"]);
  check("HEAD is 200 with the same headers and no body", head.status === 200 && headersOk(head.headers) && head.body.trim() === "", { status: head.status });
  const post = curl(base + "/sitemap.xml", ["-X", "POST", "-H", "sec-fetch-site: same-origin", "-H", "content-type: application/x-www-form-urlencoded", "--data", "a=1"]);
  check("POST is 405 (Allow: GET, HEAD)", post.status === 405 && post.headers["allow"] === "GET, HEAD", { status: post.status, allow: post.headers["allow"] });

  // 7: overlapping routes (2026-11-19, review feedback). The /checks/{name} public text is registered first
  const routePage = curl(base + "/checks/route-page");
  check("the fixed-path page (/checks/route-page) is not hidden by /checks/{name} registered earlier", routePage.status === 200 && routePage.headers["content-type"] === "text/html; charset=utf-8" && routePage.body.includes('data-check="route-page"'), { status: routePage.status, ct: routePage.headers["content-type"] });
  const routeText = curl(base + "/checks/anything");
  check("other names get the /checks/{name} public text", routeText.status === 200 && routeText.body.trim() === "checks/{name}: anything", { body: routeText.body.trim() });
  const fixedXml = curl(base + "/checks/xml-script.xml");
  check("the fixed-path XML (/checks/xml-script.xml) is not hidden by /checks/{name} either", fixedXml.headers["content-type"] === "application/xml; charset=utf-8", { ct: fixedXml.headers["content-type"] });
  const article = curl(base + "/law/kenpo/7");
  check("the article page (/law/{slug}/{num}) works as before", article.status === 200 && article.headers["content-type"] === "text/html; charset=utf-8");
  const bigBody = curl(base + "/sitemap.xml");
  check("with the body streamed through, the sitemap is identical to the end", bigBody.body === sm.body && bigBody.body.trimEnd().endsWith("</urlset>"));

  // 6: open the XML with a deliberate <script> directly in the browser
  const opened = async (url) => {
    const p = await context.newPage();
    const violations = [];
    p.on("console", (m) => { if (/Content.Security.Policy|sandbox/i.test(m.text())) violations.push(m.text().slice(0, 80)); });
    const res = await p.goto(url);
    await p.waitForTimeout(800);
    const ran = await p.evaluate(() => document.documentElement.getAttribute("data-ran")).catch((e) => `cannot evaluate: ${e.message.split("\n")[0]}`);
    await p.close();
    return { status: res.status(), ran, violations: violations.length };
  };
  const xmlUrl = base + "/checks/xml-script.xml";
  const xmlBody = curl(xmlUrl).body;
  const guarded = await opened(xmlUrl);
  // For comparison: serve the same XML without CSP (a local server on another port)
  const bare = http.createServer((q2, s) => { s.writeHead(200, { "content-type": "application/xml; charset=utf-8" }); s.end(xmlBody); });
  await new Promise((r) => bare.listen(0, "127.0.0.1", r));
  const control = await opened(`http://127.0.0.1:${bare.address().port}/x.xml`);
  bare.close();
  check("for comparison: served without CSP, the <script> in the XML runs", control.ran === "1", control);
  check("in Hermet's response (CSP sandbox), the same <script> does not run", guarded.status === 200 && guarded.ran !== "1", guarded);

  await browser.close();
  console.log(`url: ${base}  browser: ${browserName}`);
  process.exit(results.every(Boolean) ? 0 : 1);
})().catch((e) => { console.error(e); process.exit(2); });
