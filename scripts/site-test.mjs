// What the tests of the examples share (examples/*/tests/*.mjs, scripts/check-sample-limits.mjs). They run on node:test
// and send requests to a site that is running, most often under scripts/with-hermet-dev.sh.
//
// A test file is a script: it sends a request, and then `await test(…)` names what the answer must be. Each test is
// awaited, so they run in the order of the file, and one that fails does not stop the ones after it.
//
// Requests go through node:http and not fetch: fetch decides some headers itself (Sec-Fetch-Site among them), and these
// tests choose every header.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { once } from "node:events";
import { readFileSync, readdirSync, statSync } from "node:fs";
import http from "node:http";
import https from "node:https";
import path from "node:path";

/** The cookies of one browser: what the answers set, sent with the next request. */
export class Jar {
  #cookies = new Map();
  get(name) {
    return this.#cookies.get(name);
  }
  keep(cookies) {
    for (const [name, { value, attributes }] of cookies) {
      if (/(^|;)\s*max-age=0\s*(;|$)/i.test(attributes)) this.#cookies.delete(name);
      else this.#cookies.set(name, value);
    }
  }
  toString() {
    return [...this.#cookies].map(([name, value]) => `${name}=${value}`).join("; ");
  }
}

/** Name -> { value, attributes } of an answer's Set-Cookie headers. */
function setCookies(lines = []) {
  return new Map(lines.map((line) => {
    const [, name, value, attributes] = line.match(/^\s*([^=;]*)=([^;]*);?(.*)$/s);
    return [name.trim(), { value: value.trim(), attributes }];
  }));
}

/**
 * Sends one request on a connection of its own. The answer: `status`, `headers` (names in lower case), `cookies`,
 * `bytes`, and `body` (the bytes as text).
 *
 * - `form`: an object, sent as a form of this site (its Origin and Content-Type); POST unless `method` says otherwise
 * - `body`: a string or a Buffer, sent as it is; with `chunked`, without a Content-Length
 * - `headers`: added last. A header whose value is undefined is not sent
 * - `jar`: the cookies to send, and where the ones of the answer are kept
 */
export function request(url, { method, headers = {}, form, body, chunked = false, jar, timeout = 60_000 } = {}) {
  const at = new URL(url);
  const data = form ? Buffer.from(new URLSearchParams(form).toString()) : typeof body === "string" ? Buffer.from(body) : body;
  const sent = {
    "accept-encoding": "identity",
    ...(form && { origin: at.origin, "content-type": "application/x-www-form-urlencoded" }),
    ...(jar && String(jar) && { cookie: String(jar) }),
    ...(data && !chunked && { "content-length": data.length }),
    ...headers,
  };
  for (const name of Object.keys(sent)) if (sent[name] === undefined) delete sent[name];
  return new Promise((resolve, reject) => {
    const outgoing = (at.protocol === "https:" ? https : http).request(at, { method: method ?? (data ? "POST" : "GET"), headers: sent, agent: false }, (incoming) => {
      const chunks = [];
      incoming.on("data", (chunk) => chunks.push(chunk));
      incoming.on("error", reject);
      incoming.on("end", () => {
        const bytes = Buffer.concat(chunks);
        const cookies = setCookies(incoming.headers["set-cookie"]);
        jar?.keep(cookies);
        resolve({ status: incoming.statusCode, headers: incoming.headers, cookies, bytes, body: bytes.toString() });
      });
    });
    outgoing.setTimeout(timeout, () => outgoing.destroy(new Error(`no answer from ${url} in ${timeout} ms`)));
    outgoing.on("error", reject);
    if (data) {
      for (let start = 0; chunked && start < data.length; start += 65536) outgoing.write(data.subarray(start, start + 65536));
      if (!chunked) outgoing.write(data);
    }
    outgoing.end();
  });
}

/** `request` for the paths of one site: the base URL has no slash at the end. */
export const client = (base) => (at, options) => request(base + at, options);

/** The base URL of a test: its first argument, or what the usage says. */
export const baseUrl = (fallback) => (process.argv[2] ?? fallback).replace(/\/$/, "");

/** The text has every part. */
export function includes(text, ...parts) {
  for (const part of parts) assert.ok(text?.includes(part), `${JSON.stringify(part)} is not in: ${JSON.stringify(text?.slice(0, 2000))}`);
}

/** The text has none of the parts. */
export function excludes(text, ...parts) {
  for (const part of parts) assert.ok(!text.includes(part), `${JSON.stringify(part)} is in: ${JSON.stringify(text.slice(0, 2000))}`);
}

/** How often the part is in the text. */
export const count = (text, part) => text.split(part).length - 1;

/** A Retry-After of 1 second to an hour. */
export function retryWithinAnHour(headers) {
  assert.match(headers["retry-after"] ?? "", /^\d+$/);
  const seconds = Number(headers["retry-after"]);
  assert.ok(seconds >= 1 && seconds <= 3600, `Retry-After: ${seconds}`);
}

const ENTITIES = { lt: "<", gt: ">", amp: "&", quot: '"', apos: "'" };
/** The text a browser reads from HTML that Hermet escaped. */
export const unescape = (html) => html.replace(/&(?:#(\d+)|#x([0-9a-f]+)|(lt|gt|amp|quot|apos));/gi, (_, decimal, hex, name) =>
  name ? ENTITIES[name.toLowerCase()] : String.fromCodePoint(decimal ? Number(decimal) : parseInt(hex, 16)));

/** The emails hermet dev keeps as files in this folder, oldest first. */
export function mailsIn(folder) {
  let names;
  try {
    names = readdirSync(folder).filter((name) => name.endsWith(".json"));
  } catch (error) {
    if (error.code === "ENOENT") return [];
    throw error;
  }
  return names.map((name) => path.join(folder, name))
    .map((file) => ({ at: statSync(file, { bigint: true }).mtimeNs, file }))
    .sort((a, b) => (a.at < b.at ? -1 : a.at > b.at ? 1 : a.file < b.file ? -1 : 1))
    .map(({ file }) => JSON.parse(readFileSync(file, "utf8")));
}

/** One `hermet dev …` command in the site's folder, against the running site. HERMET names the executable. */
export function hermetDev(site, ...args) {
  const result = spawnSync(process.env.HERMET ?? "hermet", ["dev", ...args], { cwd: site, encoding: "utf8", timeout: 180_000, maxBuffer: Infinity });
  if (result.error) throw result.error;
  return { status: result.status, stdout: result.stdout, output: result.stdout + result.stderr };
}

/** Reads the local session KV of a running `hermet dev`, over its own door for it. The whole answer has 5 seconds. */
export async function sessionKv(site, mode, at) {
  const admin = JSON.parse(readFileSync(path.join(site, ".hermet", "dev", mode, "admin.json"), "utf8"));
  const outgoing = https.get({ host: "127.0.0.1", port: admin.port, path: `/kv/SESSIONS/${at}`, ca: admin.certificate,
    headers: { "x-hermet-dev-token": admin.token }, agent: false, signal: AbortSignal.timeout(5000) });
  const [answer] = await once(outgoing, "response");
  const text = Buffer.concat(await answer.toArray()).toString();
  if (answer.statusCode !== 200) throw new Error(`session KV returned HTTP ${answer.statusCode}`);
  return text;
}

/** Stops a `hermet dev` this test started. One that is still there after the time is killed, and the test fails. */
export async function stop(child, log, limit = 60_000) {
  if (child.exitCode !== null || child.signalCode !== null) return;
  const exited = once(child, "exit");
  child.kill("SIGTERM");
  let timer;
  const late = new Promise((resolve) => (timer = setTimeout(resolve, limit, "late")));
  const stopped = (await Promise.race([exited, late])) !== "late";
  clearTimeout(timer);
  if (stopped) return;
  child.kill("SIGKILL");
  await exited;
  throw new Error(`hermet dev did not stop within ${limit / 1000} seconds of SIGTERM:\n${log().slice(-3000)}`);
}

/** Seconds since 1970. */
export const seconds = () => Math.floor(Date.now() / 1000);
export const wait = (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds));
