// Languages of the pages outside the book, on the files hermet build writes (tests/book.cjs has the same for the book):
//  - every page's <html lang> is the language of its URL, and its canonical and og:url name that URL
//  - a page in both languages names both in hreflang, links to the other in its header, and has the same headings (id)
//    and the same code samples in both
//  - a page in English only has no hreflang and no link to the other language
//  - a link on a Japanese page goes to the Japanese page where there is one; to a page in English only it says 英語
// The Japanese pages of today are the book's. The checks of a page in both languages start with the first one that
// src/manifest.rs or src/pages/guide.rs gives a Japanese version.
// Exits with status 1 if a check fails.
//
// Usage, in website/ after hermet build:
//   node tests/languages.cjs
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const root = path.resolve(process.argv[2] || path.join(__dirname, "../.hermet/public"));
const origin = "https://hermet.build";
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

let checked = 0, both = 0;
for (const [url, html] of pages) {
  if (isBook(url)) continue;
  const ja = isJapanese(url), base = ja ? english(url) : url;
  checked++;
  assert.equal(html.match(/<html lang="([^"]*)"/)?.[1], ja ? "ja" : "en", `${url}: <html lang>`);
  assert.ok(html.includes(`<link rel="canonical" href="${origin}${url}">`), `${url}: canonical`);
  assert.ok(html.includes(`<meta property="og:url" content="${origin}${url}">`), `${url}: og:url`);
  const alternates = all(html, /<link rel="alternate" hreflang="([^"]+)"/g);
  const header = html.match(/<header>[\s\S]*?<\/header>/)[0];
  const switches = all(header, /<a\b([^>]*\shreflang="[^>]*)>/g);
  if (ja) assert.ok(pages.has(base), `${url}: no English page`);
  if (!pages.has(japanese(base))) {
    assert.deepEqual(alternates, [], `${url}: hreflang on a page in English only`);
    assert.deepEqual(switches, [], `${url}: a link to a language the page is not in`);
    continue;
  }
  assert.deepEqual(alternates, ["en", "ja", "x-default"], `${url}: hreflang`);
  const other = ja ? base : japanese(base);
  assert.ok(switches.length === 1 && switches[0].includes(`href="${other}"`), `${url}: the header's link to ${other}`);
  if (!ja) continue;
  both++;
  const source = pages.get(base);
  const main = (text) => text.match(/<main\b[\s\S]*<\/main>/)[0];
  assert.deepEqual(all(main(html), /\sid="([^"]+)"/g), all(main(source), /\sid="([^"]+)"/g), `${url}: ids`);
  const code = (text) => all(main(text), /<pre\b[^>]*>([\s\S]*?)<\/pre>/g);
  assert.deepEqual(code(html), code(source), `${url}: code samples`);
  assert.notEqual(html.match(/<title>(.*?)<\/title>/)[1], source.match(/<title>(.*?)<\/title>/)[1], `${url}: title`);
}

// The links of every Japanese page, the book's included
let links = 0;
for (const [url, html] of pages) {
  if (!isJapanese(url)) continue;
  for (const [, attributes, words] of html.matchAll(/<a\b([^>]*)>([\s\S]*?)<\/a>/g)) {
    const target = attributes.match(/\shref="([^"#?]+)/)?.[1];
    // A link to the other language has hreflang; a link with no words is the logo
    if (!pages.has(target) || isJapanese(target) || /\shreflang=/.test(attributes)) continue;
    links++;
    assert.ok(!pages.has(japanese(target)), `${url}: links to ${target}, which is in Japanese at ${japanese(target)}`);
    const text = words.replace(/<[^>]*>/g, "").trim();
    assert.ok(!text || /英語/.test(text), `${url}: "${text}" links to ${target}, in English only, and does not say so`);
  }
}
assert.ok(checked > 20 && links > 0, "the pages were read");
console.log(`${checked} pages outside the book, ${both} of them the Japanese version of another; ${links} links from Japanese pages to English ones`);
