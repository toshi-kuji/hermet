// Regression check for split CSS and Book stylesheet isolation across prerendered website pages.
// Inspects website/.hermet/public/ after `hermet build` and verifies that:
//  - /assets/site.<hash>.css, /assets/markdown.<hash>.css, and /assets/style-*.<hash>.css are emitted
//  - every generated HTML page links existing stylesheets with valid SRI integrity hashes
//  - both main site pages and Book pages are covered
//  - Book styles (/assets/markdown.<hash>.css) appear on all Book pages and never on non-Book pages
// Exits with status 1 if any check fails.
//
// Usage, in website/ after hermet build:
//   node tests/split-css.cjs
const crypto = require("crypto");
const fs = require("fs");
const path = require("path");

const publicDir = path.resolve(process.argv[2] || ".hermet/public");
const assetsDir = path.join(publicDir, "assets");

let failed = 0;
const check = (name, ok, detail) => {
  console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`);
  if (!ok) failed++;
};

const cssAssets = fs.readdirSync(assetsDir).filter((f) => f.endsWith(".css")).sort();
const siteCss = cssAssets.filter((f) => /^site\.[0-9a-f]+\.css$/.test(f));
const markdownCss = cssAssets.filter((f) => /^markdown\.[0-9a-f]+\.css$/.test(f));
const splitCss = cssAssets.filter((f) => /^style-[a-z0-9_-]+\.[0-9a-f]+\.css$/.test(f));

check("emitted exactly one /assets/site.<hash>.css", siteCss.length === 1, siteCss);
check("emitted exactly one /assets/markdown.<hash>.css", markdownCss.length === 1, markdownCss);
check("emitted per-template /assets/style-*.<hash>.css files", splitCss.length > 0, splitCss.length);

const htmlFiles = [];
const walk = (dir) => {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walk(full);
    else if (entry.name.endsWith(".html")) htmlFiles.push(full);
  }
};
walk(publicDir);
htmlFiles.sort();

const routeFor = (file) => {
  const rel = path.relative(publicDir, file).replace(/\\/g, "/");
  if (rel === "index.html") return "/";
  return "/" + rel.replace(/\/index\.html$/, "/").replace(/\.html$/, "");
};

const digestCache = new Map();
const expectedIntegrity = (relHref, alg) => {
  const key = `${alg}:${relHref}`;
  if (!digestCache.has(key)) {
    const data = fs.readFileSync(path.join(publicDir, relHref));
    digestCache.set(key, `${alg}-${crypto.createHash(alg).update(data).digest("base64")}`);
  }
  return digestCache.get(key);
};

const siteHref = siteCss.length === 1 ? `/assets/${siteCss[0]}` : null;
const markdownHref = markdownCss.length === 1 ? `/assets/${markdownCss[0]}` : null;

let checkedMain = 0;
let checkedBook = 0;
const mainFailures = [];
const bookFailures = [];

for (const file of htmlFiles) {
  const route = routeFor(file);
  const isBook = /^\/(ja\/)?book\//.test(route);
  const html = fs.readFileSync(file, "utf8");
  const linkTags = [...html.matchAll(/<link\b[^>]*\brel="stylesheet"[^>]*>/g)].map((m) => m[0]);

  const invalidLinks = [];
  const hrefs = [];

  for (const tag of linkTags) {
    const href = tag.match(/\bhref="([^"]+)"/)?.[1];
    const integrity = tag.match(/\bintegrity="([^"]+)"/)?.[1];
    if (!href || !href.startsWith("/")) {
      invalidLinks.push({ tag, reason: "missing or non-root href" });
      continue;
    }
    hrefs.push(href);
    const relHref = href.replace(/^\//, "");
    const target = path.join(publicDir, relHref);
    if (!fs.existsSync(target)) {
      invalidLinks.push({ href, reason: "missing file" });
      continue;
    }
    const algMatch = integrity?.match(/^(sha(?:256|384|512))-[A-Za-z0-9+/=]+$/);
    if (!algMatch) {
      invalidLinks.push({ href, reason: "missing or malformed integrity" });
      continue;
    }
    if (integrity !== expectedIntegrity(relHref, algMatch[1])) {
      invalidLinks.push({ href, reason: "integrity mismatch" });
    }
  }

  const hasSiteCss = siteHref !== null && hrefs.includes(siteHref);
  const hasMarkdownCss = markdownHref !== null && hrefs.includes(markdownHref);

  if (invalidLinks.length > 0 || !hasSiteCss || hasMarkdownCss !== isBook) {
    const failure = {
      route,
      invalidLinks,
      hasSiteCss,
      hasMarkdownCss,
      expectedMarkdownCss: isBook,
    };
    if (isBook) bookFailures.push(failure);
    else mainFailures.push(failure);
  }

  if (isBook) checkedBook++;
  else checkedMain++;
}

check("covered main site pages", checkedMain > 0, checkedMain);
check("covered book pages", checkedBook > 0, checkedBook);
check(
  "main site pages have valid stylesheet links, SRI integrity, and no Book CSS",
  mainFailures.length === 0,
  mainFailures.length ? mainFailures.slice(0, 5) : undefined,
);
check(
  "book pages have valid stylesheet links, SRI integrity, and Book CSS",
  bookFailures.length === 0,
  bookFailures.length ? bookFailures.slice(0, 5) : undefined,
);

console.log(failed ? `failed: ${failed}` : "passed: 0 NG");
process.exit(failed ? 1 : 0);
