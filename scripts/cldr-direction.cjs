#!/usr/bin/env node
// Writes the table of text direction that `#[derive(hermet::Locale)]` reads at compile time (Issue #302), from
// Unicode CLDR: crates/hermet-macros/src/cldr_direction.rs, and the license notice that goes with it,
// crates/hermet-macros/LICENSE-UNICODE.
//
//   npm pack cldr-core@49.0.0
//   node scripts/cldr-direction.cjs cldr-core-49.0.0.tgz
//
// Run by hand when CLDR is moved to a newer version (change VERSION and INTEGRITY below, from `npm view
// cldr-core@<version> dist.integrity`). A build never runs it and never reaches the network: the table is in the
// repository. The same package always gives the same two files (sorted, with no date in them).
//
// What is taken: the scripts written right to left (scriptMetadata.json, rtl = YES), the languages whose likely script
// is one of them (supplemental/likelySubtags.json, a language alone), and the language-region pairs whose likely script
// has the other direction than the language alone. Nothing else of CLDR goes into the macro, and nothing goes into a
// site's Wasm but the direction the macro decided for each of the site's languages.
"use strict";

const fs = require("fs");
const os = require("os");
const path = require("path");
const crypto = require("crypto");
const { execFileSync } = require("child_process");

const VERSION = "49.0.0";
const INTEGRITY = "sha512-2Z2dYeDO95AbKIG9dIUdZy6DD4f0hhHjTYnaHZj/9JTQ82pX5EsJlCs2BXPWi4vd1d98MwotOivh4Uthxwri4A==";
const ROOT = path.join(__dirname, "..");
const TABLE = path.join(ROOT, "crates/hermet-macros/src/cldr_direction.rs");
const NOTICE = path.join(ROOT, "crates/hermet-macros/LICENSE-UNICODE");

function fail(message) {
  console.error(`cldr-direction: ${message}`);
  process.exit(1);
}

const tarball = process.argv[2];
if (!tarball || process.argv.length > 3) {
  fail(`usage: node scripts/cldr-direction.cjs cldr-core-${VERSION}.tgz (made by npm pack cldr-core@${VERSION})`);
}
const bytes = fs.readFileSync(tarball);
const integrity = "sha512-" + crypto.createHash("sha512").update(bytes).digest("base64");
if (integrity !== INTEGRITY) {
  fail(`${tarball} is not cldr-core ${VERSION} as published: its sha512 is ${integrity}, expected ${INTEGRITY}`);
}
const dir = fs.mkdtempSync(path.join(os.tmpdir(), "cldr-direction-"));
try {
  execFileSync("tar", ["-xzf", path.resolve(tarball), "-C", dir]);
  const read = (name) => JSON.parse(fs.readFileSync(path.join(dir, "package", name), "utf8"));
  const pkg = read("package.json");
  const likely = read("supplemental/likelySubtags.json").supplemental;
  const scripts = read("scriptMetadata.json").scriptMetadata;
  const license = fs.readFileSync(path.join(dir, "package/LICENSE"), "utf8");
  if (pkg.name !== "cldr-core" || pkg.version !== VERSION) {
    fail(`the package is ${pkg.name} ${pkg.version}, expected cldr-core ${VERSION}`);
  }
  const cldr = likely.version._cldrVersion;
  const unicode = likely.version._unicodeVersion;
  write(cldr, unicode, likely.likelySubtags, scripts, license);
} finally {
  fs.rmSync(dir, { recursive: true, force: true });
}

function write(cldr, unicode, likelySubtags, scripts, license) {
  const byCode = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
  const rtlScripts = Object.keys(scripts).filter((s) => scripts[s].rtl === "YES").sort(byCode);
  const isRtl = (script) => rtlScripts.includes(script);
  // The likely script of a key: the second subtag of its value (`ar` -> `ar-Arab-EG`)
  const scriptOf = (value) => {
    const script = value.split("-")[1];
    if (!/^[A-Z][a-z]{3}$/.test(script)) fail(`a likely subtag without a script: ${value}`);
    return script;
  };
  const languages = new Map();
  const pairs = [];
  for (const [key, value] of Object.entries(likelySubtags)) {
    const parts = key.split("-");
    if (parts[0] === "und") continue; // no language: not used for the direction (a tag of a site has a language)
    if (parts.length === 1) languages.set(key, scriptOf(value));
    else if (parts.length === 2 && /^([A-Z]{2}|[0-9]{3})$/.test(parts[1])) pairs.push([parts[0], parts[1], scriptOf(value)]);
  }
  const rtlLanguages = [...languages].filter(([, script]) => isRtl(script)).map(([language]) => language).sort(byCode);
  // A pair is kept only where its direction differs from the language alone (a language CLDR does not list is left to right)
  const regions = pairs
    .filter(([language, , script]) => isRtl(script) !== isRtl(languages.get(language)))
    .map(([language, region, script]) => [language, region, isRtl(script)])
    .sort((a, b) => byCode(a[0], b[0]) || byCode(a[1], b[1]));

  // The license notice: the copyright line, and the Unicode License v3 that covers the data
  const copyright = license.split("\n").find((line) => line.startsWith("Copyright ©"));
  const start = license.indexOf("NOTICE TO USER");
  if (!copyright || start < 0 || !license.includes("SPDX-License-Identifier: Unicode-3.0")) {
    fail("the package's LICENSE is not the Unicode License v3 this script knows: read it before using the data");
  }
  const notice = `UNICODE LICENSE V3\n\nCOPYRIGHT AND PERMISSION NOTICE\n\n${copyright}\n\n${license.slice(start).trimEnd()}\n`;

  const list = (items, indent) => {
    const lines = [];
    let line = "";
    for (const item of items) {
      if (line && (indent + line + item).length > 116) {
        lines.push(indent + line.trimEnd());
        line = "";
      }
      line += item + ", ";
    }
    if (line) lines.push(indent + line.trimEnd());
    return lines.join("\n");
  };
  const quoted = (items) => items.map((item) => `"${item}"`);
  const out = `// Generated by scripts/cldr-direction.cjs from Unicode CLDR. Do not edit: regenerate it.
//
// Source: the npm package cldr-core ${VERSION} (CLDR ${cldr}, Unicode ${unicode}), from its files
// supplemental/likelySubtags.json and scriptMetadata.json. Its integrity (npm view cldr-core@${VERSION} dist.integrity):
// ${INTEGRITY}
// Regenerate: npm pack cldr-core@${VERSION} && node scripts/cldr-direction.cjs cldr-core-${VERSION}.tgz
//
// The data is Unicode's, under the Unicode License v3 (crates/hermet-macros/LICENSE-UNICODE):
${notice.trimEnd().split("\n").map((line) => ("// " + line).trimEnd()).join("\n")}

/// The version of CLDR the table is made from.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const CLDR_VERSION: &str = "${cldr}";

/// The scripts written right to left (scriptMetadata.json: \`"rtl": "YES"\`), sorted.
pub(crate) const RTL_SCRIPTS: &[&str] = &[
${list(quoted(rtlScripts), "    ")}
];

/// The languages whose likely script, for the language alone, is written right to left (likelySubtags.json), sorted.
pub(crate) const RTL_LANGUAGES: &[&str] = &[
${list(quoted(rtlLanguages), "    ")}
];

/// A language with a region whose likely script has the other direction than the language alone: (language, region,
/// right to left), sorted.
pub(crate) const REGIONS: &[(&str, &str, bool)] = &[
${list(regions.map(([language, region, rtl]) => `("${language}", "${region}", ${rtl})`), "    ")}
];
`;
  fs.writeFileSync(TABLE, out);
  // The table is formatted as the rest of the repository is (the edition is that of crates/hermet-macros/Cargo.toml)
  execFileSync("rustfmt", ["--edition", "2021", TABLE], { stdio: "inherit" });
  fs.writeFileSync(NOTICE, notice);
  console.log(`wrote ${path.relative(ROOT, TABLE)} (CLDR ${cldr}: ${rtlScripts.length} scripts, ${rtlLanguages.length} languages, ${regions.length} regions) and ${path.relative(ROOT, NOTICE)}`);
}
