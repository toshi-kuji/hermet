// Regression check for split CSS and Book stylesheet isolation across prerendered website pages.
// Inspects website/.hermet/public/ after `hermet build` and verifies that:
//  - /assets/site.<hash>.css and /assets/markdown.<hash>.css exist and every linked stylesheet exists with SRI integrity
//  - /, /guide, /guide/{chapter}, /faq, and /security never link /assets/markdown.*.css or unused /assets/style-*.css files
//  - /book/* and /ja/book/* link /assets/markdown.*.css and only style-components-theme_toggle.*.css among split stylesheets
// Exits with status 1 if any check fails.
//
// Usage, in website/ after hermet build:
//   node tests/split-css.cjs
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

const expectedStylesByRoute = (route, html) => {
  if (route === "/") {
    return [
      "style-components-code_check",
      "style-components-island_demo",
      "style-components-site_header",
      "style-components-start_commands",
      "style-components-terminal",
      "style-components-theme_toggle",
      "style-pages-home",
    ];
  }
  if (route === "/guide") {
    return [
      "style-components-guide-search",
      "style-components-guide-toc_group",
      "style-components-site_header",
      "style-components-theme_toggle",
      "style-pages-guide-index",
    ];
  }
  if (route.startsWith("/guide/")) {
    const styles = [
      "style-components-guide-search",
      "style-components-guide-toc_group",
      "style-components-site_header",
      "style-components-theme_toggle",
      "style-pages-guide-chapter",
    ];
    if (/<x-outline(?=[\s>])/.test(html)) {
      styles.push("style-components-guide-outline");
    }
    return styles.sort();
  }
  if (route === "/faq") {
    return [
      "style-components-site_header",
      "style-components-theme_toggle",
      "style-pages-faq",
    ];
  }
  if (route === "/security") {
    return [
      "style-components-site_header",
      "style-components-theme_toggle",
      "style-pages-security",
    ];
  }
  if (/^\/(ja\/)?book\//.test(route)) {
    return ["style-components-theme_toggle"];
  }
  return null;
};

let checkedMain = 0;
let checkedBook = 0;

for (const file of htmlFiles) {
  const route = routeFor(file);
  const isBook = /^\/(ja\/)?book\//.test(route);
  const html = fs.readFileSync(file, "utf8");
  const linkTags = [...html.matchAll(/<link\b[^>]*\brel="stylesheet"[^>]*>/g)].map((m) => m[0]);
  const hrefs = linkTags.map((tag) => tag.match(/\bhref="([^"]+)"/)?.[1]).filter(Boolean);

  const missingFiles = hrefs.filter((href) => !fs.existsSync(path.join(publicDir, href.replace(/^\//, ""))));
  const missingIntegrity = linkTags.filter((tag) => !/\bintegrity="sha(?:256|384|512)-[A-Za-z0-9+/=]+"/.test(tag));
  const hasSiteCss = siteCss.length === 1 && hrefs.includes(`/assets/${siteCss[0]}`);
  const hasMarkdownCss = markdownCss.length === 1 && hrefs.includes(`/assets/${markdownCss[0]}`);
  const styleSlugs = hrefs
    .map((href) => href.match(/^\/assets\/(style-[a-z0-9_-]+)\.[0-9a-f]+\.css$/)?.[1])
    .filter(Boolean)
    .sort();

  const expectedSlugs = expectedStylesByRoute(route, html);
  const slugsMatch = expectedSlugs !== null && JSON.stringify(styleSlugs) === JSON.stringify(expectedSlugs);

  const ok =
    missingFiles.length === 0 &&
    missingIntegrity.length === 0 &&
    hasSiteCss &&
    hasMarkdownCss === isBook &&
    slugsMatch;

  if (!ok || !isBook || route === "/book/" || route === "/ja/book/") {
    check(`${route}: split CSS and markdown CSS links match expected set`, ok, ok ? undefined : {
      hrefs,
      missingFiles,
      missingIntegrityCount: missingIntegrity.length,
      hasSiteCss,
      hasMarkdownCss,
      expectedMarkdownCss: isBook,
      styleSlugs,
      expectedSlugs,
    });
  }

  if (isBook) checkedBook++;
  else checkedMain++;
}

check("verified all main site pages", checkedMain === 26, checkedMain);
check("verified all book pages", checkedBook > 0, checkedBook);

console.log(failed ? `failed: ${failed}` : "passed: 0 NG");
process.exit(failed ? 1 : 0);
