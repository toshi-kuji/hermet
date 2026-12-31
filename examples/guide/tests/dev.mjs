// The generated guide, served by hermet dev (workerd alone; no Wrangler): what `hermet build` put in .hermet/public is
// answered as Cloudflare's Static Assets would answer it. What to expect is read from .hermet/public itself (the files
// and the rules of _headers), so the test follows the content.
// Usage, in examples/guide after `hermet build` (CI: .github/workflows/ci.yml, job guide):
//   sh ../../scripts/with-hermet-dev.sh 8786 / default node tests/dev.mjs http://127.0.0.1:8786
import fs from "node:fs";
import path from "node:path";

const base = process.argv[2];
if (!base) { console.error("usage: node tests/dev.mjs <URL of the running hermet dev>"); process.exit(2); }
const pub = path.join(import.meta.dirname, "..", ".hermet", "public");
let failed = 0;
const check = (name, ok, detail) => { if (!ok) failed++; console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + (typeof detail === "string" ? detail : JSON.stringify(detail))}`); };
const ask = (url, init = {}) => fetch(base + url, { redirect: "manual", ...init });

// Every file of the public folder, as the path of its URL ("/guide/x/index.html")
const files = [];
(function walk(dir, rel) { for (const e of fs.readdirSync(dir, { withFileTypes: true })) { if (e.isDirectory()) walk(path.join(dir, e.name), `${rel}/${e.name}`); else files.push(`${rel}/${e.name}`); } })(pub, "");
// _headers: a line that does not start with a space is a URL pattern, the indented lines after it are its headers
const rules = [];
for (const raw of fs.readFileSync(path.join(pub, "_headers"), "utf8").split("\n")) {
  if (!raw.trim() || raw.trim().startsWith("#")) continue;
  if (!/^[ \t]/.test(raw)) rules.push({ pattern: raw.trim(), headers: [] });
  else { const i = raw.indexOf(":"); rules.at(-1).headers.push([raw.slice(0, i).trim().toLowerCase(), raw.slice(i + 1).trim()]); }
}
// The patterns this site writes: an exact path, or one * (anything)
const matches = (pattern, url) => { const i = pattern.indexOf("*"); return i < 0 ? pattern === url : url.length >= pattern.length - 1 && url.startsWith(pattern.slice(0, i)) && url.endsWith(pattern.slice(i + 1)); };
const expected = (url) => rules.filter((r) => matches(r.pattern, url)).flatMap((r) => r.headers);
const sameHeaders = (res, url) => { const wrong = expected(url).filter(([name, value]) => res.headers.get(name) !== value).map(([name]) => name); return { ok: wrong.length === 0, wrong }; };
const sameBody = async (res, file) => Buffer.compare(Buffer.from(await res.arrayBuffer()), fs.readFileSync(path.join(pub, file))) === 0;

(async () => {
  const pages = files.filter((f) => f.endsWith("/index.html")).map((f) => ({ file: f, url: f.slice(0, -"index.html".length) }));
  const assets = files.filter((f) => !f.endsWith("/index.html") && f !== "/_headers" && f !== "/_redirects");
  check("the build generated the top page and guide pages", pages.some((p) => p.url === "/") && pages.filter((p) => p.url.startsWith("/guide/")).length >= 1, { pages: pages.length, assets: assets.length });
  check("every page has a rule in _headers with a Content-Security-Policy", pages.every((p) => expected(p.url).some(([name]) => name === "content-security-policy")));

  // 1. The generated pages
  for (const { file, url } of pages) {
    const res = await ask(url);
    const headers = sameHeaders(res, url);
    check(`${url}: 200, HTML, the file's bytes, the headers of its _headers rule`, res.status === 200 && (res.headers.get("content-type") || "").startsWith("text/html") && headers.ok && (await sameBody(res, file)), { status: res.status, type: res.headers.get("content-type"), wrongHeaders: headers.wrong });
    // The Gate marks its answers with Server-Timing: a generated page must not pass through the Worker
    check(`${url}: answered from the public files, not by the Worker`, res.headers.get("server-timing") === null);
    const head = await ask(url, { method: "HEAD" });
    check(`${url}: HEAD is 200 with the same headers and no body`, head.status === 200 && sameHeaders(head, url).ok && (await head.text()) === "", head.status);
    if (url !== "/") {
      const bare = await ask(url.slice(0, -1));
      check(`${url.slice(0, -1)} (no trailing /): 307 to ${url}`, bare.status === 307 && bare.headers.get("location") === url, { status: bare.status, location: bare.headers.get("location") });
    }
    const long = await ask(url + "index.html");
    check(`${url}index.html: 307 to ${url}`, long.status === 307 && long.headers.get("location") === url, { status: long.status, location: long.headers.get("location") });
    const post = await ask(url, { method: "POST" });
    check(`${url}: POST is 405`, post.status === 405, post.status);
  }

  // 2. The links inside the pages lead to a page or a file that is there
  const links = new Set();
  for (const { file, url } of pages) {
    for (const m of fs.readFileSync(path.join(pub, file), "utf8").matchAll(/(?:href|src)="([^"#?]+)[^"]*"/g)) {
      const to = new URL(m[1], "http://site" + url);
      if (to.origin === "http://site") links.add(to.pathname);
    }
  }
  const broken = [];
  for (const link of links) { const res = await ask(link); if (res.status !== 200) broken.push(`${link} -> ${res.status}`); }
  check(`the ${links.size} links and files the pages refer to within the site all answer 200`, links.size > 0 && broken.length === 0, broken);

  // 2b. A link to a place on the same page (href="#…") names an id that page has. The render program gives the ids of
  //     the converted body the c- prefix, and the links to them with it
  const dangling = [];
  let fragments = 0;
  for (const { file, url } of pages) {
    const html = fs.readFileSync(path.join(pub, file), "utf8");
    const ids = new Set([...html.matchAll(/ id="([^"]*)"/g)].map((m) => m[1]));
    for (const m of html.matchAll(/href="#([^"]*)"/g)) { fragments++; if (!ids.has(m[1])) dangling.push(`${url}#${m[1]}`); }
  }
  check(`the ${fragments} links to a place on the same page each name an id of that page`, fragments > 0 && dangling.length === 0, dangling);

  // 2c. Footnotes (content/guide/sample/footnotes.md, converted by fhl): each number in the text links to its note, and
  //     the note links back to the number. The ids are fhl's with the c- prefix, and the roles are as fhl wrote them
  {
    const html = fs.readFileSync(path.join(pub, "guide/sample/footnotes/index.html"), "utf8");
    const refs = [...html.matchAll(/<sup id="(c-fnref:\d+)"><a href="#(c-fn:\d+)" class="footnote-ref" role="doc-noteref">/g)];
    const notes = [...html.matchAll(/<li id="(c-fn:\d+)">[\s\S]*?<a href="#(c-fnref:\d+)" class="footnote-backref" role="doc-backlink">\u21a9\ufe0e<\/a>/g)];
    const there = refs.map((m) => `${m[1]}>${m[2]}`).sort().join();
    const back = notes.map((m) => `${m[2]}>${m[1]}`).sort().join();
    check("the footnotes page: each of its 2 numbers links to a note, and that note links back to the number", refs.length === 2 && there === back, { there, back });
    check("the footnotes page: the notes are in a section with role doc-endnotes, and no numeric character reference of fhl is left", html.includes('<div class="footnotes" role="doc-endnotes">') && !html.includes("&#160;") && !html.includes("&#x21a9;"));
  }

  // 3. The other public files (the service worker, the manifest, the icons)
  const types = { ".js": "text/javascript", ".svg": "image/svg+xml", ".png": "image/png", ".webmanifest": "application/manifest+json" };
  for (const file of assets) {
    const res = await ask(file);
    const headers = sameHeaders(res, file);
    const type = types[path.extname(file)];
    check(`${file}: 200, ${type ?? "its type"}, the file's bytes, the headers of its _headers rules`, res.status === 200 && (!type || (res.headers.get("content-type") || "").startsWith(type)) && headers.ok && (await sameBody(res, file)), { status: res.status, type: res.headers.get("content-type"), wrongHeaders: headers.wrong });
  }
  check("the service worker is among the public files", assets.includes("/sw.js"));
  for (const hidden of ["/_headers", "/_redirects"]) { const res = await ask(hidden); check(`${hidden} is not served`, res.status === 404, res.status); }

  // 4. URLs that were not generated: the Worker answers 404 (the guide pages are not routes of the Worker's manifest, so no route matches)
  const guidePage = pages.find((p) => p.url.startsWith("/guide/"));
  const sibling = guidePage.url.replace(/[^/]+\/$/, "not-generated/");
  for (const url of [sibling.slice(0, -1), "/guide", "/not-there", "/__hermet/prerender"]) {
    const res = await ask(url);
    check(`${url} (not generated): 404`, res.status === 404, res.status);
  }
  // With a trailing / the Worker first sends the URL to its form without one (308), and that one is the 404 above
  for (const url of [sibling, "/guide/"]) {
    const res = await ask(url);
    check(`${url} (not generated): 308 to ${url.slice(0, -1)}`, res.status === 308 && new URL(res.headers.get("location"), base).href === base + url.slice(0, -1), { status: res.status, location: res.headers.get("location") });
  }
  console.log(`${failed === 0 ? "passed" : "FAILED"}: ${failed} NG`);
  process.exit(failed === 0 ? 0 : 1);
})().catch((e) => { console.error(e); process.exit(1); });
