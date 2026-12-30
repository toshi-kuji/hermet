// The site as an installable app, on the files hermet build writes:
//  - every page links to the web app manifest, once
//  - the app covers the whole site, and its icons have the sizes the manifest says
// Exits with status 1 if a check fails.
//
// Usage, in website/ after hermet build:
//   node tests/web-app.cjs
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const root = path.resolve(process.argv[2] || path.join(__dirname, "../.hermet/public"));
let pages = 0;
for (const file of fs.readdirSync(root, { recursive: true })) {
  if (!file.endsWith(".html")) continue;
  const html = fs.readFileSync(path.join(root, file), "utf8");
  assert.equal(html.split('<link rel="manifest" href="/app.webmanifest">').length - 1, 1, `${file}: link to the manifest`);
  pages++;
}
assert.ok(pages > 0, "no pages: run hermet build first");

const manifest = JSON.parse(fs.readFileSync(path.join(root, "app.webmanifest"), "utf8"));
assert.equal(manifest.scope, "/");
assert.equal(manifest.start_url, "/");
for (const { src, sizes } of manifest.icons) {
  // The width and height are at bytes 16 and 20 of a PNG file
  const png = fs.readFileSync(path.join(root, src));
  assert.equal(`${png.readUInt32BE(16)}x${png.readUInt32BE(20)}`, sizes, `${src}: size`);
}
const plain = manifest.icons.filter((icon) => icon.purpose === "any").map((icon) => icon.sizes);
assert.deepEqual(plain, ["192x192", "512x512"]);
console.log(`ok: ${pages} pages link to the manifest, ${manifest.icons.length} icons`);
