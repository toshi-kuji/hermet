// The generated pages of a sample under a base path (Config::base_path; Issue #625), for a sample of static generation:
// builds the site at the root and then under a base path, with nothing changed but `.base_path(…)` in cloudflare.rs,
// and compares what the two builds wrote.
//   1. Both have the same files (the hash in a file's name is of its content, which can have the base path in it)
//   2. Every path of the site in the HTML, in an attribute that takes a URL, is under the base path
//   3. Without that one base path, each page, sitemap.xml and _headers are what they are at the root: the base path is
//      there exactly once. Give a base path that is also a path of the site (/docs for a site with pages at /docs/) to
//      tell a URL that has it from one that only looks like it
//   4. hermet-check-public finds nothing (the files the pages name are there)
//
// Usage, in the sample's folder (hermet and hermet-check-public on PATH): node ../../scripts/check-base-path.mjs /docs
// cloudflare.rs is put back at the end, and the site at the root is built again last.
import { spawnSync } from "node:child_process";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";

const base = process.argv[2];
if (!/^(\/[a-z0-9-]+)+$/.test(base ?? "")) throw new Error("usage: node check-base-path.mjs /<base path>");
let failed = 0;
const check = (name, ok, detail) => {
  if (!ok) failed++;
  console.log(`${ok ? "OK " : "NG "} ${name}${ok ? "" : `: ${JSON.stringify(detail)}`}`);
};
const run = (command, ...args) => {
  const done = spawnSync(command, args, { encoding: "utf8" });
  return { status: done.status, all: `${done.error ?? ""}${done.stdout ?? ""}${done.stderr ?? ""}` };
};

// A hash is of a content that can have the base path in it, and so is the version of a Service Worker
const withoutHashes = (text) => text.replace(/sha256-[A-Za-z0-9+/=]{44}/g, "sha256-…").replace(/(?<![0-9a-f])[0-9a-f]{16}(?![0-9a-f])/g, "…");
const build = () => {
  const built = run("hermet", "build");
  if (built.status !== 0) throw new Error(`hermet build failed: ${built.all.slice(-3000)}`);
  const checked = run("hermet-check-public");
  const files = readdirSync(".hermet/public", { recursive: true, withFileTypes: true })
    .filter((file) => file.isFile())
    .map((file) => `${file.parentPath}/${file.name}`.slice(".hermet/public".length));
  const text = Object.fromEntries(files.filter((file) => /\.html$|^\/sitemap[^/]*\.xml$|^\/_headers$/.test(file)).map((file) => [file, readFileSync(`.hermet/public${file}`, "utf8")]));
  return { checked, names: files.map(withoutHashes).sort(), text };
};

const config = readFileSync("cloudflare.rs", "utf8");
if (!config.includes("Config::new()")) throw new Error("cloudflare.rs has no Config::new()");
let under;
try {
  writeFileSync("cloudflare.rs", config.replaceAll("Config::new()", `Config::new().base_path(${JSON.stringify(base)})`));
  under = build();
} finally {
  writeFileSync("cloudflare.rs", config);
}
const root = build();

check(`the same ${root.names.length} files at / and at ${base}`, JSON.stringify(root.names) === JSON.stringify(under.names), { root: root.names.filter((n) => !under.names.includes(n)), under: under.names.filter((n) => !root.names.includes(n)) });
check("hermet-check-public finds nothing", under.checked.status === 0, under.checked.all.slice(-2000));

// The paths of the site in one page: [the attribute, the URL]
const paths = (html) =>
  [...html.replace(/<script[^>]*>[^]*?<\/script>/g, (all) => all.slice(0, all.indexOf(">") + 1)).matchAll(/\s(href|src|srcset|imagesrcset|action|formaction|poster|data|cite)="([^"]*)"/g)]
    .flatMap(([, name, value]) => (name.endsWith("srcset") ? value.split(/,\s+/).map((one) => [name, one.trim().split(/\s/)[0]]) : [[name, value.trim()]]))
    .filter(([, url]) => /^\/(?!\/)/.test(url));
const pages = Object.keys(root.text).filter((file) => file.endsWith(".html"));
const outside = pages.flatMap((file) => paths(under.text[file] ?? "").filter(([, url]) => !url.startsWith(`${base}/`)).map((found) => [file, ...found]));
const count = pages.reduce((n, file) => n + paths(under.text[file] ?? "").length, 0);
check(`every path in the ${pages.length} pages (${count}) is under ${base}/`, count > 0 && outside.length === 0, outside.slice(0, 10));

// The base path is taken off once, where a URL begins: after a quote, a space, a parenthesis, `=` or the host, and at the
// start of a rule of _headers
const escaped = base.replaceAll("/", "\\/").replaceAll("-", "\\-");
const once = new RegExp(`(?<=^|["'\\s(=]|https:\\/\\/[a-z0-9.-]+)${escaped}(?=\\/)`, "gm");
for (const [file, text] of Object.entries(root.text)) {
  const [expected, found] = [withoutHashes(text), withoutHashes((under.text[file] ?? "").replace(once, "").replaceAll(`return ${JSON.stringify(base)}+`, 'return ""+'))];
  const at = [...expected].findIndex((c, i) => c !== found[i]);
  check(`${file} is the one at the root, with the base path once`, expected === found, { root: expected.slice(Math.max(0, at - 80), at + 120), under: found.slice(Math.max(0, at - 80), at + 120) });
}
console.log(failed ? `\n${failed} failed` : "\nall passed");
process.exitCode = failed ? 1 : 0;
