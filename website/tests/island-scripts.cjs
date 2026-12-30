// Regression check for Client Island script scoping and lazy loading across prerendered website pages.
// Inspects website/.hermet/public/ after `hermet build` and verifies that:
//  - every eager <script type="module" src="/assets/..."> tag defines a custom element used in that page's HTML
//  - the standard <script type="importmap"> integrity map lists the deferred Client Island scripts, and the
//    SHA-256 hashes of the importmap and inline loader <script> appear in _headers CSP script-src
//  - every custom element <x-...> rendered in a page is covered by either an eager module script or a deferred
//    entry in the importmap (no missing scripts, no duplicate eager+deferred scripts)
//  - the four representative templates (/, /faq, /guide, /guide/forms) carry the exact expected eager and deferred counts
// Exits with status 1 if any check fails.
//
// Usage, in website/ after hermet build:
//   node tests/island-scripts.cjs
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

const sha256Base64 = (text) => crypto.createHash("sha256").update(text, "utf8").digest("base64");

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

// Parse _headers so we can confirm importmap and inline loader hashes are present in CSP script-src.
const headersPath = path.join(publicDir, "_headers");
const headersByRoute = new Map();
if (fs.existsSync(headersPath)) {
  let currentRoute = null;
  for (const line of fs.readFileSync(headersPath, "utf8").split(/\r?\n/)) {
    if (!line.trim()) continue;
    if (!/^\s/.test(line)) {
      currentRoute = line.trim();
      headersByRoute.set(currentRoute, new Map());
    } else if (currentRoute) {
      const idx = line.indexOf(":");
      if (idx !== -1) {
        const key = line.slice(0, idx).trim().toLowerCase();
        const val = line.slice(idx + 1).trim();
        headersByRoute.get(currentRoute).set(key, val);
      }
    }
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
check("found all 26 main site pages", htmlFiles.length - bookPages.length === 26);

const routeFor = (file) => {
  const rel = path.relative(publicDir, file).replace(/\\/g, "/");
  if (rel === "index.html") return "/";
  return "/" + rel.replace(/\/index\.html$/, "/").replace(/\.html$/, "");
};

const expectedCounts = new Map([
  ["/", { eager: 2, deferred: 5 }],
  ["/faq", { eager: 1, deferred: 0 }],
  ["/guide", { eager: 2, deferred: 0 }],
  ["/guide/forms", { eager: 2, deferred: 2 }],
]);

const expectedDeferredAll = new Set([
  "x-stage",
  "x-island-demo",
  "x-terminal",
  "x-code-check",
  "x-copy-code",
  "x-code",
  "x-outline",
]);

for (const file of htmlFiles) {
  const route = routeFor(file);
  const html = fs.readFileSync(file, "utf8");

  const eagerScripts = [...html.matchAll(/<script\b[^>]*\btype="module"[^>]*\bsrc="([^"]+)"[^>]*>/g)].map((m) => m[1]);
  const importmapMatch = html.match(/<script type="importmap">([\s\S]*?)<\/script>/);
  const importmapRaw = importmapMatch ? importmapMatch[1] : null;
  const importmap = importmapRaw ? JSON.parse(importmapRaw) : null;
  const integrityPaths = new Set(importmap && importmap.integrity ? Object.keys(importmap.integrity) : []);
  const inlineScripts = [...html.matchAll(/<script>([\s\S]*?)<\/script>/g)].map((m) => m[1]);

  if (route === "/") {
    check("/: emits <script type=\"importmap\"> and inline loader", Boolean(importmap && inlineScripts.length > 0), {
      hasImportmap: Boolean(importmap),
      inlineScriptCount: inlineScripts.length,
    });
    const importmapTags = new Set(
      [...integrityPaths].map((src) => scriptToTag.get(src)).filter(Boolean),
    );
    check(
      "/: importmap integrity lists all 7 deferred scripts",
      integrityPaths.size === expectedDeferredAll.size &&
        importmapTags.size === expectedDeferredAll.size &&
        [...expectedDeferredAll].every((tag) => integrityPaths.has(tagToScript.get(tag))),
      {
        integrityCount: integrityPaths.size,
        importmapTags: [...importmapTags].sort(),
      },
    );

    const csp = headersByRoute.get("/")?.get("content-security-policy") || "";
    const mapHash = importmapRaw ? `'sha256-${sha256Base64(importmapRaw)}'` : "";
    const inlineHashes = inlineScripts.map((s) => `'sha256-${sha256Base64(s)}'`);
    check(
      "/: CSP script-src includes SHA-256 hashes for importmap and inline scripts",
      Boolean(mapHash && inlineHashes.length > 0 && csp.includes(mapHash) && inlineHashes.every((h) => csp.includes(h))),
      { mapHash, inlineHashes },
    );
  }

  const usedTags = new Set(
    [...html.matchAll(/<(x-[a-z0-9-]+)(?=[\s>/])/g)]
      .map((m) => m[1])
      .filter((tag) => tagToScript.has(tag)),
  );

  const unexpectedEager = [];
  const eagerTags = new Set();
  for (const src of eagerScripts) {
    const tag = scriptToTag.get(src);
    if (!tag) {
      unexpectedEager.push({ src, reason: "unknown module" });
      continue;
    }
    eagerTags.add(tag);
    if (!usedTags.has(tag)) unexpectedEager.push({ src, tag });
  }

  const deferredUsedTags = new Set();
  const missing = [];
  const duplicated = [];
  for (const tag of usedTags) {
    const inEager = eagerTags.has(tag);
    const inDeferred = integrityPaths.has(tagToScript.get(tag));
    if (inEager && inDeferred) duplicated.push(tag);
    else if (inDeferred) deferredUsedTags.add(tag);
    else if (!inEager) missing.push(tag);
  }

  check(`${route}: no unused eager module scripts`, unexpectedEager.length === 0, unexpectedEager.length ? unexpectedEager : undefined);
  check(`${route}: no missing module scripts (eager or deferred)`, missing.length === 0, missing.length ? missing : undefined);
  check(`${route}: no island loaded both eagerly and deferred`, duplicated.length === 0, duplicated.length ? duplicated : undefined);

  if (expectedCounts.has(route)) {
    const expected = expectedCounts.get(route);
    check(
      `${route}: eager=${expected.eager}, deferred=${expected.deferred}`,
      eagerScripts.length === expected.eager && deferredUsedTags.size === expected.deferred,
      {
        eager: eagerScripts.length,
        eagerTags: [...eagerTags].sort(),
        deferred: deferredUsedTags.size,
        deferredTags: [...deferredUsedTags].sort(),
      },
    );
  }
}

console.log(failed ? `failed: ${failed}` : "passed: 0 NG");
process.exit(failed ? 1 : 0);
