// The photo wall on hermet dev (Form::upload, Issue #610): a file goes to R2 as it was sent, what is refused leaves
// nothing there, and what the browser says of a file is not believed.
//   sh ../../scripts/with-hermet-dev.sh 8816 / default node tests/local.mjs 8816
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import path from "node:path";
import { test } from "node:test";
import { client, excludes, hermetDev, includes } from "../../../scripts/site-test.mjs";

const request = client(`http://127.0.0.1:${Number(process.argv[2])}`);
const MIB = 1024 * 1024;
const PNG = Buffer.from("\x89PNG\r\n\x1a\n", "latin1");
const BOUNDARY = "----WebKitFormBoundaryAbCdEf0123456789";
const END = `--${BOUNDARY}--\r\n`;
const bytes = (...parts) => Buffer.concat(parts.map((part) => (typeof part === "string" ? Buffer.from(part) : part)));

const field = (name, value) => bytes(`--${BOUNDARY}\r\nContent-Disposition: form-data; name="${name}"\r\n\r\n${value}\r\n`);
const file = (content, { name = "a.png", type = "image/png", field = "photo" } = {}) =>
  bytes(`--${BOUNDARY}\r\nContent-Disposition: form-data; name="${field}"; filename="${name}"\r\nContent-Type: ${type}\r\n\r\n`, content, "\r\n");
/** A PNG of its first bytes and `length` more. */
const png = (length) => bytes(PNG, Buffer.alloc(length, "x"));

let clients = 0;
/** POST /. Every call is another client unless `ip` says who: the form has a limit per client. */
const send = (body, { ip = `192.0.2.${++clients}`, chunked, headers } = {}) => request("/", {
  body, chunked, headers: { "content-type": `multipart/form-data; boundary=${BOUNDARY}`, "sec-fetch-site": "same-origin", "cf-connecting-ip": ip, ...headers },
});

function dev(...args) {
  const { status, stdout, output } = hermetDev(path.join(import.meta.dirname, ".."), ...args);
  if (status !== 0) throw new Error(`hermet dev ${args.join(" ")}: ${output}`);
  return JSON.parse(stdout);
}
function rows() {
  let out = dev("d1", "DB", "SELECT id, caption, type FROM photos ORDER BY rowid");
  while (Array.isArray(out) && out.length > 0 && "results" in out[0]) out = out[0].results;
  return Array.isArray(out) ? out : out.results;
}
const objects = () => dev("r2", "PHOTOS", "list").objects.map((object) => object.key).sort();

await test("clean form has valid ARIA defaults and no alert", async () => {
  const page = await request("/");
  assert.equal(page.status, 200);
  includes(
    page.body,
    'id="caption" name="caption" value="" required maxlength="100" aria-invalid="false" aria-describedby=""',
    'id="photo" type="file" name="photo" accept="image/png,image/jpeg,image/webp" required aria-invalid="false" aria-describedby=""',
  );
  excludes(page.body, 'role="alert"');
});

// What is stored is what was sent, whatever is in it, and as the kind its bytes say
for (const [caption, content] of [
  ["small", bytes(PNG, "x")],
  ["line ends", bytes(PNG, "\r\n--".repeat(5000), `\r\n--${BOUNDARY.slice(0, -1)}`, "\r\n")],
  ["ten mebibytes", bytes(PNG, randomBytes(10 * MIB - PNG.length))],
]) {
  await test(`${caption}: sent`, async () => {
    const { status } = await send(bytes(field("caption", caption), file(content, { name: "../x.html", type: "text/html" }), END));
    assert.equal(status, 303);
  });
  const row = rows().at(-1);
  await test(`${caption}: the row`, () => assert.deepEqual([row.caption, row.type], [caption, "image/png"]));
  await test(`${caption}: the file, shown by the site`, async () => {
    const shown = await request(`/photos/${row.id}`);
    assert.deepEqual([shown.status, shown.headers["content-type"]], [200, "image/png"]);
    assert.ok(shown.bytes.equals(content), "the bytes differ");
  });
}
const stored = objects();
await test("one object for each photo", () => assert.deepEqual(stored, rows().map((row) => `photos/${row.id}`).sort()));

const fieldAria = {
  caption: [
    '<p class="problem" id="caption-error" role="alert">',
    'required maxlength="100" aria-invalid="true" aria-describedby="caption-error"',
    'id="photo" type="file" name="photo" accept="image/png,image/jpeg,image/webp" required aria-invalid="false" aria-describedby=""',
  ],
  photo: [
    '<p class="problem" id="photo-error" role="alert">',
    'required maxlength="100" aria-invalid="false" aria-describedby=""',
    'id="photo" type="file" name="photo" accept="image/png,image/jpeg,image/webp" required aria-invalid="true" aria-describedby="photo-error"',
  ],
};
const refused = async (name, answer, status, says = "", invalidField) => {
  await test(name, () => {
    assert.equal(answer.status, status);
    includes(answer.body, says);
    if (invalidField) includes(answer.body, ...fieldAria[invalidField]);
  });
  await test(`${name}: nothing is stored`, () => assert.deepEqual([objects(), rows().length], [stored, stored.length]));
};
const sent = (...parts) => send(bytes(...parts));

// The page again, with what was typed
await refused("no file chosen", await sent(field("caption", "kept"), file("", { name: "", type: "application/octet-stream" }), END), 422, "Choose a photo.", "photo");
await refused("no file field", await sent(field("caption", "kept"), END), 422, 'value="kept"', "photo");
await refused("a caption that is refused", await sent(field("caption", " "), file(PNG), END), 422, "Write a caption", "caption");
await refused("another kind of file", await sent(field("caption", "c"), file("<script>"), END), 422, "PNG, JPEG or WebP", "photo");
await refused("one byte over the limit", await sent(field("caption", "c"), file(png(10 * MIB - PNG.length + 1)), END), 422, "too large", "photo");
// Stored, and then the row is refused (a caption that is there already): Hermet deletes the object
await refused("a later step that fails", await sent(field("caption", "small"), file(png(MIB)), END), 500);
// The file is the last field
await refused("a field after a short file", await sent(file(PNG), field("caption", "c"), END), 400);
await refused("a field after a long file", await sent(field("caption", "c"), file(png(MIB)), field("more", ""), END), 400);
// The same answer when the handler refuses the form and stores nothing, wherever in the body the field is
for (const [name, content] of [["short", PNG], ["long", png(MIB)], ["too large", png(11 * MIB)]]) {
  await refused(`no caption, and a field after a ${name} file`, await sent(field("caption", ""), file(content), field("more", ""), END), 400);
  await refused(`no caption, and a ${name} file`, await sent(field("caption", ""), file(content), END), 422, "Write a caption", "caption");
}
// The rest of a file over twice the limit is not read: this client may be cut off while it sends, before it gets an answer
const cutOff = (error) => {
  if (!["ECONNRESET", "EPIPE", "ECONNABORTED"].includes(error.code)) throw error;
  return { status: 422, body: "" };
};
await refused("a field after a file over twice the limit", await sent(field("caption", ""), file(png(20 * MIB)), field("more", ""), END).catch(cutOff), 422);
await refused("a file in another field", await sent(field("caption", "c"), file(PNG, { field: "other" }), END), 400);
await refused("no closing line", await sent(field("caption", "c"), file(png(MIB))), 400);
// The limit of the fields, one byte under and over it, with a file and without one
const frame = field("caption", "").length;
for (const [name, rest, counted] of [["a file", bytes(file(PNG), END), file("").length - 2], ["no file field", END, END.length - 2]]) {
  const room = 64 * 1024 - frame - counted;
  await refused(`fields of 64 KiB, and ${name}`, await sent(field("caption", "c".repeat(room)), rest), 422, "Write a caption", "caption");
  for (const more of [1, 60_000]) {
    await refused(`fields ${more} over 64 KiB, and ${name}`, await sent(field("caption", "c".repeat(room + more)), rest), 413);
  }
}
// Refused before the body is read
const photo = bytes(field("caption", "c"), file(PNG), END);
await refused("from another site", await send(photo, { headers: { "sec-fetch-site": "cross-site" } }), 403);
await refused("a form without enctype", await send("caption=c&photo=a.png", { headers: { "content-type": "application/x-www-form-urlencoded" } }), 415);
await refused("no boundary", await send(photo, { headers: { "content-type": "multipart/form-data" } }), 400);
await refused("no Content-Length", await send(photo, { chunked: true }), 411);
for (let i = 0; i < 10; i++) await send(bytes(field("caption", ""), END), { ip: "198.51.100.1" });
await refused("past the limit of a client", await send(photo, { ip: "198.51.100.1" }), 429);
