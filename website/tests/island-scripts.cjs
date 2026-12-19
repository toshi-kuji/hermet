// Regression check for Client Island script scoping across prerendered website pages.
// Inspects website/.hermet/public/ after `hermet build` and verifies that:
//  - every <script type="module" src="/assets/..."> tag in each prerendered HTML page defines a custom element
//    whose tag actually appears in that page's HTML (no unused island scripts)
//  - every custom element <x-...> rendered in a page has its defining module script included (no missing scripts)
//  - the four representative templates (/, /faq, /guide, /guide/forms) carry the exact expected script counts
// Exits with status 1 if any check fails.
//
// Usage, in website/ after hermet build:
//   node tests/island-scripts.cjs
const fs = require("fs");
const path = require("path");

const publicDir = path.resolve(process.argv[2] || ".hermet/public");
const assetsDir = path.join(publicDir, "assets");

let failed = 0;
const check = (name, ok, detail) => {
  console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`);
  if (!ok) failed++;
};

// Map each emitted JS module (/assets/<file>.js) to the custom element tag it defines.
const scriptToTag = new Map();
const tagToScript = new Map();
for (const entry of fs.readdirSync(assetsDir).sort()) {
  if (!entry.endsWith(".js")) continue;
  const src = `/assets/${entry}`;
  const code = fs.readFileSync(path.join(assetsDir, entry), "utf8");
  const defines = [...code.matchAll(/customElements\.define\(\s*["'](x-[a-z0-9-]+)["']/g)].map((m) => m[1]);
  check(`${src}: defines exactly one custom element`, defines.length === 1, defines);
  if (defines.length === 1) {
    scriptToTag.set(src, defines[0]);
    tagToScript.set(defines[0], src);
  }
}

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

const bookPages = htmlFiles.filter(f => /^(ja\/)?book\//.test(path.relative(publicDir, f).replace(/\\/g, "/")));
check("found all 24 main site pages", htmlFiles.length - bookPages.length === 24);

const routeFor = (file) => {
  const rel = path.relative(publicDir, file).replace(/\\/g, "/");
  if (rel === "index.html") return "/";
  return "/" + rel.replace(/\/index\.html$/, "/").replace(/\.html$/, "");
};

const expectedCounts = new Map([
  ["/", 7],
  ["/faq", 1],
  ["/guide", 2],
  ["/guide/forms", 4],
]);

for (const file of htmlFiles) {
  const route = routeFor(file);
  const html = fs.readFileSync(file, "utf8");

  const scripts = [...html.matchAll(/<script\b[^>]*\btype="module"[^>]*\bsrc="([^"]+)"[^>]*>/g)].map((m) => m[1]);
  const usedTags = new Set(
    [...html.matchAll(/<(x-[a-z0-9-]+)(?=[\s>/])/g)]
      .map((m) => m[1])
      .filter((tag) => tagToScript.has(tag)),
  );

  const unexpected = [];
  const loadedTags = new Set();
  for (const src of scripts) {
    const tag = scriptToTag.get(src);
    if (!tag) {
      unexpected.push({ src, reason: "unknown module" });
      continue;
    }
    loadedTags.add(tag);
    if (!usedTags.has(tag)) unexpected.push({ src, tag });
  }

  const missing = [...usedTags].filter((tag) => !loadedTags.has(tag));

  check(`${route}: no unused module scripts`, unexpected.length === 0, unexpected.length ? unexpected : undefined);
  check(`${route}: no missing module scripts`, missing.length === 0, missing.length ? missing : undefined);

  if (expectedCounts.has(route)) {
    const expected = expectedCounts.get(route);
    check(`${route}: script count is ${expected}`, scripts.length === expected, { actual: scripts.length, scripts });
  }
}

console.log(failed ? `failed: ${failed}` : "passed: 0 NG");
process.exit(failed ? 1 : 0);
