// Regression check for per-page scoped stylesheet pruning across prerendered website pages.
// Inspects website/.hermet/public/ after `hermet build` and verifies that:
//  - the shared base stylesheet /assets/site.<hash>.css declares @layer global, layout, components, pages;
//    and is linked first on every prerendered page
//  - every scoped /assets/style-*.<hash>.css linked in a page's <head> has at least one of its renamed
//    local classes rendered in a class attribute of that page (no unused template stylesheets)
//  - every renamed local class rendered in a page has its defining scoped stylesheet linked in <head>
//  - representative routes (/, /faq, /guide, /guide/server) carry the exact expected scoped stylesheet counts
// Exits with status 1 if any check fails.
//
// Usage, in website/ after hermet build:
//   node tests/scoped-styles.cjs
const fs = require("fs");
const path = require("path");

const publicDir = path.resolve(process.argv[2] || ".hermet/public");
const assetsDir = path.join(publicDir, "assets");

let failed = 0;
const check = (name, ok, detail) => {
  console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`);
  if (!ok) failed++;
};

// Discover base stylesheet (/assets/site.<hash>.css) and all scoped stylesheets (/assets/style-*.<hash>.css).
let baseHref = null;
const styleToClasses = new Map();
const classToStyle = new Map();

for (const entry of fs.readdirSync(assetsDir).sort()) {
  if (!entry.endsWith(".css")) continue;
  const href = `/assets/${entry}`;
  const css = fs.readFileSync(path.join(assetsDir, entry), "utf8");
  if (/^site\.[0-9a-f]{16}\.css$/.test(entry)) {
    baseHref = href;
    check(`${href}: declares @layer order`, css.startsWith("@layer global, layout, components, pages;"));
    continue;
  }
  if (/^style-.+\.[0-9a-f]{16}\.css$/.test(entry)) {
    check(`${href}: wrapped in @layer`, /^@layer (layout|components|pages) \{/.test(css));
    // Extract renamed local classes (e.g. .hero_1a2b3c) from the stylesheet selectors.
    const classes = new Set([...css.matchAll(/\.([a-zA-Z0-9_-]+_[0-9a-f]{6})(?=[^a-zA-Z0-9_-]|$)/g)].map((m) => m[1]));
    check(`${href}: defines at least one renamed local class`, classes.size > 0, classes.size);
    styleToClasses.set(href, classes);
    for (const cls of classes) {
      classToStyle.set(cls, href);
    }
  }
}

check("found shared base stylesheet /assets/site.<hash>.css", baseHref !== null, baseHref);
check("found scoped template stylesheets", styleToClasses.size > 0, styleToClasses.size);

// Collect all prerendered HTML files under publicDir.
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

const bookPages = htmlFiles.filter((f) => /^(ja\/)?book\//.test(path.relative(publicDir, f).replace(/\\/g, "/")));
check("found all 24 main site pages", htmlFiles.length - bookPages.length === 24, htmlFiles.length - bookPages.length);

const routeFor = (file) => {
  const rel = path.relative(publicDir, file).replace(/\\/g, "/");
  if (rel === "index.html") return "/";
  return "/" + rel.replace(/\/index\.html$/, "/").replace(/\.html$/, "");
};

const expectedScopedCounts = new Map([
  ["/", 7],
  ["/faq", 3],
  ["/guide", 5],
  ["/guide/server", 6],
]);

for (const file of htmlFiles) {
  const route = routeFor(file);
  const html = fs.readFileSync(file, "utf8");

  const links = [...html.matchAll(/<link\b[^>]*\brel="stylesheet"[^>]*\bhref="([^"]+)"[^>]*>/g)].map((m) => m[1]);
  check(`${route}: base stylesheet linked first`, links[0] === baseHref, links[0]);

  const scopedLinks = links.filter((href) => href !== baseHref && styleToClasses.has(href));

  // Collect all class tokens from class="..." / class='...' attributes in the HTML.
  const usedClasses = new Set();
  for (const m of html.matchAll(/\bclass=(?:"([^"]*)"|'([^']*)')/gi)) {
    const val = m[1] ?? m[2] ?? "";
    for (const token of val.trim().split(/\s+/)) {
      if (token && classToStyle.has(token)) usedClasses.add(token);
    }
  }

  const unusedStyles = [];
  for (const href of scopedLinks) {
    const classes = styleToClasses.get(href);
    const hasUsed = [...classes].some((cls) => usedClasses.has(cls));
    if (!hasUsed) unusedStyles.push(href);
  }

  const linkedSet = new Set(scopedLinks);
  const missingStyles = [...new Set([...usedClasses].map((cls) => classToStyle.get(cls)))].filter(
    (href) => !linkedSet.has(href),
  );

  check(`${route}: no unused scoped stylesheets`, unusedStyles.length === 0, unusedStyles.length ? unusedStyles : undefined);
  check(`${route}: no missing scoped stylesheets`, missingStyles.length === 0, missingStyles.length ? missingStyles : undefined);

  if (expectedScopedCounts.has(route)) {
    const expected = expectedScopedCounts.get(route);
    check(`${route}: scoped stylesheet count is ${expected}`, scopedLinks.length === expected, {
      actual: scopedLinks.length,
      scopedLinks,
    });
  }
}

console.log(failed ? `failed: ${failed}` : "passed: 0 NG");
process.exit(failed ? 1 : 0);
