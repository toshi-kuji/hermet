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
    if (new URL(request.url).pathname === "/regression") {
      const check = (cond, msg) => { if (!cond) throw new Error(msg); };
      const eq = (got, want, msg) => check(JSON.stringify(got) === JSON.stringify(want), `${msg}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
      const decodeCursor = (c) => new TextDecoder().decode(Uint8Array.from(atob(c), (ch) => ch.charCodeAt(0)));
      const clear = async () => { for (;;) { const l = await b.list(); if (l.objects.length > 0) await b.delete(l.objects.map((o) => o.key)); if (!l.truncated) break; } };
      await clear();
      const seed = [
        "g/01", "g/02", "g/03", "g/04", "h", "i/1", "i/2", "j",
        "per%20", "per%cent", "per_cent", "perXcent",
        "é/1", "é/2", "ê/1",
        "a\uD7FF/1", "a\uD7FF/2", "a\uE000/1",
        "\uFF5E/1", "\u{1F600}/a", "\u{1F600}/b", "\u{1F601}/a",
        "a\u{10FFFF}/1", "a\u{10FFFF}/2", "b/1",
        "\u{10FFFF}/1", "\u{10FFFF}/2",
      ];
      for (const k of seed) await b.put(k, k);
      const keys = async (opts) => (await b.list(opts)).objects.map((o) => o.key);
      eq(await keys({ prefix: "per%" }), ["per%20", "per%cent"], "per% prefix");
      eq(await keys({ prefix: "é" }), ["é/1", "é/2"], "2-byte UTF-8 prefix");
      eq(await keys({ prefix: "a\uD7FF" }), ["a\uD7FF/1", "a\uD7FF/2"], "U+D7FF surrogate-skip prefix");
      eq(await keys({ prefix: "\u{1F600}" }), ["\u{1F600}/a", "\u{1F600}/b"], "4-byte UTF-8 prefix");
      eq(await keys({ prefix: "a\u{10FFFF}" }), ["a\u{10FFFF}/1", "a\u{10FFFF}/2"], "U+10FFFF carry prefix");
      eq(await keys({ prefix: "\u{10FFFF}" }), ["\u{10FFFF}/1", "\u{10FFFF}/2"], "all-U+10FFFF unbounded prefix");
      const maxDelim = await b.list({ prefix: "\u{10FFFF}", delimiter: "/" });
      eq(maxDelim.objects, [], "all-U+10FFFF delimiter objects");
      eq(maxDelim.delimitedPrefixes, ["\u{10FFFF}/"], "all-U+10FFFF delimiter prefixes");
      eq(maxDelim.truncated, false, "all-U+10FFFF delimiter not truncated");
      // Delimited pagination ending on a multi-key group must set cursor to the group's last key
      const p1 = await b.list({ limit: 1, startAfter: "f", delimiter: "/" });
      eq(p1.objects, [], "delimited page 1 objects");
      eq(p1.delimitedPrefixes, ["g/"], "delimited page 1 prefixes");
      eq(p1.truncated, true, "delimited page 1 truncated");
      eq(decodeCursor(p1.cursor), "g/04", "delimited page 1 cursor is last key of g/");
      const p2 = await b.list({ limit: 1, cursor: p1.cursor, delimiter: "/" });
      eq(p2.objects.map((o) => o.key), ["h"], "delimited page 2 objects");
      eq(p2.delimitedPrefixes, [], "delimited page 2 prefixes");
      eq(p2.truncated, true, "delimited page 2 truncated");
      const p3 = await b.list({ limit: 1, cursor: p2.cursor, delimiter: "/" });
      eq(p3.delimitedPrefixes, ["i/"], "delimited page 3 prefixes");
      eq(decodeCursor(p3.cursor), "i/2", "delimited page 3 cursor is last key of i/");
      const p4 = await b.list({ limit: 1, cursor: p3.cursor, delimiter: "/" });
      eq(p4.objects.map((o) => o.key), ["j"], "delimited page 4 objects");
      // startAfter inside a delimited group under a prefix
      const midGroup = await b.list({ prefix: "g", startAfter: "g/02", delimiter: "/" });
      eq(midGroup.objects, [], "mid-group objects");
      eq(midGroup.delimitedPrefixes, ["g/"], "mid-group prefix");
      eq(midGroup.truncated, false, "mid-group not truncated");
      // Multi-byte UTF-8 delimiter
      const utf8Delim = await b.list({ prefix: "\u{1F600}", delimiter: "/" });
      eq(utf8Delim.delimitedPrefixes, ["\u{1F600}/"], "4-byte prefix with delimiter");
      eq(utf8Delim.truncated, false, "4-byte prefix with delimiter not truncated");
      // Admin /__hermet_dev/list prefix range queries
      const adminList = async (prefix) => (await (await env.ADMIN.fetch(`http://r2/__hermet_dev/list?prefix=${encodeURIComponent(prefix)}`)).json()).objects.map((o) => o.key);
      eq(await adminList("per%"), ["per%20", "per%cent"], "admin per% prefix");
      eq(await adminList("a\uD7FF/"), ["a\uD7FF/1", "a\uD7FF/2"], "admin U+D7FF prefix");
      eq(await adminList("a\u{10FFFF}/"), ["a\u{10FFFF}/1", "a\u{10FFFF}/2"], "admin U+10FFFF carry prefix");
      eq(await adminList("\u{10FFFF}/"), ["\u{10FFFF}/1", "\u{10FFFF}/2"], "admin all-U+10FFFF prefix");
      await clear();
      return new Response("ok\n");
    }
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
