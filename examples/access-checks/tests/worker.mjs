// The built Worker (build/) in workerd, with stand-ins for a team of Cloudflare Access that the tests control (its keys,
// and tokens signed with them) and for the shared cache, whose entries they can read. Node and workerd alone; nothing
// reaches Cloudflare.
import { spawn } from "node:child_process";
import { cpSync, existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

export const root = join(dirname(fileURLToPath(import.meta.url)), "..");
export const TEAM = "https://bookstore.cloudflareaccess.com";
// The applications of src/lib.rs
export const STAFF = "4714c1358e65fe4b408ad6d432a5f878f08194bdb4752441fd56faefa9b2b6f2";
export const OWNERS = "9a0e2f6b5d1c4837a6b9c0d1e2f30415263748596a7b8c9d0e1f2a3b4c5d6e7f";

export const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const text = new TextEncoder();
export const part = (value) => Buffer.from(typeof value === "string" ? value : JSON.stringify(value)).toString("base64url");

const RSA = { name: "RSASSA-PKCS1-v1_5", modulusLength: 2048, publicExponent: new Uint8Array([1, 0, 1]) };
export const pair = (hash = "SHA-256") => crypto.subtle.generateKey({ ...RSA, hash }, true, ["sign", "verify"]);
export const jwk = async (keys, kid) => { const { kty, n, e } = await crypto.subtle.exportKey("jwk", keys.publicKey); return { kty, n, e, kid, alg: "RS256", use: "sig" }; };

// A token: `claims` over those of a person Access let in (undefined takes one out)
export const person = { sub: "7335d417-61da-459d-899c-0a01c76a2f94", email: "clerk@example.com" };
export async function sign(keys, kid, claims = {}, { alg = "RS256", now = Math.floor(Date.now() / 1000) } = {}) {
  const body = `${part({ alg, kid, typ: "JWT" })}.${part({ iss: TEAM, aud: [STAFF], iat: now - 10, nbf: now - 10, exp: now + 600, type: "app", ...person, ...claims })}`;
  return `${body}.${Buffer.from(await crypto.subtle.sign(RSA.name, keys.privateKey, text.encode(body))).toString("base64url")}`;
}

// workerd: HERMET_WORKERD_BIN, or the one hermet has downloaded
function workerd() {
  if (process.env.HERMET_WORKERD_BIN) return process.env.HERMET_WORKERD_BIN;
  const cache = join(process.env.XDG_CACHE_HOME || join(homedir(), ".cache"), "hermet", "workerd");
  const found = existsSync(cache) ? readdirSync(cache).map((version) => join(cache, version, "workerd")).filter(existsSync) : [];
  if (found.length === 0) throw new Error("no workerd: run hermet build once, or set HERMET_WORKERD_BIN");
  return found.sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs)[0];
}

const files = (dir) => readdirSync(dir, { withFileTypes: true }).flatMap((f) => (f.isDirectory() ? files(join(dir, f.name)) : [join(dir, f.name)]));

// The team's keys, as the test sets them: POST /set?<how> with the body to answer; GET /asked is how many times the Worker
// has asked. Any request of the Worker for another address is answered 404
const KEYS = `let body = '{"keys":[]}', asked = 0, how = "ok";
export default { async fetch(request) {
  const url = new URL(request.url);
  if (url.pathname === "/set") { how = url.search.slice(1); body = await request.text(); return new Response("ok"); }
  if (url.pathname === "/asked") return new Response(String(asked));
  if (request.url !== "${TEAM}/cdn-cgi/access/certs") return new Response("not here", { status: 404 });
  asked++;
  if (how === "slow") await new Promise((r) => setTimeout(r, 8000));
  if (how === "error") throw new Error("the keys are down");
  if (how === "redirect") return Response.redirect("https://elsewhere.invalid/", 302);
  return new Response(body, { status: how === "503" ? 503 : 200 });
} };`;

// The Worker as it was built, with the clock around it: the test moves it, so that minutes need not pass
const CLOCK = `const Real = Date; let ahead = 0;
globalThis.Date = class extends Real { constructor(...a) { a.length ? super(...a) : super(Real.now() + ahead); } static now() { return Real.now() + ahead; } };
export const set = (seconds) => { ahead = seconds * 1000; };`;
const MAIN = `import { set } from "./clock.js"; export * from "./cached.js"; export { default } from "./cached.js";
export const Clock = { fetch(request) { set(Number(new URL(request.url).search.slice(1))); return new Response("ok"); } };`;

// The shared cache: the stand-in of hermet dev, as it is, with a door to what it keeps
const CACHED = readFileSync(join(root, "../../crates/hermet-cli/src/dev/entry.js"), "utf8").replaceAll("__MAIN__", "./index.js") + `
export const Kept = { fetch() { return Response.json([...store].map(([key, entry]) => ({ key, path: entry.path, headers: entry.headers, html: new TextDecoder().decode(entry.body) }))); } };`;

// The same Worker, broken on purpose: what the shared cache must never be given or give. The checks of shared-page.mjs must
// fail on each (tests/shared.mjs), or they would say nothing about the Worker that is right. `fetch` is the Gate's
const BROKEN = {
  // The Shared Renderer knows who asked, and writes it into the HTML it renders
  "The Shared Renderer writes the person who asks into the shared HTML": `import { SharedRenderer as Built } from "./cached.js";
let last = "";
export class SharedRenderer extends Built { async fetch(request) { const r = await super.fetch(request); return new Response((await r.text()).replace("</main>", () => last + "</main>"), r); } }
export default class extends Gate { async fetch(request) { last = who(request); return super.fetch(request); } }`,
  // The cache is in front of the Gate, and keeps the page with the Server Islands of the one who came first
  "The cache is in front of the Gate": `const whole = new Map();
export default class extends Gate { async fetch(request) {
  const { pathname } = new URL(request.url);
  if (request.method !== "GET" || !pathname.endsWith("desk")) return super.fetch(request);
  if (!whole.has(pathname)) { const r = await super.fetch(request); if (r.status !== 200) return r; whole.set(pathname, [await r.text(), [...r.headers]]); }
  const [html, headers] = whole.get(pathname);
  return new Response(html, { headers });
} }`,
  // The person is kept beside the request, where the next request writes too
  "People who ask at the same time are mixed up": `let last = null;
export default class extends Gate { async fetch(request) {
  if (!who(request)) return super.fetch(request);
  last = request.headers.get("cf-access-jwt-assertion");
  await new Promise((r) => setTimeout(r, 5));
  const headers = new Headers(request.headers);
  headers.set("cf-access-jwt-assertion", last);
  return super.fetch(new Request(request, { headers }));
} }`,
};
export const BREAKS = Object.keys(BROKEN);
const GATE = `import Gate from "./cached.js";
const who = (request) => { const token = request.headers.get("cf-access-jwt-assertion"); return token ? JSON.parse(atob(token.split(".")[1].replaceAll("-", "+").replaceAll("_", "/"))).email : ""; };
`;

// `broken`: one of BREAKS, or the Worker as it was built
export async function start(port, broken) {
  const dir = mkdtempSync(join(tmpdir(), "access-checks-"));
  cpSync(join(root, "build"), join(dir, "worker"), { recursive: true });
  writeFileSync(join(dir, "worker", "clock.js"), CLOCK);
  writeFileSync(join(dir, "worker", "cached.js"), CACHED);
  writeFileSync(join(dir, "worker", "main.js"), broken ? MAIN.replace('export { default } from "./cached.js";', () => GATE + BROKEN[broken]) : MAIN);
  writeFileSync(join(dir, "keys.js"), KEYS);
  const modules = files(join(dir, "worker")).map((f) => relative(join(dir, "worker"), f)).filter((f) => /\.(js|wasm)$/.test(f)).sort((a, b) => (b === "main.js") - (a === "main.js"));
  writeFileSync(join(dir, "config.capnp"), `using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [
    (name = "keys", worker = (compatibilityDate = "2026-11-13", modules = [(name = "keys.js", esModule = embed "keys.js")])),
    (name = "site", worker = (compatibilityDate = "2026-11-13", globalOutbound = "keys", bindings = [(name = "HERMET_WORKER_VERSION", json = "{\\"id\\":\\"test\\"}")],
      modules = [${modules.map((m) => `(name = "${m}", ${m.endsWith(".wasm") ? "wasm" : "esModule"} = embed "worker/${m}")`).join(", ")}])),
  ],
  sockets = [
    (name = "site", address = "127.0.0.1:${port}", http = (), service = "site"),
    (name = "keys", address = "127.0.0.1:${port + 1}", http = (), service = "keys"),
    (name = "clock", address = "127.0.0.1:${port + 2}", http = (), service = (name = "site", entrypoint = "Clock")),
    (name = "kept", address = "127.0.0.1:${port + 3}", http = (), service = (name = "site", entrypoint = "Kept")),
  ],
);
`);
  let child, log = "", ahead = 0;
  const base = `http://127.0.0.1:${port}`;
  const end = async () => {
    if (!child || child.exitCode !== null) return;
    const gone = new Promise((r) => child.on("exit", r));
    child.kill("SIGKILL");
    await gone;
  };
  const worker = {
    base,
    log: () => log,
    now: () => Math.floor(Date.now() / 1000) + ahead,
    // A new process: an isolate that has asked for no keys, at the real time
    async cold() {
      await end();
      ahead = 0;
      child = spawn(workerd(), ["serve", join(dir, "config.capnp")], { stdio: ["ignore", "pipe", "pipe"] });
      child.stdout.on("data", (d) => (log += d));
      child.stderr.on("data", (d) => (log += d));
      for (let i = 0; i < 200; i++) {
        if (await fetch(`http://127.0.0.1:${port + 1}/asked`).then(() => true, () => false)) return;
        await wait(50);
      }
      throw new Error("workerd is not ready:\n" + log.slice(-2000));
    },
    async later(seconds) { ahead += seconds; await (await fetch(`http://127.0.0.1:${port + 2}/?${ahead}`)).text(); },
    async keys(list, how = "ok") { await (await fetch(`http://127.0.0.1:${port + 1}/set?${how}`, { method: "POST", body: typeof list === "string" ? list : JSON.stringify({ keys: list }) })).text(); },
    async asked() { return Number(await (await fetch(`http://127.0.0.1:${port + 1}/asked`)).text()); },
    // What the shared cache keeps: [{ key, path, headers, html }]
    async kept() { return (await fetch(`http://127.0.0.1:${port + 3}/`)).json(); },
    async stop() { await end(); rmSync(dir, { recursive: true, force: true }); },
  };
  await worker.cold();
  return worker;
}

// GET a path, or POST it with a body (JSON, or a form's when it is URLSearchParams), with the token (or none) in the header
// Access writes
export async function ask(base, path, token, { body, headers = {} } = {}) {
  const type = body instanceof URLSearchParams ? "application/x-www-form-urlencoded" : "application/json";
  const sent = { ...(body === undefined ? {} : { origin: base, "content-type": type }), ...(token ? { "cf-access-jwt-assertion": token } : {}), ...headers };
  const r = await fetch(base + path, { method: body === undefined ? "GET" : "POST", redirect: "manual", headers: sent, body });
  return { status: r.status, text: await r.text(), headers: r.headers };
}

// A page in its two parts: what everyone who is let in gets, and what its Server Islands said to this one
export function parts(html) {
  const said = {};
  const shared = html.replace(/<hermet-patch for="([^"]+)"[^>]*>(.*?)<hermet-end><\/hermet-end><\/hermet-patch>\n?/gs, (_, name, part) => { said[name] = /Person: ([^<]*)/.exec(part)?.[1] ?? part; return ""; });
  // Which render of the page this is: the site counts them
  return { shared, copy: Number(/Rendered copy (\d+)/.exec(shared)?.[1]), said: [said.who, said["who-late"]] };
}

let passed = 0, failed = 0;
export function is(what, got, want) {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  ok ? passed++ : failed++;
  console.log(`${ok ? "OK  " : "NG  "} ${what}${ok ? "" : `: ${JSON.stringify(got)}, not ${JSON.stringify(want)}`}`);
}
export function done() {
  console.log(`${passed} OK, ${failed} NG`);
  process.exitCode = failed ? 1 : 0;
}
