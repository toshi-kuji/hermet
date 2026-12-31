// The read and write boundary of a shared-data KV (App::shared_kv; plan 5.5, chapter 13, D27; 2026-11-27), in a running
// Worker (hermet dev: workerd alone, local KV only; nothing reaches Cloudflare). This folder is a test site, not a sample.
//   1. The Shared Renderer's loads read the KV declared with App::shared_kv: kv_text, kv_json, kv_bytes, kv_html
//   2. A key that is not there is Ok(None): the page shows NONE (kv_html: the site's own 404), not an error
//   3. A KV that was not declared, broken JSON and HTML that fails the check are Err: a 500 each time, with the reason in the
//      Worker's log, and nothing of the value in the response
//   4. In the Gate (a form, an API, a Server Island) Bindings::kv gives the same KV (2026-11-28; refused before), and Deps::shared() reads it
//   5. Declaring the session KV as shared data stops the manifest when the Worker starts, in both orders, so hermet build
//      stops (it starts the built Worker once)
//      (.shared_kv(SESSIONS).sessions(…) and .sessions(…).shared_kv(SESSIONS))
//   6. The scheduled job (run by hand with hermet dev cron) writes with context::Cron::shared_kv. The page was cached with the
//      old value (hermet dev has a stand-in for the Shared Renderer's cache); after a purge it shows the new one. (The stand-in's
//      KV is immediate. In production KV is eventually consistent: a render right after the purge may still read the old
//      value and cache it again, which this test cannot show)
//
//   7. Not about the KV (it needs a running Gate, a form and a Server Island, which this site has): the login page
//      whatever way App::guest_redirect writes its path. The manifest says App::guest_redirect("/login/"); the page and its form are at
//      /login. On the login page a Server Island gets no login link (ctx.login_url() is None), from the page (GET)
//      and from the page its form shows again for input that is not accepted (422). On another page it gets the link
//      to /login. (Before 2026-12-01 the path was kept as written and never equalled a request's: both showed
//      /login/?next=/login, a link to the page it is on)
//      The same form is also at /session, where no page answers (2026-12-02): on the page it shows again, the link
//      comes back to the page the form was sent from, and there is none when that is the login page, the 422 page
//      itself (a second refusal), or unknown.
//
// Usage (in examples/shared-kv-checks, with hermet on PATH): node tests/shared-kv.mjs
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const root = path.join(import.meta.dirname, "..");
const PORT = 8790;
const base = `http://127.0.0.1:${PORT}`;
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const checks = [];
const check = (name, ok, detail) => { checks.push(ok); console.log(`${ok ? "OK  " : "NG  "} ${name}${ok || detail === undefined ? "" : ": " + (typeof detail === "string" ? detail : JSON.stringify(detail))}`); };
const run = (cmd, args, env = {}) => {
  const r = spawnSync(cmd, args, { cwd: root, env: { ...process.env, ...env }, encoding: "utf8" });
  if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")} failed:\n${((r.stdout || "") + (r.stderr || "")).slice(-2000)}`);
};

// hermet dev, stopped with SIGTERM (it tells workerd to stop). `env` reaches the build it runs first
async function startDev(env = {}) {
  const busy = await fetch(base + "/").then(() => true, () => false);
  if (busy) throw new Error(`port ${PORT} already answers: stop what serves it first`);
  const dev = spawn("hermet", ["dev", "--fresh", "--no-watch", "--port", String(PORT)], { cwd: root, env: { ...process.env, ...env }, stdio: ["ignore", "pipe", "pipe"] });
  let log = "";
  dev.stdout.on("data", (d) => (log += d));
  dev.stderr.on("data", (d) => (log += d));
  for (let i = 0; i < 600; i++) {
    await wait(500);
    if (dev.exitCode !== null) throw new Error("hermet dev exited:\n" + log.slice(-3000));
    if (/^Ready/m.test(log)) return { dev, log: () => log };
  }
  dev.kill("SIGTERM");
  throw new Error("hermet dev is not ready:\n" + log.slice(-3000));
}
const stopDev = async (d) => {
  d.dev.kill("SIGTERM");
  for (let i = 0; i < 50 && d.dev.exitCode === null; i++) await wait(100);
  if (d.dev.exitCode === null) d.dev.kill("SIGKILL");
};
const get = async (p) => { const r = await fetch(base + p, { redirect: "manual" }); return { status: r.status, text: await r.text() }; };
const post = async (p, body, type) => { const r = await fetch(base + p, { method: "POST", redirect: "manual", headers: { origin: base, "content-type": type }, body }); return { status: r.status, location: r.headers.get("location") || "", text: await r.text() }; };
const value = (text) => (text.match(/value=\[([^\]]*)\]/) || [])[1];

(async () => {
  const { HERMET_MODE: _mode, SHARED_KV_ORDER: _order, ...env } = process.env;
  for (const d of [".hermet", "build"]) fs.rmSync(path.join(root, d), { recursive: true, force: true });
  let d = await startDev(env);
  // Local test data, written from outside the Worker (as a site would load it), before any page is asked for: the keys
  // of NOTICES, and one key in OTHER. The values go in as files (one of them is not text)
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "shared-kv-"));
  const BYTES = Buffer.from([0x00, 0xff, 0x10, 0x80]);
  const seed = { text: "hello from KV", json: '{"title":"Maintenance","n":3}', "bad-json": '{"title":', html: "<p>Trusted <strong>HTML</strong> from KV</p>", "bad-html": "<p>ok</p><script>alert(1)</script>" };
  const put = (binding, key, file) => run("hermet", ["dev", "kv", binding, "put", key, "--path", file]);
  try {
    for (const [key, text] of Object.entries(seed)) { const f = path.join(tmp, key); fs.writeFileSync(f, text); put("NOTICES", key, f); }
    fs.writeFileSync(path.join(tmp, "bytes"), BYTES); put("NOTICES", "bytes", path.join(tmp, "bytes"));
    fs.writeFileSync(path.join(tmp, "other"), "a value in OTHER"); put("OTHER", "text", path.join(tmp, "other"));

    // 1. The four readers
    const text = await get("/kv/text/text");
    check("kv_text reads the value", text.status === 200 && value(text.text) === seed.text, { status: text.status, value: value(text.text) });
    const json = await get("/kv/json/json");
    check("kv_json reads the value as the page's type", json.status === 200 && value(json.text) === "title=Maintenance n=3", { status: json.status, value: value(json.text) });
    const bytes = await get("/kv/bytes/bytes");
    check("kv_bytes reads the bytes as they are", bytes.status === 200 && value(bytes.text) === `4 bytes: ${BYTES.toString("hex")}`, { status: bytes.status, value: value(bytes.text) });
    const html = await get("/html/html");
    check("kv_html reads HTML that passes the check, unescaped", html.status === 200 && html.text.includes(`<div id="html">${seed.html}</div>`), { status: html.status });

    // 2. A key that is not there
    for (const kind of ["text", "json", "bytes"]) {
      const none = await get(`/kv/${kind}/missing`);
      check(`kv_${kind}: a key that is not there is Ok(None) (the page shows NONE, 200)`, none.status === 200 && value(none.text) === "NONE", { status: none.status, value: value(none.text) });
    }
    const noHtml = await get("/html/missing");
    check("kv_html: a key that is not there is Ok(None) (the site's 404, not a 500)", noHtml.status === 404, noHtml.status);

    // 3. Errors: 500 each time, with the reason in the log
    const errors = [
      ["a KV that was not declared with App::shared_kv", "/undeclared", "OTHER is not a shared-data KV declared with App::shared_kv"],
      ["kv_json on broken JSON", "/kv/json/bad-json", "NOTICES key bad-json is not the expected JSON"],
      ["kv_html on HTML that fails the check", "/html/bad-html", "NOTICES key bad-html does not pass the trusted HTML check"],
    ];
    for (const [what, url, reason] of errors) {
      const first = await get(url);
      const second = await get(url);
      for (let i = 0; i < 50 && !d.log().includes(reason); i++) await wait(100);
      check(`${what}: 500, twice, with nothing of the value`, first.status === 500 && second.status === 500 && !first.text.includes("a value in OTHER") && !first.text.includes("alert(1)") && !first.text.includes("Maintenance"), { first: first.status, second: second.status });
      check(`${what}: the reason is in the Worker's log`, d.log().includes(reason), (d.log().match(/Shared: [^\n]*/g) || []).slice(-3));
    }

    // 4. The Gate: the KV itself through Bindings (2026-11-28: no longer refused), and read through Shared
    const allowed = "allowed";
    const api = await post("/api/probe", "{}", "application/json");
    const probe = api.status === 200 ? JSON.parse(api.text) : {};
    check("an API: Bindings::kv gives the shared-data KV", probe.direct === allowed, api.status === 200 ? probe : api.status);
    check("an API: Deps::shared() reads it", probe.shared === seed.text, api.status === 200 ? probe : api.status);
    const form = await post("/form/probe", "x=1", "application/x-www-form-urlencoded");
    check("a form: Bindings::kv gives the shared-data KV, and Deps::shared() reads it", form.status === 303 && form.location === "/form-done?direct=allowed&shared=hello-from-KV", { status: form.status, location: form.location });
    const island = await get("/island");
    const fragment = (island.text.match(/island direct=\[([^\]]*)\] shared=\[([^\]]*)\]/) || []).slice(1);
    check("a Server Island: Bindings::kv gives the shared-data KV, and ctx.shared() reads it", island.status === 200 && fragment[0] === allowed && fragment[1] === seed.text, { status: island.status, fragment });

    // 7. The login page, written as /login/ in the manifest: no login link on it, from the page and from its form's 422
    const loginLink = (text) => (text.match(/login_url=\[([^\]]*)\]/) || [])[1];
    const loginPage = await get("/login");
    check("the login page (App::guest_redirect(\"/login/\"), asked for as /login): its Server Island gets no login link", loginPage.status === 200 && loginLink(loginPage.text) === "NONE", { status: loginPage.status, link: loginLink(loginPage.text) });
    const refused = await post("/login", "name=", "application/x-www-form-urlencoded");
    check("the login form's 422 page: its Server Island gets no login link either", refused.status === 422 && loginLink(refused.text) === "NONE", { status: refused.status, link: loginLink(refused.text) });
    const accepted = await post("/login", "name=ada", "application/x-www-form-urlencoded");
    check("the login form accepts a name (so the 422 above is the answer to its input, not to the path)", accepted.status === 303 && accepted.location === "/form-done", { status: accepted.status, location: accepted.location });
    check("another page: its Server Island gets the link to the login page, in the Gate's form, with the page to come back to", loginLink(island.text) === "/login?next=/island", { link: loginLink(island.text) });
    // The same form at /session, where no page answers. The page it shows again is the login page, shown at /session:
    // the link depends on where the form was sent from (the Referer; Node's fetch does not send one unless told to)
    const session = async (referrer) => {
      const r = await fetch(base + "/session", { method: "POST", redirect: "manual", headers: { origin: base, "content-type": "application/x-www-form-urlencoded" }, body: "name=", ...(referrer ? { referrer, referrerPolicy: "unsafe-url" } : {}) });
      return { status: r.status, link: loginLink(await r.text()) };
    };
    const fromLogin = await session(base + "/login");
    check("the login form at another path (/session), sent from the login page: the 422 page's Island gets no login link", fromLogin.status === 422 && fromLogin.link === "NONE", fromLogin);
    const again = await session(base + "/session");
    check("sent again from that 422 page (the browser shows it at /session): still no link, and not /login?next=/session", again.status === 422 && again.link === "NONE", again);
    const fromIsland = await session(base + "/island?x=1");
    check("sent from another page: the link comes back to that page, with its query", fromIsland.status === 422 && fromIsland.link === "/login?next=/island%3Fx%3D1", fromIsland);
    const noReferer = await session(null);
    check("sent with no Referer: where the visitor is cannot be known, so there is no link", noReferer.status === 422 && noReferer.link === "NONE", noReferer);
    const written = await fetch(base + "/login/", { redirect: "manual" });
    check("the path as the manifest writes it (/login/) is redirected to the page (308 to /login)", written.status === 308 && new URL(written.headers.get("location"), base).pathname === "/login", { status: written.status, location: written.headers.get("location") });

    // 6. The scheduled job writes, a purge, and the page shows the new value
    const before = value((await get("/kv/text/text")).text);
    const cron = spawnSync("hermet", ["dev", "cron"], { cwd: root, encoding: "utf8" });
    const stale = value((await get("/kv/text/text")).text);
    const purge = await post("/api/purge", "{}", "application/json");
    const after = value((await get("/kv/text/text")).text);
    const report = value((await get("/kv/text/cron-report")).text);
    check("the scheduled job wrote with context::Cron::shared_kv, and after the purge the page shows the new value", cron.status === 0 && before === seed.text && stale === seed.text && after === "written by the scheduled job", { cron: cron.status, out: (cron.stdout || "").trim(), before, stale, after });
    check("the purge was done (hermet dev's stand-in removes what it names)", purge.status === 200 && JSON.parse(purge.text || "{}").outcome === "Done", { status: purge.status, text: purge.text });
    check("the scheduled job: shared_kv gives only a declared KV, and Bindings::kv gives both", report === "shared_kv(OTHER)=refused bindings.kv(NOTICES)=allowed bindings.kv(OTHER)=allowed", report);
    const gateAfter = await post("/api/probe", "{}", "application/json");
    check("the Gate reads the new value too", gateAfter.status === 200 && JSON.parse(gateAfter.text).shared === "written by the scheduled job" && JSON.parse(gateAfter.text).direct === allowed, gateAfter.text);
  } finally {
    await stopDev(d);
  }

  // 5. The session KV declared as shared data, in both orders: the manifest stops when the Worker builds it. hermet build
  // starts the Worker it has built once to check its manifest (Issue #398), so the build stops with the manifest's
  // message and writes no build record (before, hermet dev served the build and the first request stopped it). The
  // site reads SHARED_KV_ORDER at build time
  const reason = "SESSIONS is the session store (App::sessions) and cannot also be a shared-data KV (App::shared_kv)";
  const record = path.join(root, ".hermet/build-record.json");
  for (const [order, written] of [["shared_first", ".shared_kv(SESSIONS).sessions(…)"], ["sessions_first", ".sessions(…).shared_kv(SESSIONS)"]]) {
    const r = spawnSync("hermet", ["build"], { cwd: root, env: { ...env, SHARED_KV_ORDER: order }, encoding: "utf8" });
    const line = (((r.stdout || "") + (r.stderr || "")).match(/error \[build\.manifest\][^\n]*/) || ["no build.manifest error"])[0];
    check(`${written} stops hermet build when it starts the built Worker`, r.status === 1 && line.includes(reason) && !fs.existsSync(record), { status: r.status, line });
  }
  fs.rmSync(tmp, { recursive: true, force: true });

  const ng = checks.filter((ok) => !ok).length;
  console.log(`${checks.length} checks, ${ng} NG`);
  process.exit(ng ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
