// hermet dev: a local stand-in for one KV namespace. A Durable Object with SQLite storage keeps the keys (so they
// outlive a restart) and answers the requests of workerd's KV binding: GET, PUT and DELETE /<key>, GET / (list) and
// POST /bulk/get (get with a list of keys). The limits, the refusals and their words follow Wrangler's local KV
// (tests/kv/run.sh compares the two). Unlike KV, a write is read back at once everywhere (there is one place).
import { DurableObject } from "cloudflare:workers";

const MIN_TTL = 60;
const MIN_CACHE_TTL = 30;
const MAX_LIST = 1000;
const MAX_KEY_BYTES = 512;
const MAX_METADATA_BYTES = 1024;
const MAX_VALUE_BYTES = 25 * 1024 * 1024;
const MAX_BULK_KEYS = 100;
// A value is kept in pieces of this size: one SQLite value cannot hold 25 MiB
const PIECE = 1024 * 1024;
const encoder = new TextEncoder();
const bytes = (text) => encoder.encode(text).length;
// Whether a comes after b in UTF-8 byte order
function later(a, b) {
  const x = encoder.encode(a);
  const y = encoder.encode(b);
  for (let i = 0; i < Math.min(x.length, y.length); i++) if (x[i] !== y[i]) return x[i] > y[i];
  return x.length > y.length;
}
// Exclusive UTF-8 upper bound for keys starting with prefix, or undefined if unbounded
function prefixEnd(prefix) {
  let i = prefix.length;
  while (i > 0) {
    let cp = prefix.charCodeAt(i - 1);
    let start = i - 1;
    if (cp >= 0xdc00 && cp <= 0xdfff && start > 0) {
      const hi = prefix.charCodeAt(start - 1);
      if (hi >= 0xd800 && hi <= 0xdbff) {
        cp = ((hi - 0xd800) << 10) + (cp - 0xdc00) + 0x10000;
        start--;
      }
    }
    if (cp < 0x10ffff) {
      const next = cp >= 0xd7ff && cp <= 0xdfff ? 0xe000 : cp + 1;
      return prefix.slice(0, start) + String.fromCodePoint(next);
    }
    i = start;
  }
  return undefined;
}
// The binding puts the status text, not the body, in the error it throws
class Refusal extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}
const base64 = (text) => btoa(String.fromCharCode(...encoder.encode(text)));
const fromBase64 = (text) => {
  try {
    return new TextDecoder().decode(Uint8Array.from(atob(text.replace(/-/g, "+").replace(/_/g, "/").replace(/[^A-Za-z0-9+/]/g, "")), (c) => c.charCodeAt(0)));
  } catch {
    return "";
  }
};
const checkKeyLength = (key) => {
  if (bytes(key) > MAX_KEY_BYTES) throw new Refusal(414, `UTF-8 encoded length of ${bytes(key)} exceeds key length limit of ${MAX_KEY_BYTES}.`);
};
const checkKey = (key) => {
  if (key === "") throw new Refusal(400, "Key names must not be empty");
  if (key === "." || key === "..") throw new Refusal(400, `Illegal key name "${key}". Please use a different name.`);
  checkKeyLength(key);
};
const checkCacheTtl = (ttl) => {
  if (ttl !== undefined && ttl !== null && (Number.isNaN(ttl) || ttl < MIN_CACHE_TTL)) throw new Refusal(400, `Invalid cache_ttl of ${ttl}. Cache TTL must be at least ${MIN_CACHE_TTL}.`);
};

export class Namespace extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    // kv.value is the first piece of the value; kv_rest has the pieces after it
    ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS kv (key TEXT PRIMARY KEY, value BLOB NOT NULL, expiration INTEGER, metadata TEXT)");
    ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS kv_rest (key TEXT NOT NULL, n INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY (key, n))");
    ctx.storage.sql.exec("CREATE INDEX IF NOT EXISTS kv_expiration ON kv (expiration) WHERE expiration IS NOT NULL");
  }

  async fetch(request) {
    try {
      return await this.answer(request);
    } catch (e) {
      // The status text takes ASCII only: other characters of the message (a value the caller sent) become ?
      if (e instanceof Refusal) return new Response(e.message, { status: e.status, statusText: e.message.replace(/[^\x20-\x7e]/g, "?") });
      throw e;
    }
  }

  async answer(request) {
    const sql = this.ctx.storage.sql;
    const url = new URL(request.url);
    const now = Math.floor(Date.now() / 1000);
    // Read first: an answer sent while the body is still unread leaves the binding's put waiting for ever
    const body = request.method === "PUT" || request.method === "POST" ? await request.arrayBuffer() : undefined;
    this.ctx.storage.transactionSync(() => {
      sql.exec("DELETE FROM kv_rest WHERE key IN (SELECT key FROM kv WHERE expiration IS NOT NULL AND expiration <= ?)", now);
      sql.exec("DELETE FROM kv WHERE expiration IS NOT NULL AND expiration <= ?", now);
    });
    const remove = (key) => {
      sql.exec("DELETE FROM kv_rest WHERE key = ?", key);
      sql.exec("DELETE FROM kv WHERE key = ?", key);
    };
    const read = (key) => {
      const row = sql.exec("SELECT value, expiration, metadata FROM kv WHERE key = ?", key).toArray()[0];
      if (!row) return row;
      const rest = sql.exec("SELECT data FROM kv_rest WHERE key = ? ORDER BY n", key).toArray();
      if (rest.length === 0) return row;
      const whole = new Uint8Array(row.value.byteLength + rest.reduce((sum, r) => sum + r.data.byteLength, 0));
      let at = 0;
      for (const piece of [row.value, ...rest.map((r) => r.data)]) {
        whole.set(new Uint8Array(piece), at);
        at += piece.byteLength;
      }
      return { ...row, value: whole.buffer };
    };

    if (request.method === "POST" && url.pathname === "/bulk/get") {
      const asked = JSON.parse(new TextDecoder().decode(body));
      const type = asked.type;
      if (type && type !== "text" && type !== "json") throw new Refusal(400, `"${type}" is not a valid type. Use "json" or "text"`);
      if (asked.keys.length > MAX_BULK_KEYS) throw new Refusal(400, `You can request a maximum of ${MAX_BULK_KEYS} keys`);
      if (asked.keys.length < 1) throw new Refusal(400, "You must request a minimum of 1 key");
      // A plain object, as in Wrangler's local KV: a key named __proto__ is not in the answer there either
      const found = {};
      let total = 0;
      for (const key of asked.keys) {
        checkKey(key);
        checkCacheTtl(asked.cacheTtl);
        const row = read(key);
        const text = row ? new TextDecoder().decode(row.value) : "";
        // Counted in characters, as Wrangler's local KV counts
        total += text.length;
        let value = null;
        if (row) {
          try {
            value = type === "json" ? JSON.parse(text) : text;
          } catch {
            throw new Refusal(400, `At least one of the requested keys corresponds to a non-${type} value`);
          }
        }
        // A key that is there answers with its metadata whatever its value is, the JSON value null too (as Wrangler
        // 4.172.1's local KV does; 4.162.0's answered a bare null for it). A key that is not there is a bare null
        found[key] = row && asked.withMetadata ? { value, metadata: row.metadata === null ? null : JSON.parse(row.metadata) } : value;
      }
      if (total > MAX_VALUE_BYTES) throw new Refusal(413, `Total size of request exceeds the limit of ${MAX_VALUE_BYTES / 1024 / 1024}MB`);
      return Response.json(found);
    }

    let key;
    try {
      key = decodeURIComponent(url.pathname.slice(1));
    } catch {
      throw new Refusal(400, "Could not URL-decode key name");
    }
    if (request.method === "GET" && key === "") {
      const asked = url.searchParams.get("key_count_limit");
      const limit = asked === null ? MAX_LIST : parseInt(asked);
      if (Number.isNaN(limit) || limit < 1) throw new Refusal(400, `Invalid key_count_limit of ${limit}. Please specify an integer greater than 0.`);
      if (limit > MAX_LIST) throw new Refusal(400, `Invalid key_count_limit of ${limit}. Please specify an integer less than ${MAX_LIST}.`);
      const prefix = url.searchParams.get("prefix") ?? "";
      checkKeyLength(prefix);
      // The cursor is the last key of the page before, in base64 (anything else is read as some key all the same)
      const cursor = url.searchParams.get("cursor");
      const after = cursor === null ? "" : fromBase64(cursor);
      const upper = prefixEnd(prefix);
      const usePrefix = later(prefix, after);
      const op = usePrefix ? ">=" : ">";
      const lower = usePrefix ? prefix : after;
      const rows = upper === undefined
        ? sql.exec(`SELECT key, expiration, metadata FROM kv WHERE key ${op} ?1 ORDER BY key LIMIT ?2`, lower, limit + 1).toArray()
        : sql.exec(`SELECT key, expiration, metadata FROM kv WHERE key ${op} ?1 AND key < ?2 ORDER BY key LIMIT ?3`, lower, upper, limit + 1).toArray();
      const more = rows.length > limit;
      // The binding wants each metadata as the JSON text it was given
      const keys = rows.slice(0, limit).map((r) => ({ name: r.key, ...(r.expiration === null ? {} : { expiration: r.expiration }), ...(r.metadata === null ? {} : { metadata: r.metadata }) }));
      return Response.json({ keys, list_complete: !more, ...(more ? { cursor: base64(keys[keys.length - 1].name) } : {}), cacheStatus: null });
    }
    if (request.method === "GET") {
      const cacheTtl = url.searchParams.get("cache_ttl");
      checkKey(key);
      checkCacheTtl(cacheTtl === null ? undefined : parseInt(cacheTtl));
      const row = read(key);
      if (!row) throw new Refusal(404, "Not Found");
      const headers = new Headers();
      if (row.expiration !== null) headers.set("CF-Expiration", String(row.expiration));
      if (row.metadata !== null) headers.set("CF-KV-Metadata", row.metadata);
      return new Response(row.value, { headers });
    }
    if (request.method === "PUT") {
      checkKey(key);
      const ttl = url.searchParams.get("expiration_ttl");
      const at = url.searchParams.get("expiration");
      let expiration = null;
      if (ttl !== null) {
        const seconds = parseInt(ttl);
        if (Number.isNaN(seconds) || seconds <= 0) throw new Refusal(400, `Invalid expiration_ttl of ${ttl}. Please specify integer greater than 0.`);
        if (seconds < MIN_TTL) throw new Refusal(400, `Invalid expiration_ttl of ${ttl}. Expiration TTL must be at least ${MIN_TTL}.`);
        expiration = now + seconds;
      } else if (at !== null) {
        const time = parseInt(at);
        if (Number.isNaN(time) || time <= now) throw new Refusal(400, `Invalid expiration of ${at}. Please specify integer greater than the current number of seconds since the UNIX epoch.`);
        if (time < now + MIN_TTL) throw new Refusal(400, `Invalid expiration of ${at}. Expiration times must be at least ${MIN_TTL} seconds in the future.`);
        expiration = time;
      }
      const metadata = request.headers.get("CF-KV-Metadata");
      if (metadata !== null) {
        if (bytes(metadata) > MAX_METADATA_BYTES) throw new Refusal(413, `Metadata length of ${bytes(metadata)} exceeds limit of ${MAX_METADATA_BYTES}.`);
        try {
          JSON.parse(metadata);
        } catch {
          throw new Refusal(400, "Metadata is not valid JSON");
        }
      }
      if (body.byteLength > MAX_VALUE_BYTES) throw new Refusal(413, `Value length of ${body.byteLength} exceeds limit of ${MAX_VALUE_BYTES}.`);
      // All the pieces or none
      this.ctx.storage.transactionSync(() => {
        remove(key);
        sql.exec("INSERT INTO kv (key, value, expiration, metadata) VALUES (?, ?, ?, ?)", key, body.slice(0, PIECE), expiration, metadata);
        for (let n = 1; n * PIECE < body.byteLength; n++) sql.exec("INSERT INTO kv_rest (key, n, data) VALUES (?, ?, ?)", key, n, body.slice(n * PIECE, (n + 1) * PIECE));
      });
      return new Response(null);
    }
    if (request.method === "DELETE") {
      checkKey(key);
      this.ctx.storage.transactionSync(() => remove(key));
      return new Response(null);
    }
    return new Response(null, { status: 405 });
  }
}

export default {
  fetch: (request, env) => env.NAMESPACE.get(env.NAMESPACE.idFromName("namespace")).fetch(request),
};
