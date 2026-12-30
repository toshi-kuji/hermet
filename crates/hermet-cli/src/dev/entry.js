// hermet dev: the main module of the site's Worker on a local workerd (written by the hermet CLI; not part of a deploy).
//
// In production the Shared Renderer entrypoint has Cloudflare's cache in front of it. A local workerd has none, so this module
// stands in for it: it wraps the Worker the build made and hands the Gate a ctx whose exports.SharedRenderer goes through a
// cache kept in this isolate's memory. The site's code and Hermet's runtime are the built ones, unchanged.
//
// What the stand-in follows (the same rules Hermet relies on in production):
// - Only GET without a Range header is stored, and only when the Shared Renderer's Cache-Control is public with a max-age
//   (s-maxage first) above 0, with no private, no-store or no-cache, no Set-Cookie, and a status below 500 other than 206.
// - One entry per Shared Renderer props (ctx.exports.SharedRenderer({ props })) and URL (path and query).
// - POST /__hermet/purge (the body of cache.purge()) removes entries by Cache-Tag (tags), by path prefix (pathPrefixes),
//   or all of them (purgeEverything), and answers what cache.purge() answers on success.
// What it does not have: Cloudflare's purge rate limit, the delay until a purge reaches every data center, and eviction.
import { WorkerEntrypoint } from "cloudflare:workers";
import Gate from "__MAIN__";
import { incomingEmail } from "./incoming_email.js";
export * from "__MAIN__";

const store = new Map(); // key -> { status, headers, body, tags, path, expires }

function ttl(cacheControl) {
  const cc = (cacheControl || "").toLowerCase();
  if (!/(^|[\s,])public($|[\s,])/.test(cc) || /(^|[\s,])(private|no-store|no-cache)($|[\s,=])/.test(cc)) return 0;
  const m = /(^|[\s,])s-maxage=(\d+)/.exec(cc) || /(^|[\s,])max-age=(\d+)/.exec(cc);
  return m ? Number(m[2]) : 0;
}

function purge(options) {
  const tags = Array.isArray(options.tags) ? options.tags.filter((t) => typeof t === "string").map((t) => t.toLowerCase()) : [];
  const prefixes = Array.isArray(options.pathPrefixes) ? options.pathPrefixes : [];
  for (const [key, entry] of store) {
    if (options.purgeEverything === true || tags.some((t) => entry.tags.includes(t)) || prefixes.some((p) => entry.path.startsWith(p))) {
      store.delete(key);
    }
  }
}

const propsKey = (props) => JSON.stringify(props, (_, v) => (v instanceof Map ? Object.fromEntries(v) : v)) ?? "null";

// A stand-in for ctx.exports.SharedRenderer: callable with { props } like the real one, and fetch() goes through the cache.
function sharedRenderer(real, props) {
  const stub = (options) => sharedRenderer(real(options), propsKey(options?.props));
  stub.fetch = async (input, init) => {
    const request = new Request(input, init);
    const url = new URL(request.url);
    if (request.method === "POST" && url.pathname === "/__hermet/purge") {
      let options;
      try {
        options = await request.json();
      } catch {
        return Response.json({ success: false, errors: [{ message: "the purge body is not JSON" }] }, { status: 400, headers: { "cache-control": "no-store" } });
      }
      purge(options);
      return Response.json({ success: true, errors: [] }, { headers: { "cache-control": "no-store" } });
    }
    if (request.method !== "GET" || request.headers.has("range")) return real.fetch(request);
    const key = props + "\n" + url.pathname + url.search;
    const entry = store.get(key);
    if (entry && entry.expires > Date.now()) {
      const headers = new Headers(entry.headers);
      headers.set("cf-cache-status", "HIT");
      return new Response(entry.body, { status: entry.status, headers });
    }
    store.delete(key);
    const response = await real.fetch(request);
    const seconds = ttl(response.headers.get("cache-control"));
    if (seconds === 0 || response.status >= 500 || response.status === 206 || response.headers.has("set-cookie")) return response;
    const body = await response.arrayBuffer();
    const tags = (response.headers.get("cache-tag") || "").toLowerCase().split(",").map((t) => t.trim()).filter(Boolean);
    store.set(key, { status: response.status, headers: [...response.headers], body, tags, path: url.pathname, expires: Date.now() + seconds * 1000 });
    const headers = new Headers(response.headers);
    headers.set("cf-cache-status", "MISS");
    return new Response(body, { status: response.status, headers });
  };
  return stub;
}

// The ctx the Gate gets: the real one, with exports.SharedRenderer replaced.
function local(ctx) {
  return {
    waitUntil: (promise) => ctx.waitUntil(promise),
    passThroughOnException: () => {},
    get props() {
      return ctx.props;
    },
    exports: new Proxy(ctx.exports, { get: (target, name) => (name === "SharedRenderer" ? sharedRenderer(target.SharedRenderer, "null") : target[name]) }),
  };
}

// Every handler the built Gate has (fetch, scheduled, ...) runs as built, with the ctx above.
class Local extends WorkerEntrypoint {}
for (const name of Object.getOwnPropertyNames(Gate.prototype)) {
  if (name === "constructor" || typeof Gate.prototype[name] !== "function") continue;
  Local.prototype[name] = function (...args) {
    return Gate.prototype[name].apply({ env: this.env, ctx: local(this.ctx) }, args);
  };
}
export default Local;

// The applications of Cloudflare Access the site's manifest names, as JSON ([{ team, aud }, …]). The Shared Renderer names
// them where hermet build's check of the manifest asks it (a path the Gate never serves, answered only where the binding of
// the check is). Only front.js is bound to this entrypoint.
export class HermetDevAccess extends WorkerEntrypoint {
  async fetch() {
    // A Worker built with a Hermet that does not name them has none
    const answer = await this.ctx.exports.SharedRenderer.fetch(new Request("http://shared-renderer__MANIFEST_CHECK_PATH__")).catch(() => null);
    const named = answer?.status === 200 ? (answer.headers.get("__MANIFEST_CHECK_ACCESS_HEADER__") ?? "") : "";
    const apps = [...new Set(named.split(",").map((app) => app.trim()).filter(Boolean))].map((app) => app.split("/"));
    return Response.json(apps.map(([team, aud]) => ({ team, aud })));
  }
}

// hermet dev cron: runs the built Gate's scheduled handler once, with the ctx above, as a cron trigger would.
// Only the admin door is bound to this entrypoint (the public port reaches the default one), so a page cannot start it.
// POST with the JSON body { cron }: answers { cron, outcome }:
// - "ok": the handler returned, and so did everything it handed to ctx.waitUntil (waited for here, so that what the
//   job writes is there when hermet dev cron returns)
// - "exception": the handler, or something it handed to ctx.waitUntil, threw (a panic included); the error is logged
// - "no scheduled handler": the site's Worker has none
// A job that reports its own failure and returns (Hermet's App::cron returning Err is logged, and the handler returns)
// is "ok", as it is for Cloudflare.
export class HermetDevCron extends WorkerEntrypoint {
  async fetch(request) {
    const { cron } = await request.json();
    if (typeof Gate.prototype.scheduled !== "function") return Response.json({ cron, outcome: "no scheduled handler" });
    const controller = { cron, scheduledTime: Date.now(), type: "scheduled", noRetry() {} };
    const waits = [];
    const ctx = local(this.ctx);
    const waiting = { ...ctx, exports: ctx.exports, props: ctx.props, waitUntil: (promise) => (waits.push(Promise.resolve(promise)), ctx.waitUntil(promise)) };
    try {
      await Gate.prototype.scheduled.call({ env: this.env, ctx: waiting }, controller);
      // What was handed over while waiting is waited for too
      for (let i = 0; i < waits.length; i++) await waits[i];
      return Response.json({ cron, outcome: "ok" });
    } catch (error) {
      console.error("hermet dev cron: the scheduled job failed:", error);
      return Response.json({ cron, outcome: "exception" });
    }
  }
}

// hermet dev email: hands one incoming email to the built Gate's email handler, with the ctx above, as Email Routing
// would. Only the admin door is bound to this entrypoint (the public port reaches the default one), so a page cannot
// start it. POST ?from=…&to=… with the message's bytes: answers { outcome, rejected, forwarded, reply }:
// - outcome: "ok" (the handler returned, and so did what it handed to ctx.waitUntil), "exception" (it threw, which for
//   Cloudflare is a temporary failure; the error is logged) or "no email handler"
// - the rest is what the handler did with the message (incoming_email.js)
export class HermetDevEmail extends WorkerEntrypoint {
  async fetch(request) {
    if (typeof Gate.prototype.email !== "function") return Response.json({ outcome: "no email handler" });
    const { searchParams } = new URL(request.url);
    const { message, done } = incomingEmail({ from: searchParams.get("from"), to: searchParams.get("to"), bytes: new Uint8Array(await request.arrayBuffer()) });
    const waits = [];
    const ctx = local(this.ctx);
    const waiting = { ...ctx, exports: ctx.exports, props: ctx.props, waitUntil: (promise) => (waits.push(Promise.resolve(promise)), ctx.waitUntil(promise)) };
    let outcome = "ok";
    try {
      await Gate.prototype.email.call({ env: this.env, ctx: waiting }, message);
      for (let i = 0; i < waits.length; i++) await waits[i];
    } catch (error) {
      console.error("hermet dev email: the handler did not accept the message:", error);
      outcome = "exception";
    }
    return Response.json({ outcome, ...done() });
  }
}

// Queues: delivers one batch to the built Gate's queue handler, with the ctx above, as Cloudflare would. Only the
// queue stand-in (queue.js) is bound to this entrypoint (the public port reaches the default one), so a page cannot
// start it. POST with the JSON body { queue, messages: [{ id, timestamp, attempts, format, body (base64) }] }.
// Answers { outcome, calls, all }:
// - outcome: "ok" (the handler returned, and so did what it handed to ctx.waitUntil), "exception" (it threw; the error
//   is logged) or "no queue handler"
// - calls: { "<message id>": "ack" | "retry" }, the first of the two called on each message
// - all: "ack" | "retry" | null, the first of ackAll() and retryAll() called on the batch
export class HermetDevQueue extends WorkerEntrypoint {
  async fetch(request) {
    const { queue, messages } = await request.json();
    if (typeof Gate.prototype.queue !== "function") return Response.json({ outcome: "no queue handler" });
    const calls = {};
    let all = null;
    const body = (m) => {
      const bytes = Uint8Array.from(atob(m.body), (c) => c.charCodeAt(0));
      if (m.format === "bytes") return bytes;
      const text = new TextDecoder().decode(bytes);
      return m.format === "json" ? JSON.parse(text) : text;
    };
    const batch = {
      queue,
      messages: messages.map((m) => ({
        id: m.id,
        timestamp: new Date(m.timestamp),
        attempts: m.attempts,
        body: body(m),
        ack: () => void (calls[m.id] ??= "ack"),
        retry: () => void (calls[m.id] ??= "retry"),
      })),
      ackAll: () => void (all ??= "ack"),
      retryAll: () => void (all ??= "retry"),
    };
    const waits = [];
    const ctx = local(this.ctx);
    const waiting = { ...ctx, exports: ctx.exports, props: ctx.props, waitUntil: (promise) => (waits.push(Promise.resolve(promise)), ctx.waitUntil(promise)) };
    let outcome = "ok";
    try {
      await Gate.prototype.queue.call({ env: this.env, ctx: waiting }, batch);
      for (let i = 0; i < waits.length; i++) await waits[i];
    } catch (error) {
      console.error("hermet dev: the queue handler failed:", error);
      outcome = "exception";
    }
    return Response.json({ outcome, calls, all });
  }
}
