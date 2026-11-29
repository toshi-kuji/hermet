// Turns the full-text XML of e-Gov Law API v2 (law_full_text_format=xml) into SQL for the statute tables of the site's D1.
// The text is not turned into HTML. The structure of paragraphs and items is kept as JSON; Hermet's templates render it (and escape it).
//
// Usage: node tools/egov-to-sql.cjs <slug> <sort> <full-text XML> > db/law-<slug>.sql
//   How to get the XML: see the README (examples/law). Based on the ideas of houbun-app, but the code was written separately.
const fs = require("fs");

const [slug, sortArg, file] = process.argv.slice(2);
if (!slug || !/^[a-z0-9-]+$/.test(slug) || !file) {
  console.error("Usage: node tools/egov-to-sql.cjs <slug> <sort> <full-text XML>");
  process.exit(2);
}
const sort = Number(sortArg) || 0;
const xml = fs.readFileSync(file, "utf8");

// ── A small XML reader (e-Gov's XML is well-formed; reads only attributes, elements and text) ──
function decode(s) {
  return s.replace(/&(lt|gt|amp|quot|apos|#\d+|#x[0-9a-fA-F]+);/g, (_, e) =>
    e === "lt" ? "<" : e === "gt" ? ">" : e === "amp" ? "&" : e === "quot" ? '"' : e === "apos" ? "'"
      : String.fromCodePoint(e[1] === "x" ? parseInt(e.slice(2), 16) : parseInt(e.slice(1), 10)));
}
function parse(src) {
  const root = { name: "#root", attrs: {}, children: [] };
  const stack = [root];
  const re = /<\?[\s\S]*?\?>|<!--[\s\S]*?-->|<\/([A-Za-z_][\w.-]*)\s*>|<([A-Za-z_][\w.-]*)((?:\s+[\w.:-]+\s*=\s*"[^"]*")*)\s*(\/?)>|([^<]+)/g;
  let m;
  while ((m = re.exec(src))) {
    const top = stack[stack.length - 1];
    if (m[1]) {
      if (top.name !== m[1]) throw new Error(`closing tag does not match: ${m[1]} (open element is ${top.name})`);
      stack.pop();
    } else if (m[2]) {
      const attrs = {};
      for (const a of m[3].matchAll(/([\w.:-]+)\s*=\s*"([^"]*)"/g)) attrs[a[1]] = decode(a[2]);
      const node = { name: m[2], attrs, children: [] };
      top.children.push(node);
      if (!m[4]) stack.push(node);
    } else if (m[5]) {
      top.children.push(decode(m[5]));
    }
  }
  return root;
}
const els = (n, name) => n.children.filter((c) => typeof c === "object" && (!name || c.name === name));
const el = (n, name) => els(n, name)[0];
// Collect only the text (for Ruby, only the base text; Rt is skipped)
function text(n) {
  if (typeof n === "string") return n;
  if (n.name === "Rt") return "";
  return n.children.map(text).join("");
}
const clean = (s) => s.replace(/\s*\n\s*/g, "").trim();

// A run of sentences (several Sentence elements are joined as is; Column elements are separated by a full-width space)
function sentences(n) {
  if (!n) return "";
  const cols = els(n, "Column");
  if (cols.length) return cols.map((c) => clean(els(c, "Sentence").map(text).join(""))).join("　");
  return clean(els(n, "Sentence").map(text).join(""));
}
const ITEM_LEVELS = ["Item", ...Array.from({ length: 10 }, (_, i) => `Subitem${i + 1}`)];
// Flatten items and their subitems into a list with depths
function items(n, depth = 0, out = []) {
  const name = ITEM_LEVELS[depth];
  if (!name) return out;
  for (const it of els(n, name)) {
    out.push({ depth, title: clean(text(el(it, `${name}Title`) || { children: [] })), text: sentences(el(it, `${name}Sentence`)) });
    items(it, depth + 1, out);
  }
  return out;
}
function paragraphs(article) {
  return els(article, "Paragraph").map((p) => ({
    num: clean(text(el(p, "ParagraphNum") || { children: [] })),
    text: sentences(el(p, "ParagraphSentence")),
    items: items(p),
  }));
}
const plain = (ps) => ps.map((p) => [p.num, p.text, ...p.items.map((i) => `${i.title}　${i.text}`)].filter(Boolean).join(" ")).join("\n");

// ── Walk the text ──
const doc = parse(xml);
// Find the Law element (law_data_response > law_full_text > Law)
function find(n, name) {
  if (typeof n !== "object") return null;
  if (n.name === name) return n;
  for (const c of els(n)) { const f = find(c, name); if (f) return f; }
  return null;
}
const lawEl = find(doc, "Law");
if (!lawEl) throw new Error("Law element not found");
const info = el(doc, "law_data_response");
const rev = info && el(info, "revision_info");
const field = (n, name) => (n && el(n, name) ? clean(text(el(n, name))) : "");
const body = el(lawEl, "LawBody");
const title = clean(text(el(body, "LawTitle")));
const lawNum = clean(text(el(lawEl, "LawNum")));

const toc = []; // { level, title, first }
const articles = []; // { num, title, caption, path, paragraphs }
const LEVELS = ["Part", "Chapter", "Section", "Subsection", "Division"];
function walk(n, path) {
  for (const c of els(n)) {
    const level = LEVELS.indexOf(c.name);
    if (level >= 0) {
      const t = clean(text(el(c, `${c.name}Title`) || { children: [] }));
      const entry = { level, title: t, first: null };
      toc.push(entry);
      const before = articles.length;
      walk(c, [...path, t]);
      entry.first = articles[before]?.num ?? null;
    } else if (c.name === "Article") {
      articles.push({
        num: c.attrs.Num,
        title: clean(text(el(c, "ArticleTitle"))),
        caption: clean(text(el(c, "ArticleCaption") || { children: [] })),
        path: path.join(" "),
        paragraphs: paragraphs(c),
      });
    }
  }
}
walk(el(body, "MainProvision"), []);
const preamble = el(body, "Preamble") ? paragraphs(el(body, "Preamble")).map((p) => p.text) : [];

// ── SQL ──
const q = (s) => (s === null || s === undefined ? "NULL" : `'${String(s).replace(/'/g, "''")}'`);
const out = [];
out.push(`-- ${title} (${lawNum}). From e-Gov Law API v2. Generated by node tools/egov-to-sql.cjs`);
out.push(`DELETE FROM articles WHERE slug = ${q(slug)};`, `DELETE FROM toc WHERE slug = ${q(slug)};`, `DELETE FROM laws WHERE slug = ${q(slug)};`);
out.push(`INSERT INTO laws (slug, title, law_num, revision_id, enforced, sort, article_count, preamble_json) VALUES (${[slug, title, lawNum, field(rev, "law_revision_id"), field(rev, "amendment_enforcement_date"), sort].map((v, i) => (i === 5 ? v : q(v))).join(", ")}, ${articles.length}, ${q(JSON.stringify(preamble))});`);
toc.forEach((t, i) => out.push(`INSERT INTO toc (slug, seq, level, title, first_article) VALUES (${q(slug)}, ${i}, ${t.level}, ${q(t.title)}, ${q(t.first)});`));
articles.forEach((a, i) => out.push(`INSERT INTO articles (slug, num, seq, title, caption, path, body_json, body_text) VALUES (${q(slug)}, ${q(a.num)}, ${i}, ${q(a.title)}, ${q(a.caption)}, ${q(a.path)}, ${q(JSON.stringify(a.paragraphs))}, ${q(plain(a.paragraphs))});`));
process.stdout.write(out.join("\n") + "\n");
console.error(`${title}: TOC entries ${toc.length}, articles ${articles.length}, preamble paragraphs ${preamble.length}`);
