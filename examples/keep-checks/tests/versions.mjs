// Two versions of the Worker at once, as for a moment while a deploy spreads (Issue #673): the Gate of the new version
// reaches the Shared Renderer of the old one, which refuses the call. The Gate then renders the response itself: the
// visitor gets it, and Workers Cache gets nothing. The site's own 404 and 500 are not refusals: they are sent as they are.
//
// The build in build/ runs twice in one workerd, under two version IDs. Node and workerd alone; nothing reaches Cloudflare.
//
// Usage, in this folder after hermet build: node tests/versions.mjs
import { spawn } from "node:child_process";
import { cpSync, existsSync, mkdtempSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const port = 8795;

// workerd: HERMET_WORKERD_BIN, or the one hermet has downloaded
function workerd() {
  if (process.env.HERMET_WORKERD_BIN) return process.env.HERMET_WORKERD_BIN;
  const cache = join(process.env.XDG_CACHE_HOME || join(homedir(), ".cache"), "hermet", "workerd");
  const found = existsSync(cache) ? readdirSync(cache).map((version) => join(cache, version, "workerd")).filter(existsSync) : [];
  if (found.length === 0) throw new Error("no workerd: run hermet build once, or set HERMET_WORKERD_BIN");
  return found.sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs)[0];
}

// The new version: the built Gate, whose Shared Renderer is the old version's. What that one answers is kept for the test
// to read (/__asked), since the cache would see the same. x-test-old-path: the old version is asked for this path
// instead, so that it can be one that has no such page. x-test-bare: its refusal loses its headers, as the answer of an
// old version made with a Hermet before the fix, or of Cloudflare itself. x-test-same: the new version's own Shared
// Renderer is asked, as when no deploy is spreading
const MAIN = `import { WorkerEntrypoint } from "cloudflare:workers";
import Gate from "./index.js";
export * from "./index.js";
let asked = [];
export default class extends WorkerEntrypoint {
  async fetch(request) {
    if (new URL(request.url).pathname === "/__asked") { const all = asked; asked = []; return Response.json(all); }
    const old = request.headers.get("x-test-old-path"), bare = request.headers.has("x-test-bare"), same = request.headers.has("x-test-same");
    const SharedRenderer = ({ props }) => ({ fetch: async (input, init) => {
      const sent = new Request(input, init);
      if (same) return this.ctx.exports.SharedRenderer({ props }).fetch(sent);
      const url = new URL(sent.url);
      if (old) url.pathname = old;
      const headers = new Headers(sent.headers);
      headers.set("x-test-props", JSON.stringify(props instanceof Map ? Object.fromEntries(props) : props));
      const answer = await this.env.OLD.fetch(new Request(url, { headers }));
      asked.push([answer.status, answer.headers.get("cache-control")]);
      return bare ? new Response(null, { status: 500 }) : answer;
    } });
    const ctx = { waitUntil: (p) => this.ctx.waitUntil(p), passThroughOnException() {}, props: this.ctx.props, exports: { SharedRenderer } };
    return Gate.prototype.fetch.call({ env: this.env, ctx }, request);
  }
}
// The old version's door: calls its own Shared Renderer with the props the new Gate made
export class Old extends WorkerEntrypoint {
  fetch(request) {
    const headers = new Headers(request.headers);
    const props = JSON.parse(headers.get("x-test-props"));
    headers.delete("x-test-props");
    return this.ctx.exports.SharedRenderer({ props }).fetch(new Request(request.url, { headers }));
  }
}`;

const files = (dir) => readdirSync(dir, { withFileTypes: true }).flatMap((f) => (f.isDirectory() ? files(join(dir, f.name)) : [join(dir, f.name)]));
const dir = mkdtempSync(join(tmpdir(), "keep-checks-versions-"));
cpSync(join(root, "build"), join(dir, "worker"), { recursive: true });
writeFileSync(join(dir, "worker", "main.js"), MAIN);
const modules = files(join(dir, "worker")).map((f) => relative(join(dir, "worker"), f)).filter((f) => /\.(js|wasm)$/.test(f)).sort((a, b) => (b === "main.js") - (a === "main.js"));
const worker = (id, more = "") => `(compatibilityDate = "2026-11-13", bindings = [(name = "HERMET_WORKER_VERSION", json = "{\\"id\\":\\"${id}\\"}")${more}],
      modules = [${modules.map((m) => `(name = "${m}", ${m.endsWith(".wasm") ? "wasm" : "esModule"} = embed "worker/${m}")`).join(", ")}])`;
writeFileSync(join(dir, "config.capnp"), `using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [
    (name = "old", worker = ${worker("old")}),
    (name = "new", worker = ${worker("new", `, (name = "OLD", service = (name = "old", entrypoint = "Old"))`)}),
  ],
  sockets = [(name = "new", address = "127.0.0.1:${port}", http = (), service = "new")],
);
`);

let failed = 0;
function is(what, got, want) {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? "OK  " : "FAIL"} ${what}${ok ? "" : `: ${JSON.stringify(got)}, not ${JSON.stringify(want)}`}`);
}
const base = `http://127.0.0.1:${port}`;
// A path, and what the old Shared Renderer answered for it: [status, Cache-Control]
async function get(path, { method = "GET", ...headers } = {}) {
  const r = await fetch(base + path, { method, headers });
  const body = await r.text();
  return { status: r.status, body, header: (name) => r.headers.get(name), old: await (await fetch(base + "/__asked")).json() };
}
const answers = [];
const REFUSED = [[500, "no-store"]];

let log = "";
const child = spawn(workerd(), ["serve", join(dir, "config.capnp")], { stdio: ["ignore", "pipe", "pipe"] });
child.stdout.on("data", (d) => (log += d));
child.stderr.on("data", (d) => (log += d));
try {
  let up = false;
  for (let i = 0; i < 200 && !up; i++) {
    up = await fetch(base + "/__asked").then((r) => r.ok, () => false);
    if (!up) await new Promise((r) => setTimeout(r, 50));
  }
  if (!up) throw new Error("workerd is not ready");

  for (const path of ["/timed", "/fixed"]) {
    const page = await get(path);
    is(`${path}: refused by the old version, and the visitor gets the page, whole`, [page.old, page.status, /id="made">\d+</.test(page.body), page.body.trimEnd().endsWith("</html>")], [REFUSED, 200, true, true]);
    is(`${path}: the browser keeps nothing, and is not told of the refusal`, [page.header("cache-control"), page.header("x-hermet-shared-renderer-answered")], ["private, no-store", null]);
  }
  const head = await get("/timed", { method: "HEAD" });
  is("/timed to HEAD", [head.old, head.status, head.body], [REFUSED, 200, ""]);
  const text = await get("/stamp.txt");
  is("/stamp.txt: the text", [text.old, text.status, /^text \d+\n$/.test(text.body), text.header("content-type")], [REFUSED, 200, true, "text/plain; charset=utf-8"]);
  const file = await get("/stamp.csv");
  is("/stamp.csv: the file", [file.old, file.status, /^made,\d+\n$/.test(file.body), file.header("content-length")], [REFUSED, 200, true, String(file.body.length)]);
  const part = await get("/stamp.csv", { range: "bytes=0-3" });
  is("/stamp.csv: a Range of it", [part.old, part.status, part.body, part.header("content-range")], [REFUSED, 206, "made", `bytes 0-3/${file.body.length}`]);

  // An error with nothing of Hermet in it
  const bare = await get("/timed", { "x-test-bare": "1" });
  is("/timed: an empty 500 in place of the refusal", [bare.status, /id="made">\d+</.test(bare.body)], [200, true]);

  // The old version has no such page yet: its 404 is not the answer either
  for (const path of ["/timed", "/framed", "/stamp.txt"]) {
    const fresh = await get(path, { "x-test-old-path": "/not-in-the-old-version" });
    is(`${path}: a path only the new version has`, [fresh.old, fresh.status, /made">\d+|^text \d+/.test(fresh.body)], [[[404, "no-store"]], 200, true]);
    if (path === "/framed") is("/framed: its Server Islands are filled in", [...fresh.body.matchAll(/<hermet-patch for="([^"]*)"/g)].map((m) => m[1]).sort(), ["note-a", "who"]);
  }

  // Kept across deploys: the two versions made it of the same files, so the old one's copy is the page
  const kept = await get("/kept");
  is("/kept: the old version's answer is used", [kept.old, kept.status], [[[200, "public, max-age=3600"]], 200]);
  is("a path that neither has", [(await get("/none")).status], [404]);

  // The site's own answers: a load that finds nothing, and one that fails. Sent as they are, from one call of the load
  for (const what of ["page", "islands", "text", "file"]) {
    for (const [how, status] of [["none", 404], ["error", 500]]) {
      const own = await get(`/answer/${what}/${how}`, { "x-test-same": "1" });
      is(`/answer/${what}/${how}: the site's own ${status}, with no fragment, and nothing internal for the browser`, [own.status, own.body.includes("<hermet-patch"), own.header("x-hermet-shared-renderer-answered")], [status, false, null]);
      const loads = () => log.split("\n").filter((line) => line.includes(`load of ${what}/${how}`)).length;
      for (let i = 0; i < 40 && loads() === 0; i++) await new Promise((r) => setTimeout(r, 50));
      own.loads = loads;
      answers.push([`/answer/${what}/${how}`, own]);
    }
  }
  // A second call would have been made before the answer was sent: its line has had time to arrive
  await new Promise((r) => setTimeout(r, 300));
  for (const [path, own] of answers) is(`${path}: the load ran once`, own.loads(), 1);
} catch (e) {
  failed++;
  console.log(`FAIL ${e.stack}`);
} finally {
  const gone = new Promise((r) => child.on("exit", r));
  child.kill("SIGKILL");
  await gone;
  rmSync(dir, { recursive: true, force: true });
}
if (failed) {
  console.log(`${failed} check(s) failed. End of the log of workerd:\n${log.slice(-3000)}`);
  process.exitCode = 1;
}
if (process.env.SHOW_LOG) console.log(log);
