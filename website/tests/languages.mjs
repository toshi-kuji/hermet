// Languages of the pages outside the book, on the files hermet build writes (tests/book.mjs has the same for the book):
//  - every page is in both languages
//  - every page's <html lang> is the language of its URL, and its canonical and og:url name that URL
//  - the sharing image and its alternative text match the language of the page
//  - a page names both languages in hreflang, links to the other in its header, and has the same headings (id)
//    and the same code samples, apart from their comments and the labels of diagrams, in both
//  - a link on a Japanese page goes to a Japanese page
// Exits with status 1 if a check fails.
//
// Usage, in website/ after hermet build:
//   node tests/languages.mjs
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";

const root = path.resolve(process.argv[2] || path.join(import.meta.dirname, "../.hermet/public"));
const origin = "https://hermet.build";
const version = fs.readFileSync(path.join(import.meta.dirname, "../Cargo.toml"), "utf8").match(/^version = "([^"]+)"/m)?.[1];
assert.ok(version, "website/Cargo.toml version");
const pages = new Map(); // URL path -> HTML
for (const file of fs.readdirSync(root, { recursive: true })) {
  if (!file.endsWith(".html")) continue;
  const url = "/" + file.split(path.sep).join("/").replace(/(^|\/)index\.html$/, "$1").replace(/\.html$/, "");
  pages.set(url, fs.readFileSync(path.join(root, file), "utf8"));
}
const isJapanese = (url) => url === "/ja" || url.startsWith("/ja/");
const isBook = (url) => /^(\/ja)?\/book\//.test(url);
const japanese = (url) => (url === "/" ? "/ja" : "/ja" + url);
const english = (url) => url.slice(3) || "/";
const all = (html, pattern) => Array.from(html.matchAll(pattern), (match) => match[1]);

for (const image of ["og-en.png", "og-ja.png"]) {
  const png = fs.readFileSync(path.join(root, image));
  assert.equal(png.toString("ascii", 1, 4), "PNG", image);
  assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [1200, 630], image);
}

let checked = 0, both = 0, englishLinks = 0, guideFooters = 0;
for (const [url, html] of pages) {
  if (isBook(url)) continue;
  const ja = isJapanese(url), base = ja ? english(url) : url;
  checked++;
  assert.equal(html.match(/<html lang="([^"]*)"/)?.[1], ja ? "ja" : "en", `${url}: <html lang>`);
  assert.ok(html.includes(`<link rel="canonical" href="${origin}${url}">`), `${url}: canonical`);
  assert.ok(html.includes(`<meta property="og:url" content="${origin}${url}">`), `${url}: og:url`);
  const image = ja ? "og-ja.png" : "og-en.png";
  assert.deepEqual(all(html, /<meta property="og:image" content="([^"]+)"/g), [origin + "/" + image], url);
  const alt = html.match(/<meta property="og:image:alt" content="([^"]+)"/)?.[1];
  assert.match(alt, ja ? /RustでWebサイトを作る/ : /Build websites with Rust/, url);
  const alternates = all(html, /<link rel="alternate" hreflang="([^"]+)"/g);
  const header = html.match(/<header>[\s\S]*?<\/header>/)[0];
  const switches = all(header, /<a\b([^>]*\shreflang="[^>]*)>/g);
  assert.ok(pages.has(base) && pages.has(japanese(base)), `${base}: in both languages`);
  assert.deepEqual(alternates, ["en", "ja", "x-default"], `${url}: hreflang`);
  const other = ja ? base : japanese(base);
  assert.ok(switches.length === 1 && switches[0].includes(`href="${other}"`), `${url}: the header's link to ${other}`);
  if (base === "/guide" || base.startsWith("/guide/")) {
    const footer = html.match(/<footer\b[\s\S]*?<\/footer>/)?.[0] ?? "";
    const expected = ` (version ${version})`;
    assert.ok(footer.includes(expected), `${url}: guide footer is missing "${expected}"`);
    guideFooters++;
  }
  if (!ja) continue;
  both++;
  const source = pages.get(base);
  const main = (text) => text.match(/<main\b[\s\S]*<\/main>/)[0];
  assert.deepEqual(all(main(html), /\sid="([^"]+)"/g), all(main(source), /\sid="([^"]+)"/g), `${url}: ids`);
  // The comments are in Japanese: "// ", "/// ", "# " or "/* " at the start of a line or after a space, with the highlighter's span or not
  const comment = /(^|\s|>)(?:(?:\/\/\/?|#) [^\n<]*|\/\* .*?\*\/)/gm;
  // A character can be written in two ways: { is &#123; in the source of a chapter
  const decoded = (text) => text.replace(/&#(\d+);/g, (_, number) => ({ 38: "&amp;", 60: "&lt;", 62: "&gt;" })[number] ?? String.fromCodePoint(number)).replaceAll("&quot;", '"');
  const code = (text) => all(main(text), /<pre\b[^>]*>([\s\S]*?)<\/pre>/g).map((sample) => decoded(sample).replace(comment, "$1"));
  // A diagram (doc-diagram) has its labels in Japanese: its lines, arrows and paths are compared
  const diagram = /<x-code class="doc-code doc-diagram"[^>]*>(?:<span class="doc-file">[^<]*<\/span>)?([\s\S]*?)<\/x-code>/g;
  const parts = (text) => all(main(text), diagram).map((sample) => decoded(sample.replace(/<[^>]+>/g, "")).match(/[│├└─↓←→\n]|[\w.\-/]*[\w-](?:\/|\.(?:rs|html|md|css|ico|txt|woff2|png))/g));
  assert.deepEqual(parts(html), parts(source), `${url}: diagrams`);
  const samples = (text) => code(text.replace(diagram, ""));
  assert.deepEqual(samples(html), samples(source), `${url}: code samples`);
  assert.notEqual(html.match(/<title>(.*?)<\/title>/)[1], source.match(/<title>(.*?)<\/title>/)[1], `${url}: title`);
  for (const [, attributes, label] of main(html).matchAll(/<a\b([^>]*)>([\s\S]*?)<\/a>/g)) {
    const href = attributes.match(/\shref="([^"]+)"/)?.[1] ?? "";
    if (!/^https:\/\/github\.com\/toshi-kuji\/hermet(?:\/blob\/main\/README\.md)?#/.test(href)) continue;
    const text = label.replace(/<[^>]+>/g, "").trim();
    if (/[A-Za-z]/.test(text) && !/[\u3040-\u30ff\u4e00-\u9fff]/.test(text)) {
      englishLinks++;
      assert.ok(/\slang="en"/.test(attributes), `${url}: English-labeled link "${text}" is missing lang="en"`);
    }
  }
}

// The links of every Japanese page, the book's included
let links = 0;
for (const [url, html] of pages) {
  if (!isJapanese(url)) continue;
  for (const [, attributes] of html.matchAll(/<a\b([^>]*)>/g)) {
    const target = attributes.match(/\shref="([^"#?]+)/)?.[1];
    // The link to the same page in the other language has hreflang
    if (!pages.has(target) || /\shreflang=/.test(attributes)) continue;
    links++;
    assert.ok(isJapanese(target), `${url}: links to ${target}, which is in Japanese at ${japanese(target)}`);
  }
}
assert.ok(both > 20 && links > 0 && englishLinks > 0 && guideFooters > 0, "the pages were read");
console.log(`${checked} pages outside the book, ${both} of them in Japanese; ${links} links from Japanese pages to Japanese ones; ${englishLinks} English-labeled README links with lang="en"; ${guideFooters} guide footers with version ${version}`);
