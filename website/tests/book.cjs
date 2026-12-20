// Check the actual files produced by hermet build against both manuscripts.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const read = (file) => fs.readFileSync(path.join(__dirname, "..", ".hermet/public", file), "utf8");
const sitemap = read("sitemap.xml");
const rules = read("_headers").split("\n").filter(line => line.startsWith("/"));
assert.ok(rules.length <= 100, rules.length + " header rules");
assert.match(read("index.html"), /<a [^>]*href="\/book\/" target="_blank" rel="noopener">Book /);
assert.ok(!fs.existsSync(path.join(__dirname, "../.hermet/public/ja/index.html")));

for (const file of ["index.html", "guide.html", "guide/pages.html", "faq.html"]) {
  assert.ok(read(file).includes('property="og:image" content="https://hermet.build/og.png"'), file);
}
assert.ok(read("guide.html").includes('href="/book/"'), "guide.html links to /book/");
assert.ok(read("guide.html").includes('href="/ja/book/"'), "guide.html links to /ja/book/");

for (const [lang, root, other, alternate] of [["en", "/book/", "ja", "/ja/book/"], ["ja", "/ja/book/", "en", "/book/"]]) {
  const image = "og-book-" + lang + ".png";
  const png = fs.readFileSync(path.join(__dirname, "../.hermet/public", image));
  assert.equal(png.toString("ascii", 1, 4), "PNG");
  assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [1200, 630], image);
  const toc = fs.readFileSync(path.join(__dirname, "../../docs/beginners-book", lang, "contents.md"), "utf8");
  const sections = Array.from(toc.matchAll(/^- \[.*?\]\(([^)]+)\.md\)/gm), m => m[1] + "/");
  assert.ok(sections.length > 0);
  const pages = ["", ...sections];
  const urls = pages.map(page => root + page);
  // In 5-6 the headings teach the spellings &lt;, &gt; and &amp; themselves.
  const escaping = read(root + "chapter-05/05-06/index.html");
  const references = Array.from(escaping.matchAll(/<h2\b[^>]*>(.*?)<\/h2>/gs), heading =>
    Array.from(heading[1].matchAll(/<code>(&amp;(?:lt|gt|amp);)<\/code>/g), code => code[1])
  ).filter(group => group.length);
  assert.deepEqual(references, [["&amp;lt;", "&amp;gt;", "&amp;amp;"], ["&amp;lt;"]], root + "chapter-05/05-06/");

  for (const [index, page] of pages.entries()) {
    const url = urls[index];
    const html = read(url + "index.html");
    assert.ok(html.includes(`<html lang="${lang}" dir="ltr">`), url);
    assert.ok(html.includes(`href="${alternate + page}" lang="${other}" hreflang="${other}"`), url);
    assert.ok(html.includes(`rel="canonical" href="https://hermet.build${url}"`), url);
    const head = html.slice(0, html.indexOf("</head>"));
    const meta = new Map(Array.from(head.matchAll(/<meta (?:property|name)="([^"]+)" content="([^"]*)">/g), m => [m[1], m[2]]));
    assert.equal(meta.get("og:site_name"), "Hermet", url);
    assert.equal(meta.get("og:type"), index === 0 ? "website" : "article", url);
    assert.equal(meta.get("og:url"), "https://hermet.build" + url, url);
    assert.equal(meta.get("og:title"), head.match(/<title>(.*?)<\/title>/)[1], url);
    assert.equal(meta.get("og:locale"), lang === "ja" ? "ja_JP" : "en_US", url);
    assert.match(meta.get("description"), lang === "ja" ? /書店/ : /bookstore/, url);
    assert.equal(meta.get("og:description"), meta.get("description"), url);
    assert.equal(meta.get("og:image"), "https://hermet.build/" + image, url);
    assert.equal(meta.get("og:image:width"), "1200", url);
    assert.equal(meta.get("og:image:height"), "630", url);
    assert.match(meta.get("og:image:alt"), lang === "ja" ? /ひだまり書店/ : /Hidamari Books/, url);
    assert.equal(meta.get("twitter:card"), "summary_large_image", url);
    assert.ok(sitemap.includes(`<loc>https://hermet.build${url}</loc>`), url);
    assert.ok(html.includes(`href="${root}#contents"`), url);
    if (index === 0) {
      assert.ok(html.includes('id="contents"'));
      for (const vol of ["vol-1", "vol-2", "vol-3"]) {
        assert.ok(html.includes(`id="${vol}"`), url + " " + vol);
      }
      assert.ok(html.includes(`href="${root}appendices/k/"`), url + " appendix k shortcut");
      assert.ok(html.includes('href="/guide"'), url + " guide shortcut");
      assert.ok(html.includes(`class="bk-button" href="${urls[1]}"`));
      const links = Array.from(html.matchAll(/class="bk-section" href="([^"]+)"/g), m => m[1]);
      assert.deepEqual(links, urls.slice(1));
    } else {
      assert.ok(html.includes(`href="${url}" aria-current="page"`), url);
      for (const [rel, target] of [["prev", urls[index - 1]], ["next", urls[index + 1]]]) {
        const link = html.match(new RegExp(`href="([^"]+)" rel="${rel}"`));
        assert.equal(link?.[1], target, url + " " + rel);
      }
    }
  }
  console.log(`${lang} book verified, ${urls.length} pages, ${rules.length} site header rules`);
}
