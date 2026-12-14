// Checks of the pages from a folder of Markdown (App::markdown; Issue #301), with `hermet build` in this sample. No
// Worker is started, no browser, no Cloudflare token: hermet, worker-build and hermet-check-public on PATH.
//   1. From a clean state, `hermet build` generates a page for each file of content/ but the draft, at the URL of its
//      path under /docs/, in the site's template: the title and the description in <head>, the navigation from the
//      folder's list, the pages before and after, and the canonical URL. sitemap.xml lists the same pages
//   2. The links: to a file of the folder, with a heading (the c- prefix on the id, percent-encoded where it is not
//      ASCII), to a heading of the same page, and to another site
//   3. Nothing of the folder, the conversion or the template is in the Worker's Wasm
//   4. A link to a heading no page has, HTML in a file, and a block at the top that cannot be read stop the build, with
//      each file and line in the message, and the pages of the build before stay as they were
//
// Usage (in examples/markdown): node tests/markdown.cjs
const { spawnSync } = require("child_process");
const fs = require("fs");
const path = require("path");

const root = path.join(__dirname, "..");
const pub = path.join(root, ".hermet/public");
const content = path.join(root, "content");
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
const URLS = ["/docs/", "/docs/writing/", "/docs/guide/", "/docs/guide/headings/", "/docs/guide/links/"];
for (const url of URLS) check(`${url} is generated`, page(url).includes("HERMET_MARKDOWN_LAYOUT"));
check("the draft (content/drafts/next.md) is not generated", !fs.existsSync(path.join(pub, "docs/drafts")));
const html = fs.readdirSync(pub, { recursive: true }).filter((f) => f.endsWith(".html"));
check("the build wrote 5 pages and no other HTML", html.length === 5, html);
const sitemap = fs.existsSync(path.join(pub, "sitemap.xml")) ? fs.readFileSync(path.join(pub, "sitemap.xml"), "utf8") : "";
const listed = [...sitemap.matchAll(/<loc>https:\/\/markdown\.example([^<]*)<\/loc>/g)].map((m) => m[1]);
check("sitemap.xml lists the 5 pages, in the folder's order", JSON.stringify(listed) === JSON.stringify(URLS), listed);

const home = page("/docs/");
check("the title from the block at the top is the page's <title>", home.includes("<title>Markdown sample | Hermet Markdown sample</title>"));
check("the description from the block at the top is the page's <meta>", home.includes('<meta name="description" content="Pages made from a folder of Markdown at build time">'));
check("the page names its canonical URL", home.includes('<link rel="canonical" href="https://markdown.example/docs/">'));
const writing = page("/docs/writing/");
check("without a title at the top, the first heading is the title", writing.includes("<title>Writing a page | Hermet Markdown sample</title>"));
const nav = [...writing.matchAll(/<li><a href="([^"]*)" aria-current="([^"]*)">/g)].map((m) => `${m[1]} ${m[2]}`);
check("the navigation lists the folder's pages, in its order, with the current one", JSON.stringify(nav) === JSON.stringify(URLS.map((u) => `${u} ${u === "/docs/writing/" ? "page" : "false"}`)), nav);
check("the pages before and after", writing.includes('<a href="/docs/" rel="prev">Previous: Markdown sample</a>') && writing.includes('<a href="/docs/guide/" rel="next">Next: The guide</a>'));
check("a table, with the alignment of its columns as classes", writing.includes('<th scope="col" class="align-right">Right</th>') && writing.includes('<td class="align-center">b</td>'));
check("a code block, with its language as the class and its text escaped", writing.includes('<pre><code class="language-rust">fn main() {\n    println!("&lt;converted&gt; &amp; escaped");'));
check("footnotes, each with a link back", writing.includes('<sup id="c-fnref:2"><a href="#c-fn:2" role="doc-noteref">2</a></sup>') && writing.includes('<li id="c-fn:2">') && writing.includes('<a href="#c-fnref:2" role="doc-backlink">'));

// 2. Links
check("a link to a file of the folder with a heading", home.includes('<a href="/docs/guide/links/#c-links-between-pages">links between pages</a>'));
const links = page("/docs/guide/links/");
check("relative links from a folder: ../index.md and ../writing.md#a-table", links.includes('<a href="/docs/">the first page</a>') && links.includes('<a href="/docs/writing/#c-a-table">a table</a>'));
check("a link to a heading of the same page, and to another site", links.includes('<a href="#c-links-between-pages">up</a>') && links.includes('<a href="https://hermet.build/">Hermet</a>'));
const headings = page("/docs/guide/headings/");
check("a heading in Japanese has its id, and a link to it on the page", headings.includes('<h2 id="c-見出し-一">見出し 一</h2>') && headings.includes('<a href="#c-見出し-一">a link to it</a>'));
check("a heading in Devanagari has its id", headings.includes('<h2 id="c-नमस्ते-दुनिया">'));

// 3. The Worker
const wasm = fs.existsSync(path.join(root, "build/index_bg.wasm")) ? fs.readFileSync(path.join(root, "build/index_bg.wasm")) : null;
check("build/index_bg.wasm is there to look in", wasm !== null);
for (const marker of ["HERMET_MARKDOWN_LAYOUT", "HERMET_MARKDOWN_BODY", "Previous:", "/examples/markdown/content"]) {
  check(`${marker} is not in the Worker's Wasm`, wasm !== null && !wasm.includes(marker));
}

// 4. What stops the build. All three files at once: the message lists every problem of every file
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
  check("the message counts the problems", r.all.includes("3 problem(s) in the Markdown of content:"), r.all.slice(-2000));
  check("a link to a heading no page has, with its file and line", r.all.includes("content/bad-link.md:3: the link names #no-such-heading, and writing.md has no heading of that id"), r.all.slice(-2000));
  check("HTML in a file, with its file and line", r.all.includes("content/guide/bad-html.md:5: HTML in Markdown is not read (<div class=\"x\">"), r.all.slice(-2000));
  check("a key the block at the top does not have, with its file and line", r.all.includes("content/bad-top.md:3: author is not read here: the keys are title, description, order, draft"), r.all.slice(-2000));
  check("the pages of the build before stay as they were", page("/docs/") === before);
} finally {
  for (const file of Object.keys(bad)) fs.rmSync(path.join(content, file), { force: true });
}
// 5. Without static generation there would be no Worker route or generated page.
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
