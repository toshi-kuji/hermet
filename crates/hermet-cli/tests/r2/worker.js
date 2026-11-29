// Calls on an R2 bucket and what each gives, as text: the same Worker runs on wrangler dev and, by workerd alone, on
// hermet dev's stand-in (src/dev/r2.js), and run.sh compares the two. GET /run answers one line per call.
const CHUNK = 1024 * 1024;
const bytes = (n) => { const a = new Uint8Array(n); for (let i = 0; i < n; i++) a[i] = (i * 31 + (i >> 8)) & 255; return a; };
const hex = (buffer) => [...new Uint8Array(buffer)].map((b) => b.toString(16).padStart(2, "0")).join("");
const sha = async (data) => hex(await crypto.subtle.digest("SHA-256", data)).slice(0, 16);

async function show(o) {
  if (o === null) return "null";
  if (o === undefined) return "undefined";
  const out = { key: o.key, size: o.size, etag: o.etag, httpEtag: o.httpEtag, version: typeof o.version, uploaded: o.uploaded instanceof Date, http: o.httpMetadata, custom: o.customMetadata, range: o.range, md5: o.checksums?.md5 ? hex(o.checksums.md5) : undefined, sha256: o.checksums?.sha256 ? hex(o.checksums.sha256) : undefined };
  if ("body" in o) { const data = await o.arrayBuffer(); out.body = { length: data.byteLength, sha: await sha(data), text: data.byteLength <= 16 ? new TextDecoder().decode(data) : undefined }; }
  return JSON.stringify(out);
}
const listed = (l) => JSON.stringify({ objects: l.objects.map((o) => ({ key: o.key, size: o.size, etag: o.etag, http: o.httpMetadata, custom: o.customMetadata })), truncated: l.truncated, cursor: l.truncated ? typeof l.cursor : undefined, delimitedPrefixes: l.delimitedPrefixes });

export default {
  async fetch(request, env) {
    const b = env.BUCKET;
    const lines = [];
    const step = async (name, run) => { try { lines.push(`${name} -> ${await run()}`); } catch (e) { lines.push(`${name} -> ERROR ${String(e.message).split("\n")[0]}`); } };
    const put = (key, value, options) => step(`put ${key}`, async () => show(await b.put(key, value, options)));
    const get = (name, key, options) => step(`get ${key} ${name}`, async () => show(await b.get(key, options)));

    for (const o of (await b.list()).objects) await b.delete(o.key);
    await put("a.txt", "hello world", { httpMetadata: { contentType: "text/plain", cacheControl: "max-age=60" }, customMetadata: { x: "1", y: "two" } });
    await put("empty", "");
    // The last two sort one way as UTF-8 bytes (SQLite) and the other way as UTF-16 (JavaScript)
    for (const key of ["dir/b", "dir/c", "dir/sub/d", "dir/sub/e", "z", "é/ü", "\uFF5E", "\u{1F600}/a", "\u{1F600}/b"]) await put(key, key);
    const exact = bytes(CHUNK);
    const big = bytes(2 * CHUNK + CHUNK / 2 + 7);
    await put("exact", exact);
    await put("big", big, { sha256: await crypto.subtle.digest("SHA-256", big) });
    await put("bad-sha", "abc", { sha256: "0".repeat(64) });
    await put("md5-ok", "abc", { md5: await crypto.subtle.digest("MD5", new TextEncoder().encode("abc")) });

    await step("head a.txt", async () => show(await b.head("a.txt")));
    await step("head missing", async () => show(await b.head("missing")));
    await get("whole", "a.txt");
    await get("missing", "missing");
    for (const range of [{ offset: 6 }, { offset: 0, length: 5 }, { length: 4 }, { suffix: 5 }, { suffix: 100 }, { offset: 10 }, { offset: 11 }, { offset: 12 }, { offset: 3, length: 100 }, { length: 0 }, { suffix: 0 }, { offset: -1 }]) {
      await get(`range ${JSON.stringify(range)}`, "a.txt", { range });
    }
    for (const header of ["bytes=0-4", "bytes=-5", "bytes=6-", "bytes=20-30", "bytes=0-1,3-4", "bytes=4-2", "items=0-1", "bytes=-0", "bytes=0-100"]) {
      await get(`Range ${header}`, "a.txt", { range: new Headers({ range: header }) });
    }
    await get("whole", "empty");
    await get("range offset 0", "empty", { range: { offset: 0 } });
    await get("range suffix 1", "empty", { range: { suffix: 1 } });
    await get("whole", "exact");
    for (const range of [{ offset: CHUNK - 1, length: 5 }, { offset: CHUNK - 1 }, { suffix: 1 }, { offset: 0, length: CHUNK }]) await get(`range ${JSON.stringify(range)}`, "exact", { range });
    await get("whole", "big");
    for (const range of [{ offset: CHUNK - 3, length: 6 }, { offset: 2 * CHUNK - 1, length: 10 }, { offset: CHUNK, length: CHUNK }, { suffix: 3 }, { suffix: CHUNK + 5 }, { offset: 5, length: 2 * CHUNK }, { offset: big.length - 1 }, { offset: big.length }]) await get(`range ${JSON.stringify(range)}`, "big", { range });

    const etag = (await b.head("a.txt")).etag;
    const past = new Date(Date.now() - 3600_000);
    const future = new Date(Date.now() + 3600_000);
    const conditions = [["etagMatches right", { etagMatches: etag }], ["etagMatches wrong", { etagMatches: "nope" }], ["etagDoesNotMatch right", { etagDoesNotMatch: etag }], ["etagDoesNotMatch wrong", { etagDoesNotMatch: "nope" }], ["uploadedBefore past", { uploadedBefore: past }], ["uploadedBefore future", { uploadedBefore: future }], ["uploadedAfter past", { uploadedAfter: past }], ["uploadedAfter future", { uploadedAfter: future }], ["match and after future", { etagMatches: etag, uploadedAfter: future }], ["If-None-Match header", new Headers({ "if-none-match": `"${etag}"` })], ["If-Match header wrong", new Headers({ "if-match": '"nope"' })], ["If-None-Match *", new Headers({ "if-none-match": "*" })]];
    for (const [name, onlyIf] of conditions) await get(`onlyIf ${name}`, "a.txt", { onlyIf });
    await put("a.txt", "changed", { onlyIf: { etagMatches: "nope" } });
    await put("new-if-none", "v", { onlyIf: { etagDoesNotMatch: "x" } });
    await put("new-if-match", "v", { onlyIf: { etagMatches: "x" } });
    await get("after refused put", "a.txt");

    await step("list", async () => listed(await b.list()));
    await step("list prefix dir/", async () => listed(await b.list({ prefix: "dir/" })));
    await step("list delimiter /", async () => listed(await b.list({ delimiter: "/" })));
    await step("list prefix dir/ delimiter /", async () => listed(await b.list({ prefix: "dir/", delimiter: "/" })));
    await step("list prefix dir delimiter /", async () => listed(await b.list({ prefix: "dir", delimiter: "/" })));
    await step("list startAfter dir/c", async () => listed(await b.list({ startAfter: "dir/c" })));
    await step("list include", async () => listed(await b.list({ prefix: "a", include: ["httpMetadata", "customMetadata"] })));
    await step("list limit 0", async () => listed(await b.list({ limit: 0 })));
    await step("list pages of 3", async () => { const keys = []; let cursor; let pages = 0; do { const l = await b.list({ limit: 3, cursor }); keys.push(l.objects.map((o) => o.key).join(",")); cursor = l.truncated ? l.cursor : undefined; pages++; } while (cursor && pages < 20); return JSON.stringify(keys); });
    await step("list pages of 2 delimiter /", async () => { const seen = []; let cursor; let pages = 0; do { const l = await b.list({ limit: 2, cursor, delimiter: "/" }); seen.push(l.objects.map((o) => o.key).concat(l.delimitedPrefixes.map((p) => "[" + p + "]")).join(",")); cursor = l.truncated ? l.cursor : undefined; pages++; } while (cursor && pages < 20); return JSON.stringify(seen); });

    await step("list pages of 1 after z", async () => { const keys = []; let cursor; let pages = 0; do { const l = await b.list({ limit: 1, cursor, startAfter: "z" }); keys.push(l.objects.map((o) => o.key).join(",")); cursor = l.truncated ? l.cursor : undefined; pages++; } while (cursor && pages < 20); return JSON.stringify(keys); });
    await step("list pages of 1 after z delimiter /", async () => { const seen = []; let cursor; let pages = 0; do { const l = await b.list({ limit: 1, cursor, startAfter: "z", delimiter: "/" }); seen.push(l.objects.map((o) => o.key).concat(l.delimitedPrefixes.map((p) => "[" + p + "]")).join(",")); cursor = l.truncated ? l.cursor : undefined; pages++; } while (cursor && pages < 20); return JSON.stringify(seen); });
    await step("delete z", async () => String(await b.delete("z")));
    await step("delete missing", async () => String(await b.delete("missing")));
    await step("delete several", async () => String(await b.delete(["dir/b", "dir/c", "missing"])));
    await step("list after deletes", async () => listed(await b.list()));
    await put("big", "small now");
    await get("replaced", "big");
    await step("key of 1025 bytes", async () => show(await b.put("k".repeat(1025), "v")));
    return new Response(lines.join("\n") + "\n");
  },
};
