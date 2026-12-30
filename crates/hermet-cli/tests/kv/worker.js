// Calls on a KV namespace and what each gives, as text: the same Worker runs on wrangler dev and, by workerd alone, on
// hermet dev's stand-in (src/dev/kv.js), and run.sh compares the two. GET /run answers one line per call.
// An expiration is shown as its distance from now, rounded to 10 seconds, and a time in an error as <a time>
// (the times themselves differ by run).
const hex = (buffer) => [...new Uint8Array(buffer)].map((b) => b.toString(16).padStart(2, "0")).join("");
const near = (t) => (typeof t === "number" ? `now+${Math.round((t - Date.now() / 1000) / 10) * 10}` : t);
const listed = (l) => JSON.stringify({ keys: l.keys.map((k) => ({ ...k, expiration: near(k.expiration) })), list_complete: l.list_complete, cursor: l.cursor === undefined ? undefined : typeof l.cursor, cacheStatus: l.cacheStatus });

export default {
  async fetch(request, env) {
    const kv = env.KV;
    if (new URL(request.url).pathname === "/regression") {
      const check = (cond, msg) => { if (!cond) throw new Error(msg); };
      const eq = (got, want, msg) => check(JSON.stringify(got) === JSON.stringify(want), `${msg}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
      const b64 = (s) => btoa(String.fromCharCode(...new TextEncoder().encode(s)));
      const clear = async () => { for (;;) { const l = await kv.list(); for (const k of l.keys) await kv.delete(k.name); if (l.list_complete) break; } };
      await clear();
      const seed = [
        "a", "dir/", "dir/a", "dir/b", "dir0",
        "per%20", "per%cent", "per_cent", "perXcent",
        "é/1", "é/2", "ê/1",
        "a\uD7FF/1", "a\uD7FF/2", "a\uE000/1",
        "\uFF5E/1", "\u{1F600}/a", "\u{1F600}/b", "\u{1F601}/a",
        "a\u{10FFFF}/1", "a\u{10FFFF}/2", "b/1",
        "\u{10FFFF}", "\u{10FFFF}/1", "\u{10FFFF}\u{10FFFF}/2",
      ];
      for (const k of seed) await kv.put(k, k);
      const names = async (opts) => (await kv.list(opts)).keys.map((k) => k.name);
      eq(await names({ prefix: "per%" }), ["per%20", "per%cent"], "per% prefix");
      eq(await names({ prefix: "é" }), ["é/1", "é/2"], "2-byte UTF-8 prefix");
      eq(await names({ prefix: "a\uD7FF" }), ["a\uD7FF/1", "a\uD7FF/2"], "U+D7FF surrogate-skip prefix");
      eq(await names({ prefix: "\u{1F600}" }), ["\u{1F600}/a", "\u{1F600}/b"], "4-byte UTF-8 prefix");
      eq(await names({ prefix: "a\u{10FFFF}" }), ["a\u{10FFFF}/1", "a\u{10FFFF}/2"], "U+10FFFF carry prefix");
      eq(await names({ prefix: "\u{10FFFF}" }), ["\u{10FFFF}", "\u{10FFFF}/1", "\u{10FFFF}\u{10FFFF}/2"], "all-U+10FFFF unbounded prefix");
      eq(await names({ prefix: "dir/" }), ["dir/", "dir/a", "dir/b"], "prefix exact match");
      eq(await names({ prefix: "dir/", cursor: b64("a") }), ["dir/", "dir/a", "dir/b"], "cursor before prefix");
      eq(await names({ prefix: "dir/", cursor: b64("dir/") }), ["dir/a", "dir/b"], "cursor equal to prefix");
      eq(await names({ prefix: "dir/", cursor: b64("dir/a") }), ["dir/b"], "cursor inside prefix");
      const past = await kv.list({ prefix: "dir/", cursor: b64("dir0") });
      eq(past.keys, [], "cursor at upper bound");
      eq(past.list_complete, true, "cursor at upper bound list_complete");
      const p1 = await kv.list({ prefix: "dir/", limit: 2 });
      eq(p1.keys.map((k) => k.name), ["dir/", "dir/a"], "prefix page 1");
      eq(p1.list_complete, false, "prefix page 1 truncated");
      const p2 = await kv.list({ prefix: "dir/", limit: 2, cursor: p1.cursor });
      eq(p2.keys.map((k) => k.name), ["dir/b"], "prefix page 2");
      eq(p2.list_complete, true, "prefix page 2 complete");
      await clear();
      return new Response("ok\n");
    }
    const lines = [];
    const step = async (name, run) => { try { lines.push(`${name} -> ${await run()}`); } catch (e) { lines.push(`${name} -> ERROR ${String(e.message).split("\n")[0].replace(/\b1\d{9}\b/, "<a time>")}`); } };
    const put = (name, key, value, options) => step(`put ${name}`, async () => String(await kv.put(key, value, options)));
    const text = (name, key) => step(`get ${name}`, async () => JSON.stringify(await kv.get(key)));
    const listAll = async (name, options) => step(`list ${name}`, async () => listed(await kv.list(options)));

    for (;;) { const l = await kv.list(); for (const k of l.keys) await kv.delete(k.name); if (l.list_complete) break; }
    await put("text", "a", "hello");
    await put("empty value", "empty", "");
    await put("bytes", "bytes", new Uint8Array([0, 1, 2, 255, 128]).buffer);
    await put("stream", "stream", new Response("from a stream").body);
    await put("json", "json", JSON.stringify({ a: [1, 2], b: "é" }));
    await put("with metadata", "meta", "m", { metadata: { n: 1, s: "é", o: { deep: true } } });
    await put("with ttl 60", "ttl60", "t", { expirationTtl: 60 });
    await put("with ttl 3600 and metadata", "ttl3600", "t", { expirationTtl: 3600, metadata: "just a string" });
    await put("with expiration", "at", "t", { expiration: Math.floor(Date.now() / 1000) + 600 });
    await put("with expiration and ttl", "both", "t", { expiration: Math.floor(Date.now() / 1000) + 600, expirationTtl: 1200 });
    for (const [name, options] of [["ttl 59", { expirationTtl: 59 }], ["ttl 0", { expirationTtl: 0 }], ["ttl -1", { expirationTtl: -1 }], ["ttl 1.5", { expirationTtl: 1.5 }], ["ttl text", { expirationTtl: "abc" }], ["expiration in the past", { expiration: 1000 }], ["expiration in 30 s", { expiration: Math.floor(Date.now() / 1000) + 30 }], ["metadata of 1025 bytes", { metadata: "x".repeat(1023) }], ["metadata of 1024 bytes", { metadata: "x".repeat(1022) }]]) await put(`refused or not: ${name}`, "r", "v", options);
    for (const key of ["dir/b", "dir/c", "dir/sub/d", "sp ace", "per%cent", "q?x=1&y", "hash#tag", "plus+sign", "é/ü", "～", "\u{1F600}", "a\nb", ".", "..", "...", "x".repeat(512)]) await put(`key ${JSON.stringify(key.length > 40 ? `x × ${key.length}` : key)}`, key, `value of ${key.slice(0, 20)}`);
    await put("key of 513 bytes", "x".repeat(513), "v");
    await put("key of 512 bytes in 256 characters", "é".repeat(256), "v");
    await put("key of 514 bytes in 257 characters", "é".repeat(257), "v");
    await put("empty key", "", "v");
    await put("undefined value", "undef", undefined);
    await put("null value", "null", null);
    await put("number value", "number", 42);
    await put("object value", "object", { a: 1 });

    await text("text", "a");
    await text("missing", "missing");
    await text("empty value", "empty");
    await text("empty key", "");
    for (const key of ["sp ace", "per%cent", "q?x=1&y", "hash#tag", "plus+sign", "é/ü", "～", "\u{1F600}", "a\nb", ".", "..", "...", "r", "both", "undef", "null", "number", "object"]) await text(`key ${JSON.stringify(key)}`, key);
    await step("get 512 x", async () => JSON.stringify(await kv.get("x".repeat(512))));
    await step("get 513 x", async () => JSON.stringify(await kv.get("x".repeat(513))));
    await step("get as text", async () => JSON.stringify(await kv.get("a", "text")));
    await step("get as json", async () => JSON.stringify(await kv.get("json", "json")));
    await step("get text as json", async () => JSON.stringify(await kv.get("a", "json")));
    await step("get as arrayBuffer", async () => hex(await kv.get("bytes", "arrayBuffer")));
    await step("get as stream", async () => await new Response(await kv.get("stream", "stream")).text());
    await step("get with type in options", async () => hex(await kv.get("bytes", { type: "arrayBuffer", cacheTtl: 60 })));
    await step("get with cacheTtl 30", async () => JSON.stringify(await kv.get("a", { cacheTtl: 30 })));
    await step("get as an unknown type", async () => JSON.stringify(await kv.get("a", "nope")));
    await step("get missing as json", async () => JSON.stringify(await kv.get("missing", "json")));
    await step("get missing as arrayBuffer", async () => JSON.stringify(await kv.get("missing", "arrayBuffer")));
    await step("get many", async () => JSON.stringify([...(await kv.get(["a", "missing", "json", "sp ace"]))]));
    await step("get many as json", async () => JSON.stringify([...(await kv.get(["json", "missing"], "json"))]));
    await step("get many, one not json", async () => JSON.stringify([...(await kv.get(["json", "a"], "json"))]));
    await step("get many, none", async () => JSON.stringify([...(await kv.get([]))]));
    await put("the JSON null, with metadata", "json-null", "null", { metadata: { a: 1 } });
    await put("a key named __proto__", "__proto__", "p", { metadata: { p: 1 } });
    await step("get many with an empty value", async () => JSON.stringify([...(await kv.get(["empty", "a"]))]));
    await step("get many as json with an empty value", async () => JSON.stringify([...(await kv.get(["empty", "json"], "json"))]));
    await step("get many as json, the JSON null", async () => JSON.stringify([...(await kv.get(["json-null", "json"], "json"))]));
    await step("get many, a key named __proto__", async () => JSON.stringify([...(await kv.get(["__proto__", "a"]))]));
    await step("getWithMetadata many with an empty value", async () => JSON.stringify([...(await kv.getWithMetadata(["empty", "meta"]))]));
    await step("getWithMetadata many as json, the JSON null", async () => JSON.stringify([...(await kv.getWithMetadata(["json-null", "meta"], "json"))]));
    await put("the JSON null, no metadata given", "json-null-bare", "null");
    await put("the JSON null, with the metadata null", "json-null-meta-null", "null", { metadata: null });
    await step("getWithMetadata many as json, the JSON null with metadata, without, with the metadata null, and a key that is not there", async () => JSON.stringify([...(await kv.getWithMetadata(["json-null", "json-null-bare", "json-null-meta-null", "json", "missing"], "json"))]));
    await step("get one, the JSON null without metadata", async () => JSON.stringify(await kv.getWithMetadata("json-null-bare", "json")));
    await step("get one, the JSON null with the metadata null", async () => JSON.stringify(await kv.getWithMetadata("json-null-meta-null", "json")));
    await step("getWithMetadata many, a key named __proto__", async () => JSON.stringify([...(await kv.getWithMetadata(["__proto__", "meta"]))]));
    await step("get one, the JSON null", async () => JSON.stringify(await kv.getWithMetadata("json-null", "json")));
    await step("get 101 keys", async () => JSON.stringify([...(await kv.get(Array.from({ length: 101 }, (_, i) => `k${i}`)))].length));
    const withMeta = (name, key, type) => step(`getWithMetadata ${name}`, async () => { const r = await kv.getWithMetadata(key, type); return JSON.stringify({ ...r, value: r.value instanceof ArrayBuffer ? hex(r.value) : r.value }); });
    await withMeta("plain", "a");
    await withMeta("metadata", "meta");
    await withMeta("string metadata", "ttl3600");
    await withMeta("missing", "missing");
    await withMeta("as arrayBuffer", "bytes", "arrayBuffer");
    await withMeta("1024 bytes of metadata", "r");
    await step("getWithMetadata many", async () => JSON.stringify([...(await kv.getWithMetadata(["meta", "a", "missing"]))]));

    const sized = (n) => { const v = new Uint8Array(n); v[n - 1] = 7; return v; };
    for (const n of [2 * 1024 * 1024 - 1024, 2 * 1024 * 1024 + 1, 5 * 1024 * 1024 + 3, 25 * 1024 * 1024]) {
      await put(`a value of ${n} bytes`, "large", sized(n));
      await step(`get a value of ${n} bytes`, async () => { const v = new Uint8Array(await kv.get("large", "arrayBuffer")); return `${v.length} bytes, the last is ${v[v.length - 1]}`; });
    }
    await put("a value of 25 MiB + 1", "large", sized(25 * 1024 * 1024 + 1));
    await step("delete the large value", async () => String(await kv.delete("large")));
    await listAll("all");
    await listAll("prefix dir/", { prefix: "dir/" });
    await listAll("prefix dir/sub", { prefix: "dir/sub" });
    await listAll("prefix nothing", { prefix: "zzz" });
    await listAll("prefix é", { prefix: "é" });
    await listAll("prefix with a percent", { prefix: "per%" });
    await listAll("limit 3", { limit: 3 });
    for (const limit of [0, -1, 1.5, 1000, 1001, "abc", null]) await listAll(`limit ${JSON.stringify(limit)}`, { limit, prefix: "dir/" });
    await step("list in pages of 4", async () => { const names = []; let cursor; let pages = 0; for (;;) { const l = await kv.list({ limit: 4, cursor }); pages++; names.push(...l.keys.map((k) => k.name.length > 40 ? `(${k.name.length})` : k.name)); if (l.list_complete) break; cursor = l.cursor; } return JSON.stringify({ pages, names }); });
    await listAll("a cursor that is not one", { cursor: "nope" });
    await listAll("an empty cursor", { cursor: "" });

    await step("delete", async () => String(await kv.delete("a")));
    await text("after delete", "a");
    await step("delete missing", async () => String(await kv.delete("missing")));
    await step("delete empty key", async () => String(await kv.delete("")));
    await put("overwrite keeps no metadata", "meta", "m2");
    await withMeta("after overwrite", "meta");
    await put("overwrite drops the ttl", "ttl60", "t2");
    await listAll("after overwrites", { prefix: "ttl" });
    await listAll("after overwrites", { prefix: "meta" });
    for (;;) { const l = await kv.list(); for (const k of l.keys) await kv.delete(k.name); if (l.list_complete) break; }
    await listAll("after deleting all");
    return new Response(lines.join("\n") + "\n");
  },
};
