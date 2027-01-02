// Checks of the pages from folders of Markdown (App::markdown; Issues #301, #347 and #350), with `hermet build` in this
// sample. No Worker is started, no browser, no Cloudflare token: hermet, worker-build and hermet-check-public on PATH.
//   1. From a clean state, `hermet build` generates a page for each file of content/docs/ but the draft, at the URL of
//      its path under /docs/, in the site's template (a page function of the site's own): the title and the
//      description in <head>, the navigation from the folder's list, the pages before and after, and the canonical
//      URL. sitemap.xml lists every generated page
//   2. The links: to a file of the folder, with a heading (the c- prefix on the id, percent-encoded where it is not
//      ASCII), to a heading of the same page, and to another site
//   3. The standard page (hermet::markdown::page): content/notes/ holds Markdown alone, and its pages are in the
//      standard layout, with a navigation that follows the subfolders (one without an index.md is its name, without
//      a link) and links to the pages before and after in the navigation's order. content/blog/ has a layout.html and
//      a style.css, which take the place of the standard layout and the standard CSS. The <style> of that layout.html
//      is its own CSS, with its classes renamed in the CSS and in the page, and the layout holds the element of a
//      Client Island (src/components/menu.html): its JS is a file, loaded on the pages of that folder alone and
//      allowed by the policy. The layout.html has a <script> of its own too: the JS is a file under /assets/hermet/,
//      on the pages of that folder alone, allowed by their policy alone
//   4. The CSS and the policy, page by page: the pages of a folder have that folder's CSS (the standard CSS, its
//      style.css) in the first <style>, with the order of the layers, and their policy allows it; a page of another
//      folder, and the page that is not from Markdown, have neither that CSS nor its hash. No policy has 'self'
//   5. Nothing of the folders, the conversion, the standard page or the templates is in the Worker's Wasm
//   6. A link to a heading no page has, HTML in a file, and a block at the top that cannot be read stop the build, with
//      each file and line in the message, and the pages of the build before stay as they were. So do a <script> of
//      layout.html for an element a Client Island of the site is for, a value layout.html does not have and a value
//      after </body> (which would be in no page), url(…) in style.css,
//      a style.css in a subfolder, a rule in the <style> of layout.html for a class the file does not have, and a
//      class of that <style> with the name of a class of src/global.css, and a @keyframes of style.css with the
//      name of one of that layout.html
//   7. A layout.html in the folder of a page function of the site's own is a warning. A folder of more than 100 pages
//      fits the limit of _headers rules, each page under its folder's policy. A link of a template to an id the linked
//      page does not have is a warning (Issue #258), and the build before had none
//   8. With css = "external", the CSS of a folder is a file of its own, linked with its integrity, under the policy
//      the site had
//
// Usage (in examples/markdown): node tests/markdown.mjs
import { spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";

const root = path.join(import.meta.dirname, "..");
const pub = path.join(root, ".hermet/public");
const content = path.join(root, "content/docs");
let failed = 0;
const check = (name, ok, detail) => {
  if (!ok) failed++;
  console.log(`${ok ? "OK " : "NG "} ${name}${!ok && detail !== undefined ? ": " + (typeof detail === "string" ? detail : JSON.stringify(detail)) : ""}`);
};
const build = () => {
  const r = spawnSync("hermet", ["build"], { cwd: root, encoding: "utf8" });
  return { status: r.status, all: (r.stdout || "") + (r.stderr || "") };
};
const page = (url) => {
  const file = path.join(pub, url, "index.html");
  return fs.existsSync(file) ? fs.readFileSync(file, "utf8") : "";
};

// 1. Generate from a clean state
for (const d of [".hermet", "build"]) fs.rmSync(path.join(root, d), { recursive: true, force: true });
const first = build();
check("hermet build succeeds from a clean state", first.status === 0, first.all.slice(-2000));
check("no link of the sample names an id that is not there", !first.all.includes("public.fragment"), first.all.slice(-2000));
const URLS = ["/docs/", "/docs/writing/", "/docs/guide/", "/docs/guide/headings/", "/docs/guide/links/"];
for (const url of URLS) check(`${url} is generated`, page(url).includes("HERMET_MARKDOWN_LAYOUT"));
check("the draft (content/docs/drafts/next.md) is not generated", !fs.existsSync(path.join(pub, "docs/drafts")));
// The page that is not from Markdown, then the folders in the manifest's order, each in the order of its list
const NOTES = ["/notes/topics/order/", "/notes/", "/notes/topics/layers/"];
const BLOG = ["/blog/first-post/", "/blog/second-post/", "/blog/"];
const ALL = ["/", ...NOTES, ...BLOG, ...URLS];
const html = fs.readdirSync(pub, { recursive: true }).filter((f) => f.endsWith(".html"));
check(`the build wrote ${ALL.length} pages and no other HTML`, html.length === ALL.length, html);
const sitemap = fs.existsSync(path.join(pub, "sitemap.xml")) ? fs.readFileSync(path.join(pub, "sitemap.xml"), "utf8") : "";
const listed = [...sitemap.matchAll(/<loc>https:\/\/markdown\.example([^<]*)<\/loc>/g)].map((m) => m[1]);
check("sitemap.xml lists every page, each folder in the order of its list", JSON.stringify(listed) === JSON.stringify(ALL), listed);

const home = page("/docs/");
check("the title from the block at the top is the page's <title>", home.includes("<title>Markdown sample | Hermet Markdown sample</title>"));
check("the description from the block at the top is the page's <meta>", home.includes('<meta name="description" content="Pages made from a folder of Markdown at build time">'));
check("the page names its canonical URL", home.includes('<link rel="canonical" href="https://markdown.example/docs/">'));
check(
  "every docs page renders the skip link before nav and #main-content on <main>",
  URLS.every((url) => {
    const p = page(url);
    const skip = p.indexOf('<a class="skip-link" href="#main-content">Skip to main content</a>');
    const navIdx = p.indexOf("<nav ");
    return skip !== -1 && navIdx !== -1 && skip < navIdx && /<main id="main-content" class="doc_[0-9a-f]{6}" tabindex="-1">/.test(p);
  }),
);
const writing = page("/docs/writing/");
check("without a title at the top, the first heading is the title", writing.includes("<title>Writing a page | Hermet Markdown sample</title>"));
const nav = [...writing.matchAll(/<li><a href="([^"]*)" aria-current="([^"]*)">/g)].map((m) => `${m[1]} ${m[2]}`);
check("the navigation lists the folder's pages, in its order, with the current one", JSON.stringify(nav) === JSON.stringify(URLS.map((u) => `${u} ${u === "/docs/writing/" ? "page" : "false"}`)), nav);
check("the pages before and after", writing.includes('<a href="/docs/" rel="prev">Previous: Markdown sample</a>') && writing.includes('<a href="/docs/guide/" rel="next">Next: The guide</a>'));
check("a table, with the alignment of its columns as classes", writing.includes('<div class="md-table" role="region" aria-label="Column, Left, Center, Right" tabindex="0"><table>') && writing.includes('<th scope="col" class="align-right">Right</th>') && writing.includes('<td class="align-center">b</td>') && writing.includes('</table></div>'));
check("a code block, with its language as the class and its text escaped", writing.includes('<pre tabindex="0"><code class="language-rust">fn main() {\n    println!("&lt;converted&gt; &amp; escaped");'));
check("footnotes, each with a link back", writing.includes('<section class="footnotes" role="doc-endnotes" aria-labelledby="c-fn:label">\n<div id="c-fn:label" role="region" lang="en" aria-label="Footnotes" aria-hidden="true"></div>') && writing.includes('<sup id="c-fnref:2"><a href="#c-fn:2" role="doc-noteref">2</a></sup>') && writing.includes('<li id="c-fn:2">') && writing.includes('<a href="#c-fnref:2" role="doc-backlink" lang="en" aria-label="Back to reference 2"><span aria-hidden="true">\u21a9\ufe0e</span></a>'));
check(
  "body_with_images renders <picture> with dimensions and lazy loading for matched images and keeps unmatched images unchanged",
  writing.includes('<div><picture><source media="(max-width: 640px)" srcset="/images/diagram-small.svg" width="320" height="200"><img src="/images/diagram-wide.svg" alt="Architecture overview" width="800" height="400" loading="lazy" decoding="async"></picture></div>') &&
    writing.includes('<p><img src="/images/plain.svg" alt="Plain icon"></p>'),
);
check(
  "a folder without body_with_images keeps ordinary Markdown images unchanged",
  page("/notes/").includes('<p><img src="/images/plain.svg" alt="Sample diagram"></p>') &&
    !page("/notes/").includes("<picture>") &&
    !page("/notes/").includes("loading="),
);

// 2. Links
check("a link to a file of the folder with a heading", home.includes('<a href="/docs/guide/links/#c-links-between-pages">links between pages</a>'));
const links = page("/docs/guide/links/");
check("relative links from a folder: ../index.md and ../writing.md#a-table", links.includes('<a href="/docs/">the first page</a>') && links.includes('<a href="/docs/writing/#c-a-table">a table</a>'));
check("a link to a heading of the same page, and to another site", links.includes('<a href="#c-links-between-pages">up</a>') && links.includes('<a href="https://hermet.build/">Hermet</a>'));
const headings = page("/docs/guide/headings/");
check("a heading in Japanese has its id, and a link to it on the page", headings.includes('<h2 id="c-見出し-一">見出し 一</h2>') && headings.includes('<a href="#c-見出し-一">a link to it</a>'));
check("a heading in Devanagari has its id", headings.includes('<h2 id="c-नमस्ते-दुनिया">'));

// 3. The standard page
const layers = page("/notes/topics/layers/");
const SKIP = '<a class="md-skip-link" href="#md-content" lang="en">Skip to main content</a>';
check(
  "the standard layout: the title, the description, the skip link before {nav}, and the content in <main>",
  page("/notes/").includes('<title>Notes</title>\n<meta name="description" content="A folder of Markdown with the standard page: no template and no Rust of the site&#39;s own">') &&
    layers.includes(SKIP) &&
    layers.indexOf(SKIP) < layers.indexOf('<nav class="md-nav"') &&
    layers.includes('<main id="md-content" class="md-content" tabindex="-1">\n<h1 id="c-layers">Layers</h1>'),
  page("/notes/").slice(0, 600)
);
const NAV = [
  '<nav class="md-nav" aria-label="Pages">\n<ul>\n',
  '<li><a href="/notes/">Notes</a></li>\n',
  '<li><span>topics</span>\n<ul>\n',
  '<li><a href="/notes/topics/order/">The order of the pages</a></li>\n',
  '<li><a href="/notes/topics/layers/" aria-current="page">Layers</a></li>\n',
  "</ul>\n</li>\n</ul>\n</nav>",
].join("");
check("{nav} follows the subfolders; topics/ has no index.md, so it is its name without a link", layers.includes(NAV), layers.slice(layers.indexOf("<nav"), layers.indexOf("</nav>") + 6));
check("no page is generated for the subfolder without an index.md", !fs.existsSync(path.join(pub, "notes/topics/index.html")));
check(
  "{pagination} follows {nav}: the page above is the one before",
  layers.includes('<nav class="md-pagination" aria-label="Previous and next">\n<a href="/notes/topics/order/" rel="prev"><span>Previous</span> The order of the pages</a>\n</nav>') &&
    page("/notes/").includes('<a href="/notes/topics/order/" rel="next"><span>Next</span> The order of the pages</a>'),
  layers.slice(layers.indexOf('<nav class="md-pagination"'))
);
const post = page("/blog/first-post/");
check("layout.html takes the place of the standard layout", post.includes("HERMET_MARKDOWN_BLOG_LAYOUT") && post.includes("<title>A first post | Hermet Markdown sample blog</title>") && !page("/notes/").includes("HERMET_MARKDOWN_BLOG_LAYOUT"));
check(
  "every blog page renders the skip link before header and <main id=\"main-content\" tabindex=\"-1\"> around <article>",
  BLOG.every((url) => {
    const p = page(url);
    const skip = p.indexOf('<a class="skip-link" href="#main-content">Skip to main content</a>');
    const headerIdx = p.indexOf("<header ");
    return (
      skip !== -1 &&
      headerIdx !== -1 &&
      skip < headerIdx &&
      /<main id="main-content" tabindex="-1">\s*<article class="post_[0-9a-f]{6}">[\s\S]*?<\/article>\s*<\/main>/.test(p)
    );
  }),
);
check("{nav} and {pagination} in layout.html, in the folder's order", post.includes('<li><a href="/blog/first-post/" aria-current="page">A first post</a></li>\n<li><a href="/blog/second-post/">A second post</a></li>') && post.includes('<a href="/blog/" rel="prev"><span>Previous</span> Blog</a>\n<a href="/blog/second-post/" rel="next"><span>Next</span> A second post</a>'), post);

// 4. The CSS and the policy of each page
const rulesOf = () => {
  const rules = {};
  let url = null;
  for (const line of fs.readFileSync(path.join(pub, "_headers"), "utf8").split("\n")) {
    if (/^\S/.test(line)) rules[(url = line.trim())] = {};
    else if (url && line.includes(":")) rules[url][line.slice(0, line.indexOf(":")).trim().toLowerCase()] = line.slice(line.indexOf(":") + 1).trim();
  }
  return rules;
};
// The layout's own CSS: its <style> is not in the page as written; the class is renamed in the CSS and in the HTML
const masthead = (post.match(/<header class="(masthead_[0-9a-f]{6})">/) || [])[1];
check("a class of the <style> of layout.html is renamed in the page", Boolean(masthead) && !post.includes('class="masthead"'), post.slice(0, 600));
check("and in the CSS, in the layer of layouts", post.includes(`@layer layout {\n.${masthead}{border-bottom:2px solid currentColor;`), post.slice(0, 900));
// The Client Island of the layout: on the pages of the folder alone, as a file with its integrity, allowed by the policy
const menuTag = (post.match(/<script type="module" src="(\/assets\/menu\.[0-9a-f]{16}\.js)" integrity="sha256-([^"]+)">/) || []).slice(1);
const menuFile = menuTag[0] && fs.existsSync(path.join(pub, menuTag[0])) ? fs.readFileSync(path.join(pub, menuTag[0])) : null;
check("the layout holds the element of a Client Island, and its pages load the JS", post.includes('<x-menu><button type="button" aria-expanded="true">Pages</button><nav class="md-nav"') && BLOG.every((url) => page(url).includes(`src="${menuTag[0]}"`)), menuTag);
check("the JS is a file with the integrity the page names", menuFile !== null && crypto.createHash("sha256").update(menuFile).digest("base64") === menuTag[1] && menuFile.includes('customElements.define("x-menu"'));
check("the policy of those pages allows it by its hash", BLOG.every((url) => ((rulesOf()[url] || {})["content-security-policy"] || "").includes(`script-src 'sha256-${menuTag[1]}'`)));
check("a page of another folder, and the page that is not from Markdown, do not load it", [...NOTES, ...URLS, "/"].every((url) => !page(url).includes("<script")));
// The <script> of the layout (Issue #350): its JS is a file Hermet names, loaded by the pages of the folder alone
const scriptSrc = (url) => ((rulesOf()[url] || {})["content-security-policy"] || "").split(";").map((d) => d.trim()).find((d) => d.startsWith("script-src ")) || "";
const layoutTag = (post.match(/<script type="module" src="(\/assets\/hermet\/markdown\.[0-9a-f]{16}\.js)" integrity="sha256-([^"]+)"><\/script>\n?<link rel="canonical"/) || []).slice(1);
const layoutFile = layoutTag[0] && fs.existsSync(path.join(pub, layoutTag[0])) ? fs.readFileSync(path.join(pub, layoutTag[0]), "utf8") : null;
check("the pages of the folder load the JS of its layout.html, after the site's own scripts", layoutTag.length === 2 && BLOG.every((url) => page(url).includes(`${menuTag[0]}" integrity="sha256-${menuTag[1]}"></script><script type="module" src="${layoutTag[0]}" integrity="sha256-${layoutTag[1]}"></script>`)), layoutTag);
check("the JS is a file named by its contents under /assets/hermet/, with the integrity the page names", layoutFile !== null && crypto.createHash("sha256").update(layoutFile).digest("base64") === layoutTag[1] && layoutTag[0].includes(crypto.createHash("sha256").update(layoutFile).digest("hex").slice(0, 16)) && layoutFile.includes('customElements.define("x-reading-time"'));
check("the <script> is not in the pages as it was written, and the element it is for is", BLOG.every((url) => !page(url).includes("customElements") && !page(url).includes(" for=") && page(url).includes("<p><x-reading-time></x-reading-time></p>")));
check("the policy of those pages allows the site's JS and the layout's, each by its hash, and nothing else", BLOG.every((url) => scriptSrc(url) === `script-src 'sha256-${menuTag[1]}' 'sha256-${layoutTag[1]}'`), scriptSrc(BLOG[0]));
check("the policy of every other page is as it was: it does not allow the JS of the layout", [...NOTES, ...URLS, "/"].every((url) => scriptSrc(url) === `script-src 'sha256-${menuTag[1]}'`), scriptSrc("/"));
check("the files under /assets/ are served with the headers of the site's JS", fs.readFileSync(path.join(pub, "_headers"), "utf8").includes("/assets/*\n  Cache-Control: public, max-age=31536000, immutable\n  X-Content-Type-Options: nosniff\n"));
const styleSrc = (rules, url) => ((rules[url] || {})["content-security-policy"] || "").split(";").map((d) => d.trim()).find((d) => d.startsWith("style-src ")) || "";
const stylesOf = (text) => [...text.matchAll(/<style>([\s\S]*?)<\/style>/g)].map((m) => m[1]);
const hashOf = (css) => `'sha256-${crypto.createHash("sha256").update(css).digest("base64")}'`;
const LAYERS = "@layer markdown-default, global, layout, components, pages, markdown;\n";
const rules = rulesOf();
const [homeCss] = stylesOf(page("/"));
check("the page that is not from Markdown has the site's CSS alone", stylesOf(page("/")).length === 1 && homeCss.startsWith("@layer global, layout, components, pages;\n"), stylesOf(page("/")).map((c) => c.slice(0, 60)));
check("its policy allows that CSS and no other", styleSrc(rules, "/") === `style-src ${hashOf(homeCss)}`, styleSrc(rules, "/"));
const folderCss = {};
for (const [name, urls, has, hasNot] of [
  ["notes", NOTES, ["@layer markdown-default {\n:where(html){"], ["@layer markdown {"]],
  ["blog", BLOG, ["@layer markdown {\nbody{max-width:40rem;", "@layer layout {\n.masthead_"], ["@layer markdown-default {", ".masthead{"]],
  ["docs", URLS, ["@layer markdown {\n.footnotes{font-style:italic}"], ["@layer markdown-default {"]],
]) {
  const found = urls.map((url) => stylesOf(page(url)));
  const css = found[0][0] || "";
  folderCss[name] = css;
  check(`every page of ${name} has the folder's CSS first, then the site's`, found.every((list) => list.length === 2 && list[0] === css && list[1] === homeCss), found.map((list) => list.length));
  check(`the CSS of ${name} starts with the order of the layers, and holds what the folder has`, css.startsWith(LAYERS) && has.every((text) => css.includes(text)) && hasNot.every((text) => !css.includes(text)), css.slice(0, 200));
  check(`the policy of every page of ${name} allows the site's CSS and the folder's`, urls.every((url) => styleSrc(rules, url) === `style-src ${hashOf(homeCss)} ${hashOf(css)}`), styleSrc(rules, urls[0]));
}
check("the three folders have three different CSS", new Set(Object.values(folderCss)).size === 3);
check("the CSS of the site's template is on a page of docs too, in its own layer", (stylesOf(page("/docs/writing/"))[1] || "").includes("@layer pages {"));
check("no policy has 'self' in style-src", Object.keys(rules).every((url) => !styleSrc(rules, url).includes("'self'")));

// 5. The Worker
const wasm = fs.existsSync(path.join(root, "build/index_bg.wasm")) ? fs.readFileSync(path.join(root, "build/index_bg.wasm")) : null;
check("build/index_bg.wasm is there to look in", wasm !== null);
for (const marker of ["HERMET_MARKDOWN_LAYOUT", "HERMET_MARKDOWN_BODY", "Previous:", "/examples/markdown/content", "HERMET_MARKDOWN_BLOG_LAYOUT", "HERMET_MARKDOWN_HOME", "md-pagination", "markdown-default", "Previous and next", "HERMET_MARKDOWN_MENU_JS", "border-bottom:2px solid currentColor", "HERMET_MARKDOWN_LAYOUT_JS", "x-reading-time"]) {
  check(`${marker} is not in the Worker's Wasm`, wasm !== null && !wasm.includes(marker));
}

// 6. What stops the build. All three files at once: the message lists every problem of every file
const before = page("/docs/");
const bad = {
  "bad-link.md": "# Bad link\n\nSee [the table](writing.md#no-such-heading).\n",
  "guide/bad-html.md": "# Bad HTML\n\nText.\n\n<div class=\"x\">raw</div>\n",
  "bad-top.md": "+++\ntitle = \"Bad\"\nauthor = \"someone\"\n+++\n\nText.\n",
};
try {
  for (const [file, text] of Object.entries(bad)) fs.writeFileSync(path.join(content, file), text);
  const r = build();
  check("hermet build fails", r.status !== 0, r.all.slice(-2000));
  check("the message counts the problems", r.all.includes("3 problem(s) in the Markdown of content/docs:"), r.all.slice(-2000));
  check("a link to a heading no page has, with its file and line", r.all.includes("content/docs/bad-link.md:3: the link names #no-such-heading, and writing.md has no heading of that id"), r.all.slice(-2000));
  check("HTML in a file, with its file and line", r.all.includes("content/docs/guide/bad-html.md:5: HTML in Markdown is not read (<div class=\"x\">"), r.all.slice(-2000));
  check("a key the block at the top does not have, with its file and line", r.all.includes("content/docs/bad-top.md:3: author is not read here: the keys are title, description, order, draft"), r.all.slice(-2000));
  check("the pages of the build before stay as they were", page("/docs/") === before);
} finally {
  for (const file of Object.keys(bad)) fs.rmSync(path.join(content, file), { force: true });
}
// The two files of a folder that are not Markdown: what they cannot hold stops the build too, with the file and the line
const blog = path.join(root, "content/blog");
const kept = { "layout.html": fs.readFileSync(path.join(blog, "layout.html"), "utf8"), "style.css": fs.readFileSync(path.join(blog, "style.css"), "utf8") };
try {
  // The <script> of the layout names an element a Client Island of the site is for: both would be on the folder's pages
  fs.writeFileSync(path.join(blog, "layout.html"), kept["layout.html"].replace('<script for="x-reading-time">', '<script for="x-menu">'));
  const scriptLine = kept["layout.html"].split("\n").findIndex((line) => line.startsWith("<script")) + 1;
  fs.writeFileSync(path.join(blog, "style.css"), kept["style.css"] + '.masthead { background: url("masthead.png"); }\n');
  fs.mkdirSync(path.join(blog, "drafts"), { recursive: true });
  fs.writeFileSync(path.join(blog, "drafts/style.css"), "h1 { color: red }\n");
  const r = build();
  check("hermet build fails on what layout.html and style.css cannot hold", r.status !== 0 && r.all.includes("3 problem(s) in the Markdown of content/blog:"), r.all.slice(-2000));
  check("a <script> of layout.html for an element of a Client Island of the site, with its file and line", scriptLine > 1 && r.all.includes(`content/blog/layout.html:${scriptLine}: for="x-menu" is also on the <script> of src/components/menu.html: one <script> per element name`), r.all.slice(-2000));
  check("url(…) in style.css, with its file and line", r.all.includes("content/blog/style.css:9: url(…) is not allowed in style.css"), r.all.slice(-2000));
  check("a style.css in a subfolder", r.all.includes("content/blog/drafts/style.css: layout.html and style.css are read at the folder's root only (content/blog/style.css)"), r.all.slice(-2000));
  fs.rmSync(path.join(blog, "drafts"), { recursive: true, force: true });
  fs.writeFileSync(path.join(blog, "style.css"), '@import "other.css";\n' + kept["style.css"]);
  const mutatedSecond = kept["layout.html"].replace("{pagination}", "{sidebar}").replace("{hermet:head}\n", "").replace("</body>\n</html>", "</body>\n{pagination}\n</html>");
  const sidebarLine = mutatedSecond.split("\n").findIndex((line) => line.includes("{sidebar}")) + 1;
  const afterBodyLine = mutatedSecond.split("\n").findIndex((line) => line.includes("{pagination}")) + 1;
  fs.writeFileSync(path.join(blog, "layout.html"), mutatedSecond);
  const second = build();
  check("a value layout.html does not have, with its file and line", second.status !== 0 && second.all.includes(`content/blog/layout.html:${sidebarLine}: {sidebar} is not a value of layout.html. Its values are {title}, {description}, {body}, {nav}, {pagination} and {hermet:head}`), second.all.slice(-2000));
  check("a layout.html without {hermet:head}", second.all.includes("content/blog/layout.html: {hermet:head} is missing: write it once"), second.all.slice(-2000));
  check("a value after </body>, which would be in no page", second.all.includes(`content/blog/layout.html:${afterBodyLine}: {pagination} is after </body>, and a page ends at </body>`), second.all.slice(-2000));
  check("@import in style.css, with its file and line", second.all.includes("content/blog/style.css:1: @import is not allowed"), second.all.slice(-2000));
  // A rule in the <style> of layout.html for a class Hermet writes: the class is not of the file
  fs.writeFileSync(path.join(blog, "style.css"), kept["style.css"]);
  const styleLine = kept["layout.html"].split("\n").findIndex((line) => line.startsWith("<style>")) + 1;
  fs.writeFileSync(path.join(blog, "layout.html"), kept["layout.html"].replace("  .colophon {", "  .md-nav a { color: red; }\n  .colophon {"));
  const third = build();
  check("a class the file does not have in the <style> of layout.html, and where its rule goes", third.status !== 0 && third.all.includes(`content/blog/layout.html:${styleLine}: the CSS class .md-nav does not appear in any class attribute in this file`) && third.all.includes("write their rules in the folder's style.css"), third.all.slice(-2000));
  // A class of the layout's <style> with the name of a class of src/global.css: the check of the site's templates
  // And a @keyframes of the folder's style.css with the name of one of its layout.html: both are on the same pages.
  // The name is compared as a browser reads it, so @KEYFRAMES and a name in quotes are no way around the check
  fs.writeFileSync(path.join(blog, "layout.html"), kept["layout.html"].replace('class="colophon"', 'class="colophon footnotes"').replace("  .colophon {", "  .footnotes { margin: 0; }\n  @keyframes appear { from { opacity: 0; } }\n  .colophon {"));
  fs.writeFileSync(path.join(blog, "style.css"), kept["style.css"] + "@KEYFRAMES \"appear\" { from { opacity: .5; } }\n");
  const fourth = build();
  check("a @keyframes of style.css with the name of one of the folder's layout.html", fourth.all.includes("2 problem(s) in the Markdown of content/blog:") && fourth.all.includes("content/blog/style.css: @keyframes appear has the same name as one in content/blog/layout.html"), fourth.all.slice(-2000));
  check("a class of the <style> of layout.html with the name of a class of global.css", fourth.status !== 0 && fourth.all.includes("content/blog/layout.html: the local class .footnotes has the same name as a class in global.css. Rename one of them"), fourth.all.slice(-2000));
  check("the pages of the build before stay as they were", page("/blog/first-post/") === post);
} finally {
  fs.rmSync(path.join(blog, "drafts"), { recursive: true, force: true });
  for (const [file, text] of Object.entries(kept)) fs.writeFileSync(path.join(blog, file), text);
}

// 7. A layout.html beside a page function of the site's own, and a folder of more than 100 pages
const many = path.join(root, "content/notes/many");
const homeFile = path.join(root, "src/pages/home.html");
const homeText = fs.readFileSync(homeFile, "utf8");
try {
  fs.writeFileSync(homeFile, homeText.replace('href="/notes/"', 'href="/notes#gone"').replace('href="/blog/"', 'href="/notes/#md-content"'));
  fs.writeFileSync(path.join(content, "layout.html"), kept["layout.html"]);
  fs.mkdirSync(many, { recursive: true });
  for (let i = 0; i < 120; i++) fs.writeFileSync(path.join(many, `page-${String(i).padStart(3, "0")}.md`), `# Page ${i}\n`);
  const r = build();
  check("hermet build succeeds with 120 more pages", r.status === 0, r.all.slice(-2000));
  const missing = r.all.split("\n").filter((line) => line.includes("public.fragment"));
  check("a link to an id the page does not have is a warning, with the page it is on, the link and the page it leads to", missing.length === 1 && missing[0] === 'warning [public.fragment] .hermet/public/index.html: the link "/notes#gone" names an id that /notes/ does not have. It opens the page and does not scroll', missing);
  check("a layout.html a page function of the site's own does not read is a warning", r.all.includes("warning: content/docs/layout.html is not used: the pages of content/docs are made by a page function of the site's own"), r.all.slice(-2000));
  check("the page of docs is the one of the site's template, without the JS of that layout.html", page("/docs/").includes("HERMET_MARKDOWN_LAYOUT") && !page("/docs/").includes("HERMET_MARKDOWN_BLOG_LAYOUT") && !page("/docs/").includes("<script"));
  const folded = rulesOf();
  const count = Object.keys(folded).length;
  check("_headers has at most 100 rules", count <= 100, count);
  const css = stylesOf(page("/notes/many/page-077/"))[0] || "";
  const rule = Object.keys(folded).find((url) => url === "/notes/many/page-077/" || (url.startsWith("/notes/many/") && url.includes(":")));
  check("a page of the 120 is under a rule that allows the CSS of its folder", rule !== undefined && css.startsWith(LAYERS) && styleSrc(folded, rule).includes(hashOf(css)), [rule, styleSrc(folded, rule)]);
  check("the navigation of the folder lists the 120 pages under many", (page("/notes/").match(/<li><a href="\/notes\/many\/page-/g) || []).length === 120 && page("/notes/").includes("<li><span>many</span>\n<ul>"));
} finally {
  fs.writeFileSync(homeFile, homeText);
  fs.rmSync(path.join(content, "layout.html"), { force: true });
  fs.rmSync(many, { recursive: true, force: true });
}

// 8. css = "external": the CSS of a folder is a file too
const cargo = path.join(root, "Cargo.toml");
const manifest = fs.readFileSync(cargo, "utf8");
try {
  fs.writeFileSync(cargo, manifest.replace("[package.metadata.hermet.prerender]", '[package.metadata.hermet]\ncss = "external"\n\n[package.metadata.hermet.prerender]'));
  const r = build();
  check('hermet build succeeds with css = "external"', r.status === 0, r.all.slice(-2000));
  const external = rulesOf();
  const notes = page("/notes/");
  const link = notes.match(/<link rel="stylesheet" href="(\/assets\/markdown\.[0-9a-f]{16}\.css)" integrity="(sha256-[^"]+)"><link rel="stylesheet" href="\/assets\/site\.[0-9a-f]{16}\.css" integrity="sha256-[^"]+">/);
  check("a page of notes links to the folder's CSS file, before the site's", link !== null && stylesOf(notes).length === 0, notes.slice(0, 900));
  const file = link ? path.join(pub, link[1]) : "";
  const body = link && fs.existsSync(file) ? fs.readFileSync(file, "utf8") : "";
  check("the file is the folder's CSS, and its integrity is its hash", body === folderCss.notes && link !== null && link[2] === `sha256-${crypto.createHash("sha256").update(body).digest("base64")}`, body.slice(0, 120));
  check("the policy of the folder's pages is the one of every page: 'self', and no hash for the folder", styleSrc(external, "/notes/") === "style-src 'self'" && styleSrc(external, "/") === "style-src 'self'", [styleSrc(external, "/notes/"), styleSrc(external, "/")]);
  check("the page that is not from Markdown does not link to it", !page("/").includes("/assets/markdown."));
  const files = fs.readdirSync(path.join(pub, "assets")).filter((f) => f.startsWith("markdown."));
  check("one file for each folder with CSS of its own", files.length === 3, files);
} finally {
  fs.writeFileSync(cargo, manifest);
}
// 9. Without static generation there would be no Worker route or generated page.
const config = path.join(root, "cloudflare.rs");
const original = fs.readFileSync(config, "utf8");
try {
  fs.writeFileSync(config, original.replace(".build(Build::prerender())", ""));
  const r = build();
  check("the declaration needs static generation", r.status !== 0 && r.all.includes("hermet::markdown! requires Build::prerender()"), r.all.slice(-2000));
} finally {
  fs.writeFileSync(config, original);
}
process.exit(failed ? 1 : 0);
