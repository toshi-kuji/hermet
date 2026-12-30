// The book as an installable app, on the files hermet build writes:
//  - every page of the book, in both languages, links to the web app manifest once, and no other page does
//  - the app opens on the cover, both languages are in its scope, and its icons have the sizes the manifest says
// Exits with status 1 if a check fails.
//
// Usage, in website/ after hermet build:
//   node tests/book-app.cjs
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const root = path.resolve(process.argv[2] || path.join(__dirname, "../.hermet/public"));
let pages = 0, others = 0;
for (const file of fs.readdirSync(root, { recursive: true })) {
  if (!file.endsWith(".html")) continue;
  const html = fs.readFileSync(path.join(root, file), "utf8");
  const book = /^(ja\/)?book\//.test(file.split(path.sep).join("/"));
  const links = html.match(/<link rel="manifest"[^>]*>/g) ?? [];
  assert.deepEqual(links, book ? ['<link rel="manifest" href="/book.webmanifest">'] : [], `${file}: link to the manifest`);
  book ? pages++ : others++;
}
assert.ok(pages > 0 && others > 0, "no pages: run hermet build first");

const manifest = JSON.parse(fs.readFileSync(path.join(root, "book.webmanifest"), "utf8"));
assert.equal(manifest.scope, "/");
assert.equal(manifest.start_url, "/book/");
for (const { src, sizes } of manifest.icons) {
  // The width and height are at bytes 16 and 20 of a PNG file
  const png = fs.readFileSync(path.join(root, src));
  assert.equal(`${png.readUInt32BE(16)}x${png.readUInt32BE(20)}`, sizes, `${src}: size`);
}
const plain = manifest.icons.filter((icon) => icon.purpose === "any").map((icon) => icon.sizes);
assert.deepEqual(plain, ["192x192", "512x512"]);
console.log(`ok: ${pages} pages of the book link to the manifest, ${others} other pages do not, ${manifest.icons.length} icons`);
