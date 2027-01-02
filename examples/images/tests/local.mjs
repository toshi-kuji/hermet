// The image routes on hermet dev (Issue #708): the URLs a page writes, which of them are answered, the format each browser
// gets, and what happens when an image cannot be made. hermet dev resizes nothing, so the widths themselves are not seen here.
//   HERMET_TEST_IMAGES=<folder> sh ../../scripts/with-hermet-dev.sh 8817 / default node tests/local.mjs 8817
// The stand-in for Cloudflare Images fails with the number in the folder's file `error`, when there is one in it.
// At a base path: build with IMAGES_BASE_PATH=/blog, and give /blog after the port.
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { client, hermetDev, includes } from "../../../scripts/site-test.mjs";

const [port, base = ""] = process.argv.slice(2);
const site = path.join(import.meta.dirname, "..");
const request = client(`http://127.0.0.1:${Number(port)}`);
const errorFile = path.join(process.env.HERMET_TEST_IMAGES, "error");
const folder = mkdtempSync(path.join(tmpdir(), "hermet-images-"));
const noError = () => writeFileSync(errorFile, "");
process.on("exit", () => {
  noError();
  rmSync(folder, { recursive: true, force: true });
});

const CHROME = "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8";
const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "base64");
const JPEG = readFileSync(path.join(site, "assets/img/harbor.jpg"));

/** GET of an image, without following anything. */
const get = (at, accept = CHROME) => request(at, { headers: accept === undefined ? {} : { accept } });
function put(key, content, type) {
  const file = path.join(folder, "file");
  writeFileSync(file, content);
  const { status, output } = hermetDev(site, "r2", "PHOTOS", "put", key, "--path", file, ...(type ? ["--content-type", type] : []));
  assert.equal(status, 0, output);
}
const attribute = (html, name) => [...html.matchAll(new RegExp(` ${name}="([^"]*)"`, "g"))].map((m) => m[1]);
const urls = (srcset) => srcset.split(", ").map((candidate) => candidate.split(" "));

noError();
const home = await request(`${base}/`);
await test("the page names every declared width, and lets the images in", () => {
  const [srcset] = attribute(home.body, "srcset");
  assert.deepEqual(urls(srcset).map(([, width]) => width), ["640w", "1280w"]);
  for (const [url, width] of urls(srcset)) assert.match(url, new RegExp(`^${base}/pictures/${width.slice(0, -1)}/static/img/harbor\\.[0-9a-f]+\\.jpg$`));
  assert.equal(attribute(home.body, "src")[0], urls(srcset).at(-1)[0]);
  includes(home.body, 'sizes="(max-width: 42rem) 100vw, 40rem"');
  includes(home.headers["content-security-policy"], "img-src 'self'");
});
const picture = attribute(home.body, "src")[0];

await test("a picture from assets/", async () => {
  const shown = await get(picture);
  assert.deepEqual([shown.status, shown.headers["content-type"], shown.headers.vary], [200, "image/jpeg", "Accept"]);
  assert.ok(shown.bytes.equals(JPEG));
  includes(shown.headers["cache-control"], "public, max-age=");
  includes(shown.headers["content-security-policy"], "default-src 'none'");
  assert.equal(shown.headers["x-content-type-options"], "nosniff");
  // The widths are those of this route, and the originals are images among the public files
  for (const at of [picture.replace("/1280/", "/1281/"), picture.replace("/1280/", "/400/"), picture.replace("harbor", "other"), `${base}/pictures/1280/_headers`]) {
    assert.notEqual((await get(at)).status, 200, at);
  }
});

await test("a page generated at build time has the same pictures", async () => {
  const page = await request(`${base}/harbor`);
  assert.equal(page.status, 200);
  assert.ok(existsSync(path.join(site, ".hermet/public/harbor.html")));
  assert.equal(attribute(page.body, "srcset")[0], attribute(home.body, "srcset")[0]);
  includes(page.headers["content-security-policy"], "img-src 'self'");
});

await test("a photo that was sent is on the page at every width", async () => {
  const boundary = "----hermet";
  const caption = "A single dark pixel";
  const body = Buffer.concat([
    Buffer.from(`--${boundary}\r\nContent-Disposition: form-data; name="caption"\r\n\r\n${caption}\r\n`),
    Buffer.from(`--${boundary}\r\nContent-Disposition: form-data; name="photo"; filename="a.png"\r\nContent-Type: image/png\r\n\r\n`),
    PNG,
    Buffer.from(`\r\n--${boundary}--\r\n`),
  ]);
  const sent = await request(`${base}/`, { body, headers: { "content-type": `multipart/form-data; boundary=${boundary}`, "sec-fetch-site": "same-origin", "cf-connecting-ip": "192.0.2.1" } });
  assert.equal(sent.status, 303);
  const page = await request(`${base}/`);
  assert.equal(page.status, 200);
  const srcset = attribute(page.body, "srcset").at(-1);
  assert.deepEqual(urls(srcset).map(([, width]) => width), ["400w", "800w", "1600w"]);
  assert.equal(attribute(page.body, "alt").at(-1), caption);
  for (const [url] of urls(srcset)) {
    assert.match(url, new RegExp(`^${base}/photos/(400|800|1600)/photos/[0-9a-f]{32}$`));
    const shown = await get(url);
    assert.deepEqual([shown.status, shown.headers["content-type"]], [200, "image/png"]);
    assert.ok(shown.bytes.equals(PNG));
  }
  const [first] = urls(srcset)[0];
  const id = first.split("/").at(-1);
  assert.equal((await get(`${base}/photos/400/captions/${id}`)).status, 404);
  const again = await get(first);
  assert.equal(again.headers["x-hermet-shared-renderer-cache"], "HIT");

  // An upload without a caption is refused with 400
  const missingCaption = Buffer.concat([
    Buffer.from(`--${boundary}\r\nContent-Disposition: form-data; name="photo"; filename="a.png"\r\nContent-Type: image/png\r\n\r\n`),
    PNG,
    Buffer.from(`\r\n--${boundary}--\r\n`),
  ]);
  const refused = await request(`${base}/`, { body: missingCaption, headers: { "content-type": `multipart/form-data; boundary=${boundary}`, "sec-fetch-site": "same-origin", "cf-connecting-ip": "192.0.2.2" } });
  assert.equal(refused.status, 400);
});

await test("only the originals that are shared, at the widths that are declared", async () => {
  put("photos/写真 1,(a).jpg", JPEG, "image/jpeg");
  put("private/a.jpg", JPEG, "image/jpeg");
  const key = "photos/%E5%86%99%E7%9C%9F%201%2C%28a%29.jpg";
  for (const [at, status] of [
    [`/photos/400/${key}`, 200],
    // Another spelling of the same key would be a second image in the cache
    [`/photos/400/${key.replace("%28", "(")}`, 404],
    [`/photos/400/${key.replace("%2C", "%2c")}`, 404],
    ["/photos/401/photos/a.jpg", 404],
    ["/photos/0400/photos/a.jpg", 404],
    ["/photos/400", 404],
    ["/photos/400/", 404],
    ["/photos/400/photos/missing.jpg", 404],
    // Outside App::shared_r2, there or not
    ["/photos/400/private/a.jpg", 404],
    ["/photos/400/private/missing.jpg", 404],
    // The Shared Renderer's own path of an image is not one of the site's
    [`/photos/400/${key}/avif`, 404],
  ]) {
    assert.equal((await get(base + at)).status, status, at);
  }
  assert.equal((await request(`${base}/photos/400/${key}`, { method: "HEAD", headers: { accept: CHROME } })).status, 200);
  // A seeded photo without a captions/ sidecar still renders without 500 and never falls back to the key
  const page = await request(`${base}/`);
  assert.equal(page.status, 200);
  assert.ok(!attribute(page.body, "alt").some((alt) => alt.includes("写真")));
});

await test("a browser never gets a format it refuses", async () => {
  // hermet dev answers with the original's own format whatever was asked for, as Cloudflare may answer AVIF with another one
  put("photos/a.png", PNG, "image/png");
  const at = `${base}/photos/400/photos/a.png`;
  for (const [accept, status] of [
    [CHROME, 200],
    ["*/*", 200],
    ["", 200],
    ["image/png", 200],
    ["image/avif", 406],
    ["image/webp, image/png;q=0, */*", 406],
    ["image/jpeg", 406],
    ["text/html", 406],
    ["image/*;q=0, */*", 406],
  ]) {
    const shown = await get(at, accept);
    assert.deepEqual([shown.status, shown.headers.vary], [status, "Accept"], accept);
  }
});

await test("an original that is not an image, or is too large, is an error with a fallback too", async () => {
  put("photos/page.jpg", "<script>alert(1)</script>", "image/jpeg");
  put("photos/large.jpg", Buffer.concat([JPEG, Buffer.alloc(20_000_001 - JPEG.length)]), "image/jpeg");
  put("photos/largest.jpg", Buffer.concat([JPEG, Buffer.alloc(20_000_000 - JPEG.length)]), "image/jpeg");
  for (const [name, status] of [["page", 500], ["large", 500], ["largest", 200]]) {
    const shown = await get(`${base}/photos/800/photos/${name}.jpg`);
    assert.equal(shown.status, status, name);
    if (status !== 200) assert.deepEqual([shown.body, shown.headers["cache-control"]], ["Internal Server Error", "no-cache"]);
  }
});

// The same failures of Cloudflare Images on a route without the fallback (photos) and on one with it (pictures)
put("photos/b.jpg", JPEG, "image/jpeg");
for (const [name, code, photo, asset] of [
  ["the free quota is used up", 9422, 503, 200],
  ["a connection fails", 9502, 502, 200],
  ["the service fails", 500, 502, 200],
  ["the original is broken", 9516, 500, 500],
  ["the original is too large", 9402, 500, 500],
  ["an error that is not known", 9999, 500, 500],
]) {
  await test(`${name} (${code})`, async () => {
    writeFileSync(errorFile, String(code));
    const photos = await get(`${base}/photos/400/photos/b.jpg`);
    // The other width of the picture is not in the cache yet
    const pictures = await get(picture.replace("/1280/", "/640/"));
    noError();
    assert.deepEqual([photos.status, pictures.status], [photo, asset]);
    assert.equal(photos.headers["cache-control"], "no-cache");
    assert.ok(!photos.body.includes(String(code)) && !photos.body.includes("test"), photos.body);
    if (asset === 200) {
      assert.ok(pictures.bytes.equals(JPEG));
      assert.deepEqual([pictures.headers["content-type"], pictures.headers["cache-control"], pictures.headers.vary], ["image/jpeg", "no-store", "Accept"]);
    }
  });
}
await test("no failure was kept", async () => {
  assert.equal((await get(`${base}/photos/400/photos/b.jpg`)).status, 200);
  const shown = await get(picture.replace("/1280/", "/640/"));
  assert.deepEqual([shown.status, shown.headers["cache-control"].startsWith("public")], [200, true]);
  assert.equal(shown.headers["x-hermet-shared-renderer-cache"], "MISS");
});
