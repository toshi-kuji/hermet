// Check the actual files produced by hermet build against both manuscripts.
const assert = require("node:assert/strict");
const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const publicDir = path.join(__dirname, "..", ".hermet/public");
const read = (file) => fs.readFileSync(path.join(publicDir, file), "utf8");
const sitemap = read("sitemap.xml");
const headersText = read("_headers");
const rules = headersText.split("\n").filter(line => line.startsWith("/"));
assert.ok(rules.length <= 100, rules.length + " header rules");
assert.ok(!fs.existsSync(path.join(publicDir, "figures")), "legacy unhashed figures/ directory must not be emitted");

// Parse _headers rules and resolve headers for any path using Cloudflare's wildcard matching.
const headerBlocks = [];
for (const rawLine of headersText.split(/\r?\n/)) {
  const line = rawLine.trim();
  if (!line || line.startsWith("#")) continue;
  if (rawLine.startsWith("/") || /^https?:\/\//.test(rawLine)) {
    headerBlocks.push({ pattern: line, headers: [] });
  } else if (headerBlocks.length) {
    const idx = line.indexOf(":");
    if (line.startsWith("!")) {
      headerBlocks[headerBlocks.length - 1].headers.push({ unset: line.slice(1).trim().toLowerCase() });
    } else if (idx !== -1) {
      headerBlocks[headerBlocks.length - 1].headers.push({
        name: line.slice(0, idx).trim().toLowerCase(),
        value: line.slice(idx + 1).trim(),
      });
    }
  }
}
const matchesHeaderPattern = (pattern, pathname) => {
  if (!pattern.startsWith("/")) return false;
  const escaped = pattern.replace(/[.+?^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*");
  return new RegExp(`^${escaped}$`).test(pathname);
};
const resolveHeaders = (pathname) => {
  const resolved = new Map();
  for (const block of headerBlocks) {
    if (!matchesHeaderPattern(block.pattern, pathname)) continue;
    for (const entry of block.headers) {
      if (entry.unset) resolved.delete(entry.unset);
      else resolved.set(entry.name, entry.value);
    }
  }
  return resolved;
};
const sampleFigureHeaders = resolveHeaders("/assets/figures/en-1-3.0123456789abcdef.svg");
assert.equal(
  sampleFigureHeaders.get("cache-control"),
  "public, max-age=31536000, immutable",
  "_headers must serve /assets/figures/*.svg with 1-year immutable Cache-Control via /assets/*",
);
assert.equal(
  sampleFigureHeaders.get("content-security-policy"),
  "default-src 'none'; style-src 'unsafe-inline'; sandbox",
  "_headers must keep the /*.svg CSP rule on /assets/figures/*.svg",
);
assert.equal(
  sampleFigureHeaders.get("x-content-type-options"),
  "nosniff",
  "_headers must set X-Content-Type-Options: nosniff on /assets/figures/*.svg",
);
assert.ok(
  !headerBlocks.some(block => block.pattern.includes("figures")),
  "_headers must reuse /assets/* without adding a dedicated figures rule",
);
assert.match(read("index.html"), /<a [^>]*href="\/book\/" target="_blank" rel="noopener">Book /);
assert.ok(!fs.existsSync(path.join(__dirname, "../.hermet/public/ja/index.html")));

for (const file of ["index.html", "guide.html", "guide/pages.html", "faq.html"]) {
  assert.ok(read(file).includes('property="og:image" content="https://hermet.build/og.png"'), file);
}
const hrefs = html => Array.from(html.matchAll(/<a\b[^>]*\shref="([^"]+)"/g), m => m[1]);
// A manually published 0.12 site predates the book's release tag.
const manifest = fs.readFileSync(path.join(__dirname, "../Cargo.toml"), "utf8");
const bookRef = /^version = "0\.12\./m.test(manifest) ? "82b4394580755cfeab1a8d6c4958af5a321e04d4" : "v0.14.0";
// Each example mentioned in prose needs a link on that page. Repeated paths
// and paths in commands do not each need their own link.
function checkExamples(html, ref, page) {
  const prose = html.replace(/<pre\b[^>]*>.*?<\/pre>/gs, "");
  const linked = new Set();
  // Validate destinations independently of the text a reader clicks.
  for (const href of hrefs(prose)) {
    const match = href.match(/^https:\/\/github\.com\/toshi-kuji\/hermet\/(tree|blob)\/([^/]+)\/(examples\/[^?#]+)/);
    if (!match) continue;
    const [, kind, revision, sample] = match;
    const target = fs.statSync(path.join(__dirname, "../..", sample), { throwIfNoEntry: false });
    assert.ok(target, page + " links to a missing path: " + sample);
    assert.equal(kind, target.isDirectory() ? "tree" : "blob", page + " " + href);
    assert.equal(revision, ref, page + " " + href);
    linked.add(sample);
  }
  for (const [, sample] of prose.matchAll(/<code>(?:hermet\/)?(examples\/[\w./-]+)<\/code>/g)) {
    assert.ok(linked.has(sample), page + " missing link to " + sample);
  }
}
for (const file of fs.readdirSync(path.join(__dirname, "../.hermet/public/guide"))) {
  if (file.endsWith(".html")) checkExamples(read("guide/" + file), "main", file);
}

// The header also links to the book. Only count links inside the new note.
const note = read("guide.html").match(/<p\b[^>]*\bdata-book-note\b[^>]*>.*?<\/p>/s)?.[0];
assert.ok(note, "Guide book note");
assert.deepEqual(hrefs(note), ["/book/", "/ja/book/"]);
const japanese = note.match(/<a\b[^>]*href="\/ja\/book\/"[^>]*>/)?.[0];
assert.match(japanese, / lang="ja"/);
assert.match(japanese, / hreflang="ja"/);

const diagrams = fs.readFileSync(path.join(__dirname, "../src/pages/book/diagrams.txt"), "utf8").trim().split(/\s+/);
const illustrated = [
  "1-11", "1-18", "1-19", "1-20", "1-21", "1-22",
  "10-12", "10-13", "11-5", "13-3", "29-9", "33-3", "34-1",
];
const emittedHashedFiles = new Set();
for (const [lang, root, other, alternate] of [["en", "/book/", "ja", "/ja/book/"], ["ja", "/ja/book/", "en", "/book/"]]) {
  const seen = new Set();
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
    // Each page names both languages for search engines, and the English page as the default
    const languages = [...html.split("</head>")[0].matchAll(/<link rel="alternate" hreflang="([^"]+)" href="([^"]+)">/g)].map((m) => [m[1], m[2]]);
    const english = "https://hermet.build/book/" + page;
    assert.deepEqual(languages, [["en", english], ["ja", "https://hermet.build/ja/book/" + page], ["x-default", english]], url);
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
    const header = html.match(/<header class="bk-head">([\s\S]*?)<\/header>/)[1];
    const links = [...header.matchAll(/<a\b[^>]*href="([^"]+)"[^>]*>([\s\S]*?)<\/a>/g)];
    assert.deepEqual(links.map(link => link[1]), ["/", root, root + "#contents", alternate + page], url);
    assert.equal(links[0][2].match(/alt="Hermet"/g)?.length, 2, url);
    assert.equal(links[1][2], "Beginner’s Book", url);
    assert.ok(!html.includes('aria-current="false"'), url + ' has aria-current="false"');
    const landmarks = Array.from(html.matchAll(/<(nav|aside)\b([^>]*)>/g), m => ({
      tag: m[1],
      label: m[2].match(/\baria-label="([^"]+)"/)?.[1] || "",
      labelledby: m[2].match(/\baria-labelledby="([^"]+)"/)?.[1] || "",
    }));
    assert.ok(landmarks.length > 0, url + " landmarks");
    for (const landmark of landmarks) {
      assert.ok(landmark.label.trim() || landmark.labelledby.trim(), `${url} unnamed <${landmark.tag}>`);
    }
    if (index === 0) {
      const preloadLinks = Array.from(head.matchAll(/<link\b[^>]*\brel="preload"[^>]*>/g), m => m[0]);
      const coverPreloads = preloadLinks.filter(tag => tag.includes("hidamari"));
      assert.equal(coverPreloads.length, 1, url + " cover preload link");
      const coverPreload = coverPreloads[0];
      assert.match(coverPreload, /\bas="image"/, url + " cover preload as=image");
      assert.match(coverPreload, /\btype="image\/svg\+xml"/, url + " cover preload type");
      assert.match(coverPreload, /\bfetchpriority="high"/, url + " cover preload fetchpriority");
      assert.doesNotMatch(coverPreload, /\bcrossorigin\b/, url + " cover preload must omit crossorigin");
      const preloadHref = coverPreload.match(/\bhref="([^"]+)"/)?.[1];
      assert.match(preloadHref, /^\/static\/img\/hidamari\.[0-9a-f]{16}\.svg$/, url + " cover preload hashed URL");
      const hero = html.match(/<section class="bk-hero">[\s\S]*?<\/section>/)?.[0];
      assert.ok(hero, url + " cover hero section");
      const heroImg = hero.match(/<img\b[^>]*>/)?.[0];
      assert.ok(heroImg, url + " cover hero img");
      assert.equal(heroImg.match(/\bsrc="([^"]+)"/)?.[1], preloadHref, url + " hero img src must match preload href");
      assert.match(heroImg, /\bwidth="540"/, url + " hero img width");
      assert.match(heroImg, /\bheight="360"/, url + " hero img height");
      assert.match(heroImg, /\balt=""/, url + " hero img alt");
      assert.match(heroImg, /\bfetchpriority="high"/, url + " hero img fetchpriority");

      const labels = landmarks.map(l => l.label || l.labelledby);
      assert.equal(new Set(labels).size, labels.length, url + " duplicate landmark labels");
      assert.ok(html.includes('id="contents"'));
      // The regular contents already link to Appendix K.
      const routes = html.match(/<nav class="bk-routes"[^>]*>.*?<\/nav>/s)?.[0];
      assert.ok(routes, url + " reading routes");
      assert.deepEqual(hrefs(routes), [
        urls[1], "#vol-2", root + "appendices/k/", root + "chapter-10/10-01/",
        root + "chapter-02/02-01/", "/guide",
      ], url + " reading routes");

      assert.match(routes, /<a href="\/guide" hreflang="en">/, url + " Guide language");

      // The volume headings belong before Parts 1, 4 and 7. Appendices stand alone.
      const outline = Array.from(html.matchAll(/id="(vol-\d+)"|<h([34])\b/g), m => m[1] || "h" + m[2]);
      assert.deepEqual(outline, [
        "vol-1", "h3", "h4", "h4", "h4",
        "vol-2", "h3", "h4", "h4", "h4",
        "vol-3", "h3", "h4", "h4", "h4", "h3",
      ], url + " volume and part headings");
      assert.ok(html.includes(`class="bk-button" href="${urls[1]}"`));
      const links = Array.from(html.matchAll(/class="bk-section" href="([^"]+)"/g), m => m[1]);
      assert.deepEqual(links, urls.slice(1));
    } else {
      assert.doesNotMatch(head, /<link\b[^>]*\brel="preload"[^>]*hidamari[^>]*>/, url + " non-cover page must not preload hidamari");
      const body = html.match(/<article>.*?<\/article>/s)?.[0];
      assert.ok(body, url);
      checkExamples(body, bookRef, url);
      const parseViewBox = (svg, file) => {
        const match = svg.match(/<svg\b[^>]*\bviewBox="([^"]+)"/);
        assert.ok(match, file + " viewBox");
        const parts = match[1].trim().split(/\s+/);
        assert.equal(parts.length, 4, file + " viewBox parts");
        return [parts[2], parts[3]];
      };
      const checkSvg = (file, isArt) => {
        const match = file.match(/^(.+)\.([0-9a-f]{16})\.svg$/);
        assert.ok(match, url + " expected 16-hex content hash in " + file);
        const [, stem, hash] = match;
        const canonical = stem + ".svg";
        assert.ok(stem.startsWith(lang + "-"), url + " " + file);
        assert.ok(!seen.has(canonical), "duplicate figure " + canonical);
        seen.add(canonical);
        emittedHashedFiles.add(file);
        const bytes = fs.readFileSync(path.join(publicDir, "assets/figures", file));
        const actualHash = crypto.createHash("sha256").update(bytes).digest("hex").slice(0, 16);
        assert.equal(hash, actualHash, file + " content hash mismatch");
        const svg = bytes.toString("utf8");
        if (isArt) {
          const source = fs.readFileSync(path.join(__dirname, "../art/figures", canonical), "utf8");
          assert.equal(svg, source, file + " artwork in the rendered site");
        }
        assert.ok(svg.includes(`lang="${lang}"`), file);
        assert.match(svg, /prefers-color-scheme:\s*dark/, file);
        assert.doesNotMatch(svg, /<script\b|<foreignObject\b|\bhref=/i, file);
        return svg;
      };
      // No article may emit legacy /figures/ paths, a standalone -small.<hash>.svg <img>, or two <img> tags for one illustrated figure.
      assert.doesNotMatch(body, /\b(?:src|srcset)="\/figures\//, url + " must not reference legacy unhashed /figures/ paths");
      assert.doesNotMatch(body, /<img\b[^>]*\bsrc="\/assets\/figures\/[^"]+-small\.[0-9a-f]{16}\.svg"/, url + " must not emit -small.svg as <img>");
      const picturePattern = /<div><picture><source media="\(max-width: 700px\)" srcset="\/assets\/figures\/([^"]+-small\.[0-9a-f]{16}\.svg)" width="(\d+)" height="(\d+)"><img src="\/assets\/figures\/([^"]+-wide\.[0-9a-f]{16}\.svg)" alt="([^"]*)" width="(\d+)" height="(\d+)" loading="lazy" decoding="async"><\/picture><\/div>/g;
      let pictureCount = 0;
      for (const [, smallFile, smallW, smallH, wideFile, alt, wideW, wideH] of body.matchAll(picturePattern)) {
        pictureCount += 1;
        assert.ok(alt.trim(), url + " figure description");
        assert.equal(
          smallFile.replace(/-small\.[0-9a-f]{16}\.svg$/, ""),
          wideFile.replace(/-wide\.[0-9a-f]{16}\.svg$/, ""),
          url + " mismatched picture pair " + smallFile + " vs " + wideFile,
        );
        const smallSvg = checkSvg(smallFile, true);
        const wideSvg = checkSvg(wideFile, true);
        assert.deepEqual([smallW, smallH], parseViewBox(smallSvg, smallFile), smallFile + " dimensions");
        assert.deepEqual([wideW, wideH], parseViewBox(wideSvg, wideFile), wideFile + " dimensions");
      }
      const wideImgCount = Array.from(body.matchAll(/<img\b[^>]*\bsrc="\/assets\/figures\/[^"]+-wide\.[0-9a-f]{16}\.svg"/g)).length;
      assert.equal(wideImgCount, pictureCount, url + " every illustrated figure must be wrapped in <picture>");
      const withoutPictures = body.replace(picturePattern, "");
      assert.doesNotMatch(withoutPictures, /<picture\b/, url + " unexpected <picture> markup");
      const diagramPattern = /<div role="region" aria-label="([^"]+)" tabindex="0"><img src="\/assets\/figures\/([^"]+\.[0-9a-f]{16}\.svg)" alt="([^"]*)" width="(\d+)" height="(\d+)" loading="lazy" decoding="async"><\/div>/g;
      for (const [, label, file, alt, w, h] of withoutPictures.matchAll(diagramPattern)) {
        assert.ok(alt.trim(), url + " figure description");
        assert.doesNotMatch(file, /-(wide|small)\.[0-9a-f]{16}\.svg$/, url + " standalone illustrated variant " + file);
        const id = file.slice((lang + "-").length).replace(/\.[0-9a-f]{16}\.svg$/, "");
        const expectedLabel = lang === "ja" ? `図${id}` : `Figure ${id}`;
        assert.equal(label, expectedLabel, url + " " + file + " localized region label");
        const svg = checkSvg(file, false);
        assert.deepEqual([w, h], parseViewBox(svg, file), file + " dimensions");
      }
      const withoutFigures = withoutPictures.replace(diagramPattern, "");
      assert.doesNotMatch(withoutFigures, /<img\b[^>]*\bsrc="\/assets\/figures\//, url + " unexpected unwrapped figure <img>");
      // Numbered tables and annotated commands are still selectable text.
      if (page === "chapter-27/27-02/" || page === "chapter-27/27-05/") {
        assert.match(body, /<table>.*?<td>/s, url);
      }
      if (page === "chapter-21/21-03/") {
        assert.match(body, /<code class="language-text">hermet dev kv\s+NOTICES\s+put/, url);
      }
      // Chapter 9 names the sample in prose instead of spelling out the path.
      if (page === "chapter-09/09-01/") {
        assert.ok(hrefs(body).includes(`https://github.com/toshi-kuji/hermet/tree/${bookRef}/examples/markdown`), url);
      }
      // Markdown examples may contain literal **. In prose, punctuation next
      // to Japanese particles can leave the delimiters visible to readers.
      const prose = body.replace(/<(pre|code)\b[^>]*>.*?<\/\1>/gs, "").replace(/<[^>]*>/g, "");
      assert.doesNotMatch(prose, /\*\*/, url + " has literal ** in prose");
      if (lang === "ja" && page === "chapter-03/03-07/") {
        // Wrong backtick nesting can swallow the emphasis into a code span.
        assert.ok(body.includes("<strong>参照</strong>"), url + " reference after the compiler diagnostic");
      }
      if (page === "appendices/k/" || page === "chapter-01/01-01/") {
        for (const target of ["chapter-10/10-01/", "chapter-02/02-01/"]) {
          assert.ok(hrefs(body).includes(root + target), url + " shortcut to " + target);
        }
      }
      if (page === "chapter-01/01-01/") {
        assert.ok(hrefs(body).includes(root + "appendices/k/"), url + " shortcut to appendices/k/");
      }
      if (page === "chapter-01/01-08/") {
        for (const target of ["chapter-11/11-06/", "chapter-13/13-06/"]) {
          assert.ok(hrefs(body).includes(root + target), url + " link to " + target);
        }
      }
      if (page === "chapter-04/04-review/") {
        const target = root + "chapter-04/04-07/";
        const id = lang === "ja"
          ? "c-コラム-実際に公開する人へ"
          : "c-sidebar-—-for-the-person-who-actually-publishes";
        const links = hrefs(body).filter(href => href.startsWith(target));
        assert.deepEqual(links.map(decodeURIComponent), [target + "#" + id], url + " deployment sidebar");
        assert.ok(read(target + "index.html").includes(`id="${id}"`), target + " deployment sidebar heading");
      }
      assert.ok(html.includes(`href="${url}" aria-current="page"`), url);
      const aside = html.match(/<aside\b[^>]*>.*?<\/aside>/s)?.[0];
      const disclosure = html.match(/<details class="bk-chapter-nav">.*?<\/details>/s)?.[0];
      assert.ok(aside, url + " desktop sidebar");
      assert.ok(disclosure, url + " mobile chapter disclosure");
      assert.ok(aside.includes(`href="${url}" aria-current="page"`), url + " aside current section");
      assert.ok(disclosure.includes(`href="${url}" aria-current="page"`), url + " disclosure current section");
      assert.ok(disclosure.includes(`href="${root}#contents"`), url + " disclosure back-to-contents");
      const desktopLabels = landmarks.filter((_, i) => i !== 3).map(l => l.label || l.labelledby);
      assert.equal(desktopLabels.length, 4, url + " desktop landmark count");
      assert.equal(new Set(desktopLabels).size, desktopLabels.length, url + " duplicate desktop landmark labels");
      for (const [rel, target] of [["prev", urls[index - 1]], ["next", urls[index + 1]]]) {
        const link = html.match(new RegExp(`href="([^"]+)" rel="${rel}"`));
        assert.equal(link?.[1], target, url + " " + rel);
      }
    }
  }
  const expected = diagrams.flatMap(id => illustrated.includes(id)
    ? [`${lang}-${id}-wide.svg`, `${lang}-${id}-small.svg`]
    : [`${lang}-${id}.svg`]);
  assert.deepEqual(seen, new Set(expected), root + " illustrated figures");
  console.log(`${lang} book verified, ${urls.length} pages, ${rules.length} site header rules`);
}
const onDiskFigures = new Set(fs.readdirSync(path.join(publicDir, "assets/figures")));
assert.deepEqual(onDiskFigures, emittedHashedFiles, ".hermet/public/assets/figures/ must contain only the emitted hashed SVGs");
