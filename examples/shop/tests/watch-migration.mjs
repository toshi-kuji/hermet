// hermet dev, a rebuild whose new version cannot start (2026-11-29): the build passes, the version from before is
// stopped, and then a migration file fails. Nothing is served, hermet dev says so and keeps running; the next change
// (the file made right) is built, migrated and served, and stopping leaves nothing behind.
// The test adds db/migrations/DB/9999_watch_test.sql and removes it at the end; the local storage is --fresh.
// Usage (in examples/shop; hermet on PATH): node tests/watch-migration.mjs
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const root = path.join(import.meta.dirname, "..");
const PORT = 8784;
const base = `http://127.0.0.1:${PORT}`;
const file = path.join(root, "db/migrations/DB/9999_watch_test.sql");
const admin = path.join(root, ".hermet/dev/default/admin.json");
const windows = process.platform === "win32";
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
let failed = 0;
const check = (name, ok, detail) => { if (!ok) failed++; console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + (typeof detail === "string" ? detail : JSON.stringify(detail))}`); };
// A request that gets no answer in 10 s counts as no answer (status 0), so that no wait below can hang on one
const get = async () => { try { const res = await fetch(base + "/products", { signal: AbortSignal.timeout(10000) }); await res.text(); return res.status; } catch { return 0; } };

(async () => {
  fs.rmSync(file, { force: true });
  const dev = spawn("hermet", ["dev", "--fresh", "--port", String(PORT)], { cwd: root, stdio: ["ignore", "pipe", "pipe"] });
  let log = "";
  dev.stdout.on("data", (d) => (log += d));
  dev.stderr.on("data", (d) => (log += d));
  const gone = () => dev.exitCode !== null || dev.signalCode !== null;
  const until = async (what, test, seconds) => { const began = Date.now(); for (let i = 0; i < seconds * 4; i++) { if (await test()) return true; if (gone()) break; await wait(250); } const after = Math.round((Date.now() - began) / 1000); console.log(`${gone() ? `hermet dev ended (exit code ${dev.exitCode}, signal ${dev.signalCode}) after ${after} s while waiting for` : `timed out after ${after} s (the limit is ${seconds} s) waiting for`}: ${what}\nthe end of hermet dev's output:\n${log.slice(-3000)}`); return false; };
  try {
    check("hermet dev starts (the migrations of the repository applied) and watches", await until("Ready", () => /^Ready/m.test(log) && /Watching /.test(log), 900));
    check("the product list answers 200", (await get()) === 200);

    // 1. A migration file that fails: the build is the same Worker, so the new version is started, and stops at the file
    const bad = log.length;
    fs.writeFileSync(file, "CREATE TABLE watch_test (id INTEGER PRIMARY KEY);\nTHIS IS NOT SQL;\n");
    check("the failing migration is reported, and hermet dev says nothing is served now", await until("the failed start", () => /Nothing is served now/.test(log.slice(bad)), 900), (log.slice(bad).match(/^Failed: .*/m) || [""])[0].slice(0, 200));
    check("the failure names the migration", /9999_watch_test\.sql|migrating the local DB/.test(log.slice(bad)));
    check("hermet dev itself keeps running", !gone());
    check("nothing answers on the port", (await get()) === 0);
    check("admin.json is not there while nothing is served", !fs.existsSync(admin));

    // 2. The file made right: built, migrated, served. The first statement of the failed file left nothing behind
    const fixed = log.length;
    fs.writeFileSync(file, "CREATE TABLE watch_test (id INTEGER PRIMARY KEY, note TEXT);\n");
    check("once the file is right, the site is served again", await until("the start after the fix", async () => /^Ready/m.test(log.slice(fixed)) && (await get()) === 200, 900));
    // hermet dev d1 has 60 s: one that has not ended by then is ended, and its check fails with the reason
    const d1 = (sql) => { const r = spawnSync("hermet", ["dev", "d1", "DB", sql], { cwd: root, encoding: "utf8", timeout: 60000 }); if (r.error) r.stderr = `hermet dev d1: ${r.error.code === "ETIMEDOUT" ? "no end in 60 s, stopped" : r.error.message}`; return r; };
    const columns = d1("SELECT name FROM pragma_table_info('watch_test') ORDER BY cid");
    check("the table is the one of the corrected file (the failed file was applied as a whole or not at all)", /"name":"id"/.test(columns.stdout) && /"name":"note"/.test(columns.stdout), columns.stdout.trim().slice(0, 200) || columns.stderr.trim().slice(0, 200));
    const before = d1("SELECT count(*) AS n FROM products");
    check("the data from before is still there (the storage is not emptied by a rebuild)", /"n":[1-9]/.test(before.stdout), before.stdout.trim().slice(0, 120) || before.stderr.trim().slice(0, 200));

    // 3. Stopping it
    if (windows) {
      // No stop signal on Windows: end hermet dev and the workerd it started, as closing its console would
      spawnSync("taskkill", ["/T", "/F", "/PID", String(dev.pid)]);
    } else dev.kill("SIGTERM");
    await until("hermet dev ends", gone, 30);
    check("hermet dev ends when told to", gone());
    check("the port no longer answers", (await get()) === 0);
    if (!windows) check("admin.json is gone", !fs.existsSync(admin));
  } finally {
    fs.rmSync(file, { force: true });
    if (!gone()) { if (windows) spawnSync("taskkill", ["/T", "/F", "/PID", String(dev.pid)]); else dev.kill("SIGKILL"); }
  }
  console.log(`${failed === 0 ? "passed" : "FAILED"}: ${failed} NG`);
  process.exit(failed === 0 ? 0 : 1);
})().catch((e) => { fs.rmSync(file, { force: true }); console.error(e); process.exit(1); });
