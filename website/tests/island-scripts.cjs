// Regression check for Client Island script scoping and lazy loading across prerendered website pages.
// Inspects website/.hermet/public/ after `hermet build` and verifies that:
//  - every eager <script type="module" src="/assets/..."> tag defines a custom element used in that page's HTML
//  - the CSP-hashed <script type="importmap"> and inline loader register every deferred Client Island script
//    and their SHA-256 hashes appear in _headers script-src
//  - every custom element <x-...> rendered in a page is covered by either an eager module script or a deferred
//    entry in both the importmap and the inline loader (no missing scripts, no duplicate eager+deferred scripts)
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

const parseLoaderMap = (loader, varName) => {
  const re = new RegExp(`\\b${varName}=new Map\\(\\[([^\\]]*(?:\\][^\\]]*)*?)\\]\\)`);
  // Match `v=new Map([["x-foo","/assets/..."],...])` up to `])`
  const startToken = `${varName}=new Map([`;
  const start = loader.indexOf(startToken);
  if (start === -1) return new Map();
  const end = loader.indexOf("])", start + startToken.length);
  if (end === -1) return new Map();
  const body = loader.slice(start + startToken.length, end);
  const out = new Map();
  for (const m of body.matchAll(/\["(x-[a-z0-9-]+)","(\/assets\/[^"]+\.js)"\]/g)) {
    out.set(m[1], m[2]);
  }
  return out;
};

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

check("found all 24 prerendered HTML pages", htmlFiles.length === 24, htmlFiles.length);

const routeFor = (file) => {
  const rel = path.relative(publicDir, file).replace(/\\/g, "/");
  if (rel === "index.html") return "/";
  return "/" + rel.replace(/\.html$/, "");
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

  // Inline loader script emitted right after importmap
  const loaderMatch = html.match(/<script>(\(\(\)=>\{[\s\S]*?\}\)\(\))<\/script>/);
  const loaderRaw = loaderMatch ? loaderMatch[1] : null;
  const visibleMap = loaderRaw ? parseLoaderMap(loaderRaw, "v") : new Map();
  const mediaMap = loaderRaw ? parseLoaderMap(loaderRaw, "q") : new Map();
  const deferredTagToScript = new Map([...visibleMap, ...mediaMap]);

  if (route === "/") {
    check("/: emits <script type=\"importmap\"> and inline loader", Boolean(importmap && loaderRaw), {
      hasImportmap: Boolean(importmap),
      hasLoader: Boolean(loaderRaw),
    });
    check(
      "/: importmap integrity and inline loader list all 7 deferred scripts",
      integrityPaths.size === expectedDeferredAll.size &&
        deferredTagToScript.size === expectedDeferredAll.size &&
        [...expectedDeferredAll].every((tag) => {
          const src = deferredTagToScript.get(tag);
          return src && src === tagToScript.get(tag) && integrityPaths.has(src);
        }),
      {
        integrityCount: integrityPaths.size,
        loaderTags: [...deferredTagToScript.keys()].sort(),
      },
    );
    check(
      "/: inline loader configures x-outline with media (min-width: 1320px)",
      Boolean(loaderRaw && loaderRaw.includes('"x-outline":"(min-width: 1320px)"')),
    );

    const csp = headersByRoute.get("/")?.get("content-security-policy") || "";
    const mapHash = importmapRaw ? `'sha256-${sha256Base64(importmapRaw)}'` : "";
    const loaderHash = loaderRaw ? `'sha256-${sha256Base64(loaderRaw)}'` : "";
    check(
      "/: CSP script-src includes SHA-256 hashes for importmap and inline loader",
      Boolean(mapHash && loaderHash && csp.includes(mapHash) && csp.includes(loaderHash)),
      { mapHash, loaderHash },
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
    const deferredSrc = deferredTagToScript.get(tag);
    const inDeferred = Boolean(deferredSrc && deferredSrc === tagToScript.get(tag) && integrityPaths.has(deferredSrc));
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
