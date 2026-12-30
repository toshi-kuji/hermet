// hermet dev: a local stand-in for one R2 bucket. It keeps objects in workerd's own SQLite (a Durable Object, so they
// outlive a restart) and answers the requests of workerd's R2 binding. Written to follow the R2 simulator of the
// Wrangler version Hermet is tested with (miniflare's bucket worker), and compared with wrangler dev on the same calls.
//
// How the binding talks (not a public protocol; it belongs to the pinned workerd):
// - head, get, list: a GET whose header cf-r2-request is the JSON of the call
// - put, delete: a PUT whose body starts with that JSON (cf-r2-metadata-size bytes of it), then the value
// - an answer is the JSON of the object (cf-r2-metadata-size bytes), then the value for a get
// - a refusal has a status and the header cf-r2-error: { message, version: 1, v4code }
//
// What it has: head, get (a range by offset, length or suffix, or a Range header; onlyIf), put (HTTP and custom
// metadata, checksums given by the caller are checked, onlyIf), delete (one key or several), list (prefix, delimiter,
// limit, cursor, startAfter, include). What it does not have: multipart uploads (refused), the size limits and the
// consistency of R2 itself.
//
// A value is kept in rows of at most 1 MiB (a row of the Durable Object's SQLite cannot hold more than 2 MB).
import { DurableObject } from "cloudflare:workers";

const CHUNK = 1024 * 1024;
const MAX_KEY_BYTES = 1024;
const MAX_LIST_KEYS = 1000;
const encoder = new TextEncoder();
const decoder = new TextDecoder();
const hex = (buffer) => [...new Uint8Array(buffer)].map((b) => b.toString(16).padStart(2, "0")).join("");

class Refusal extends Error {
  constructor(status, message, v4code) {
    super(message);
    this.status = status;
    this.v4code = v4code;
  }
}
const noSuchKey = () => new Refusal(404, "The specified key does not exist.", 10007);
const invalidRange = () => new Refusal(416, "The requested range is not satisfiable", 10039);
const preconditionFailed = () => new Refusal(412, "At least one of the pre-conditions you specified did not hold.", 10031);
const internal = () => new Refusal(500, "We encountered an internal error. Please try again.", 10001);

// What the binding reads back for an object
const describe = (row, range) => ({
  name: row.key,
  version: row.version,
  size: row.size,
  etag: row.etag,
  uploaded: row.uploaded,
  httpFields: JSON.parse(row.http),
  customFields: Object.entries(JSON.parse(row.custom)).map(([k, v]) => ({ k, v })),
  range,
  checksums: (() => {
    // The MD5 is the ETag of every object here (none is a multipart upload)
    const sums = { ...JSON.parse(row.checksums), md5: row.etag };
    return { 0: sums.md5, 1: sums.sha1, 2: sums.sha256, 3: sums.sha384, 4: sums.sha512 };
  })(),
});

function answer(json, value) {
  const head = encoder.encode(JSON.stringify(json));
  const body = new Uint8Array(head.length + (value ? value.length : 0));
  body.set(head);
  if (value) body.set(value, head.length);
  return new Response(body, { headers: { "cf-r2-metadata-size": String(head.length), "content-type": "application/json", "content-length": String(body.length) } });
}

function refuse(error, object) {
  const headers = { "cf-r2-error": JSON.stringify({ message: error.message, version: 1, v4code: error.v4code }) };
  if (object === undefined) return new Response(null, { status: error.status, headers });
  const head = encoder.encode(JSON.stringify(object));
  return new Response(head, { status: error.status, headers: { ...headers, "cf-r2-metadata-size": String(head.length), "content-type": "application/json" } });
}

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

const includesEtag = (conditions, etag, comparison) => conditions.some((c) => c.type === "wildcard" || (c.value === etag && (c.type === "strong" || comparison === "weak")));

// Whether onlyIf holds for an object (row undefined: there is none)
function holds(cond, row) {
  if (row === undefined) return cond.etagMatches === undefined && cond.uploadedAfter === undefined;
  const cut = cond.secondsGranularity ? (ms) => Math.floor(ms / 1000) * 1000 : (ms) => ms;
  const modified = cut(row.uploaded);
  const ifMatch = cond.etagMatches === undefined || includesEtag(cond.etagMatches, row.etag, "strong");
  const ifNoneMatch = cond.etagDoesNotMatch === undefined || !includesEtag(cond.etagDoesNotMatch, row.etag, "weak");
  const ifModifiedSince = cond.uploadedAfter === undefined || cut(Number(cond.uploadedAfter)) < modified || (cond.etagDoesNotMatch !== undefined && ifNoneMatch);
  const ifUnmodifiedSince = cond.uploadedBefore === undefined || modified < cut(Number(cond.uploadedBefore)) || (cond.etagMatches !== undefined && ifMatch);
  return ifMatch && ifNoneMatch && ifModifiedSince && ifUnmodifiedSince;
}

// The bytes a get asks for, as { start, end } (inclusive), or undefined for the whole value
function rangeOf(call, size) {
  if (call.rangeHeader !== undefined) {
    // One range of a Range header; anything else (several ranges, another unit, outside the value) is the whole value
    const m = /^bytes=(\d*)-(\d*)$/.exec(call.rangeHeader.trim());
    if (!m || (m[1] === "" && m[2] === "")) return undefined;
    if (m[1] === "") {
      const suffix = Number(m[2]);
      return suffix === 0 ? undefined : { start: Math.max(size - suffix, 0), end: size - 1 };
    }
    const start = Number(m[1]);
    const end = m[2] === "" ? size - 1 : Math.min(Number(m[2]), size - 1);
    return start > end || start >= size ? undefined : { start, end };
  }
  if (call.range === undefined) return undefined;
  let { offset, length, suffix } = call.range;
  for (const n of [offset, length, suffix]) if (n !== undefined && Number.isNaN(Number(n))) throw invalidRange();
  if (offset !== undefined) offset = Number(offset);
  if (length !== undefined) length = Number(length);
  if (suffix !== undefined) {
    suffix = Number(suffix);
    if (suffix <= 0) throw invalidRange();
    if (suffix > size) suffix = size;
    offset = size - suffix;
    length = suffix;
  }
  if (offset === undefined) offset = 0;
  if (length === undefined) length = size - offset;
  if (offset < 0 || offset > size || length <= 0) throw invalidRange();
  if (offset + length > size) length = size - offset;
  return { start: offset, end: offset + length - 1 };
}

export class Bucket extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec("CREATE TABLE IF NOT EXISTS objects (key TEXT PRIMARY KEY, version TEXT NOT NULL, size INTEGER NOT NULL, etag TEXT NOT NULL, uploaded INTEGER NOT NULL, checksums TEXT NOT NULL, http TEXT NOT NULL, custom TEXT NOT NULL)");
    this.sql.exec("CREATE TABLE IF NOT EXISTS chunks (version TEXT NOT NULL, n INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY (version, n))");
  }

  row(key) {
    return this.sql.exec("SELECT * FROM objects WHERE key = ?", key).toArray()[0];
  }

  // The bytes start..end (inclusive) of a stored value
  read(row, start, end) {
    const out = new Uint8Array(Math.max(end - start + 1, 0));
    if (out.length === 0) return out;
    const first = Math.floor(start / CHUNK);
    const last = Math.floor(end / CHUNK);
    for (const chunk of this.sql.exec("SELECT n, data FROM chunks WHERE version = ? AND n BETWEEN ? AND ? ORDER BY n", row.version, first, last)) {
      const data = new Uint8Array(chunk.data);
      const base = chunk.n * CHUNK;
      const from = Math.max(start - base, 0);
      const to = Math.min(end - base + 1, data.length);
      out.set(data.subarray(from, to), base + from - start);
    }
    return out;
  }

  remove(key) {
    const old = this.row(key);
    if (!old) return;
    this.sql.exec("DELETE FROM chunks WHERE version = ?", old.version);
    this.sql.exec("DELETE FROM objects WHERE key = ?", key);
  }

  head(call) {
    const row = this.row(call.object);
    if (!row) throw noSuchKey();
    return answer(describe(row, { offset: 0, length: row.size }));
  }

  get(call) {
    const row = this.row(call.object);
    if (!row) throw noSuchKey();
    const whole = { offset: 0, length: row.size };
    if (call.onlyIf !== undefined && !holds(call.onlyIf, row)) return refuse(preconditionFailed(), describe(row, whole));
    const range = rangeOf(call, row.size);
    if (range === undefined) return answer(describe(row, whole), this.read(row, 0, row.size - 1));
    const end = Math.min(range.end, row.size);
    return answer(describe(row, { offset: range.start, length: end - range.start + 1 }), this.read(row, range.start, Math.min(end, row.size - 1)));
  }

  async put(call, value) {
    const sums = { md5: hex(await crypto.subtle.digest("MD5", value)) };
    const given = { md5: call.md5 === undefined ? undefined : hex(Uint8Array.from(atob(call.md5), (c) => c.charCodeAt(0))), sha1: call.sha1, sha256: call.sha256, sha384: call.sha384, sha512: call.sha512 };
    const checksums = {};
    for (const [field, name] of [["md5", "MD5"], ["sha1", "SHA-1"], ["sha256", "SHA-256"], ["sha384", "SHA-384"], ["sha512", "SHA-512"]]) {
      if (given[field] === undefined) continue;
      const computed = field === "md5" ? sums.md5 : hex(await crypto.subtle.digest(name, value));
      if (given[field].toLowerCase() !== computed) throw new Refusal(400, `The ${name} checksum you specified did not match what we received.\nYou provided a ${name} checksum with value: ${given[field]}\nActual ${name} was: ${computed}`, 10037);
      checksums[field] = computed;
    }
    if (call.onlyIf !== undefined && !holds(call.onlyIf, this.row(call.object))) throw preconditionFailed();
    const row = {
      key: call.object,
      version: hex(crypto.getRandomValues(new Uint8Array(16))),
      size: value.length,
      etag: sums.md5,
      uploaded: Date.now(),
      checksums: JSON.stringify(checksums),
      http: JSON.stringify(call.httpFields ?? {}),
      custom: JSON.stringify(Object.fromEntries((call.customFields ?? []).map(({ k, v }) => [k, v]))),
    };
    // The old object goes and the new one arrives together, or neither: a write that fails part way leaves the old one
    this.ctx.storage.transactionSync(() => {
      this.remove(call.object);
      for (let n = 0; n * CHUNK < value.length; n++) this.sql.exec("INSERT INTO chunks (version, n, data) VALUES (?, ?, ?)", row.version, n, value.slice(n * CHUNK, (n + 1) * CHUNK).buffer);
      this.sql.exec("INSERT INTO objects (key, version, size, etag, uploaded, checksums, http, custom) VALUES (?, ?, ?, ?, ?, ?, ?, ?)", row.key, row.version, row.size, row.etag, row.uploaded, row.checksums, row.http, row.custom);
    });
    return answer(describe(row, undefined));
  }

  range(op, lower, upper, limit) {
    return upper === undefined
      ? this.sql.exec(`SELECT * FROM objects WHERE key ${op} ?1 ORDER BY key LIMIT ?2`, lower, limit).toArray()
      : this.sql.exec(`SELECT * FROM objects WHERE key ${op} ?1 AND key < ?2 ORDER BY key LIMIT ?3`, lower, upper, limit).toArray();
  }

  lastInGroup(group) {
    const end = prefixEnd(group);
    const row = end === undefined
      ? this.sql.exec("SELECT key FROM objects WHERE key >= ?1 ORDER BY key DESC LIMIT 1", group).toArray()[0]
      : this.sql.exec("SELECT key FROM objects WHERE key >= ?1 AND key < ?2 ORDER BY key DESC LIMIT 1", group, end).toArray()[0];
    return row.key;
  }

  list(call) {
    const prefix = call.prefix ?? "";
    let limit = call.limit ?? MAX_LIST_KEYS;
    if (limit < 1 || limit > MAX_LIST_KEYS) throw new Refusal(400, "MaxKeys params must be positive integer <= 1000.", 10022);
    const include = call.include ?? [];
    if (include.length > 0) limit = Math.min(limit, 100);
    let after = call.startAfter;
    if (call.cursor !== undefined) {
      const fromCursor = decoder.decode(Uint8Array.from(atob(call.cursor), (c) => c.charCodeAt(0)));
      // The later of the two, in the order the keys are kept in (UTF-8 bytes, as SQLite compares them; JavaScript's own
      // order of strings differs for characters outside the basic plane)
      if (after === undefined || later(fromCursor, after)) after = fromCursor;
    }
    const delimiter = call.delimiter === "" ? undefined : call.delimiter;
    const upper = prefixEnd(prefix);
    const floor = after ?? "";
    const usePrefix = later(prefix, floor);
    const strip = (row) => ({ ...row, http: include.includes(0) || include.includes("httpMetadata") ? row.http : "{}", custom: include.includes(1) || include.includes("customMetadata") ? row.custom : "{}" });
    if (delimiter === undefined) {
      const rows = this.range(usePrefix ? ">=" : ">", usePrefix ? prefix : floor, upper, limit + 1);
      const more = rows.length > limit;
      const page = rows.slice(0, limit);
      return answer({
        objects: page.map((row) => describe(strip(row), undefined)),
        truncated: more,
        cursor: more ? btoa(String.fromCharCode(...encoder.encode(page[page.length - 1].key))) : undefined,
        delimitedPrefixes: [],
      });
    }
    // Step through bounded queries and jump past each delimited group by advancing the lower bound to prefixEnd(group)
    const entries = [];
    let more = false;
    let curOp = usePrefix ? ">=" : ">";
    let curLower = usePrefix ? prefix : floor;
    let step = 1;
    outer: while (true) {
      const need = limit - entries.length + 1;
      const take = Math.min(step, need);
      const rows = this.range(curOp, curLower, upper, take);
      if (rows.length === 0) break;
      for (const row of rows) {
        if (entries.length === limit) {
          more = true;
          break outer;
        }
        const at = row.key.indexOf(delimiter, prefix.length);
        const group = at === -1 ? undefined : row.key.slice(0, at + delimiter.length);
        entries.push({ group, row });
        if (group !== undefined) {
          const groupEnd = prefixEnd(group);
          if (groupEnd === undefined || (upper !== undefined && !later(upper, groupEnd))) break outer;
          curOp = ">=";
          curLower = groupEnd;
          step = 1;
          continue outer;
        }
      }
      if (rows.length < take) break;
      curOp = ">";
      curLower = rows[rows.length - 1].key;
      step = Math.min(step * 2, MAX_LIST_KEYS + 1);
    }
    const last = entries[entries.length - 1];
    const lastKey = more ? (last.group === undefined ? last.row.key : this.lastInGroup(last.group)) : undefined;
    return answer({
      objects: entries.filter((e) => e.group === undefined).map((e) => describe(strip(e.row), undefined)),
      truncated: more,
      cursor: more ? btoa(String.fromCharCode(...encoder.encode(lastKey))) : undefined,
      delimitedPrefixes: entries.filter((e) => e.group !== undefined).map((e) => e.group),
    });
  }

  // The hermet CLI's own way in (hermet dev r2, through the admin door): /__hermet_dev/object?key=… by GET, PUT
  // (the body is the value; content-type is kept as the object's) and DELETE, and /__hermet_dev/list?prefix=…
  async admin(request, url) {
    if (url.pathname === "/__hermet_dev/list") {
      const prefix = url.searchParams.get("prefix") ?? "";
      const upper = prefixEnd(prefix);
      const rows = prefix === ""
        ? this.sql.exec("SELECT key, size, etag, uploaded FROM objects ORDER BY key").toArray()
        : upper === undefined
          ? this.sql.exec("SELECT key, size, etag, uploaded FROM objects WHERE key >= ?1 ORDER BY key", prefix).toArray()
          : this.sql.exec("SELECT key, size, etag, uploaded FROM objects WHERE key >= ?1 AND key < ?2 ORDER BY key", prefix, upper).toArray();
      return Response.json({ objects: rows });
    }
    const key = url.searchParams.get("key") ?? "";
    if (key === "" || encoder.encode(key).length > MAX_KEY_BYTES) return new Response("the key is empty or longer than 1024 bytes\n", { status: 400 });
    if (request.method === "GET") {
      const row = this.row(key);
      if (!row) return new Response("no such key\n", { status: 404 });
      return new Response(this.read(row, 0, row.size - 1), { headers: { "content-length": String(row.size) } });
    }
    if (request.method === "PUT") {
      const type = request.headers.get("content-type");
      const made = await this.put({ object: key, httpFields: type ? { contentType: type } : {} }, new Uint8Array(await request.arrayBuffer()));
      return made.ok ? new Response(null, { status: 204 }) : made;
    }
    if (request.method === "DELETE") {
      this.ctx.storage.transactionSync(() => this.remove(key));
      return new Response(null, { status: 204 });
    }
    return new Response("method not allowed\n", { status: 405 });
  }

  async fetch(request) {
    try {
      const url = new URL(request.url);
      if (url.pathname.startsWith("/__hermet_dev/")) return await this.admin(request, url);
      if (request.method === "GET") {
        const header = request.headers.get("cf-r2-request");
        if (header === null) throw new Refusal(400, "Metadata missing or invalid", 10029);
        const call = JSON.parse(header);
        if (call.object !== undefined && encoder.encode(call.object).length > MAX_KEY_BYTES) throw new Refusal(400, "The specified object name is not valid.", 10020);
        if (call.method === "head") return this.head(call);
        if (call.method === "get") return this.get(call);
        if (call.method === "list") return this.list(call);
        throw internal();
      }
      if (request.method === "PUT") {
        const invalid = () => new Refusal(400, "Metadata missing or invalid", 10029);
        const given = request.headers.get("cf-r2-metadata-size");
        const size = Number(given);
        const body = new Uint8Array(await request.arrayBuffer());
        if (given === null || !Number.isInteger(size) || size < 0 || size > body.length) throw invalid();
        let call;
        try {
          call = JSON.parse(decoder.decode(body.subarray(0, size)));
        } catch {
          throw invalid();
        }
        if (call === null || typeof call !== "object") throw invalid();
        const keys = call.objects ?? (call.object === undefined ? [] : [call.object]);
        for (const key of keys) if (encoder.encode(key).length > MAX_KEY_BYTES) throw new Refusal(400, "The specified object name is not valid.", 10020);
        if (call.method === "delete") {
          // Every key of the call, or none
          this.ctx.storage.transactionSync(() => {
            for (const key of keys) this.remove(key);
          });
          return new Response();
        }
        if (call.method === "put") return await this.put(call, body.subarray(size));
        // Multipart uploads are not here
        throw internal();
      }
      return new Response("method not allowed\n", { status: 405 });
    } catch (error) {
      if (error instanceof Refusal) return refuse(error);
      console.error("hermet dev: the local R2 failed:", error);
      return refuse(internal());
    }
  }
}

export default {
  fetch(request, env) {
    return env.BUCKET.get(env.BUCKET.idFromName("bucket")).fetch(request);
  },
};
