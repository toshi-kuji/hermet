// hermet dev rebuilds when a file of the site changes (2026-11-29): a change is built while the version from before is
// still served, a build that passes takes its place, a build that fails leaves the version from before in place, and a build
// with the same output as what is served restarts nothing.
// The test edits this sample's own files (src/pages/home.html, src/lib.rs) and puts them back as they were.
// Usage (in examples/min-form; hermet on PATH, which installs the worker-build it needs on the first build): node tests/watch.mjs
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const root = path.join(import.meta.dirname, "..");
const PORT = 8785;
const base = `http://127.0.0.1:${PORT}`;
const page = path.join(root, "src/pages/home.html");
const lib = path.join(root, "src/lib.rs");
const admin = path.join(root, ".hermet/dev/default/admin.json");
const original = { page: fs.readFileSync(page, "utf8"), lib: fs.readFileSync(lib, "utf8") };
// Windows has no stop signal: there the test ends hermet dev and the workerd it started together (as closing its
// console would), and the checks of an orderly stop (during a build; admin.json removed) are for Linux and macOS
const windows = process.platform === "win32";
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
let failed = 0;
const check = (name, ok, detail) => { if (!ok) failed++; console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + (typeof detail === "string" ? detail : JSON.stringify(detail))}`); };
// A request that gets no answer in 10 s counts as no answer (status 0), so that no wait below can hang on one
const get = async () => { try { const res = await fetch(base + "/", { signal: AbortSignal.timeout(10000) }); return { status: res.status, body: await res.text() }; } catch (e) { return { status: 0, body: "" }; } };
const title = (text) => original.page.replace("<h1>Hermet form sample</h1>", `<h1>${text}</h1>`);

(async () => {
  if (!original.page.includes("<h1>Hermet form sample</h1>")) throw new Error("src/pages/home.html has no <h1>Hermet form sample</h1> to edit");
  const dev = spawn("hermet", ["dev", "--fresh", "--port", String(PORT)], { cwd: root, stdio: ["ignore", "pipe", "pipe"] });
  let log = "";
  dev.stdout.on("data", (d) => (log += d));
  dev.stderr.on("data", (d) => (log += d));
  const until = async (what, test, seconds) => { const began = Date.now(); for (let i = 0; i < seconds * 4; i++) { if (await test()) return true; if (dev.exitCode !== null) break; await wait(250); } const after = Math.round((Date.now() - began) / 1000); console.log(`${dev.exitCode !== null ? `hermet dev ended (exit code ${dev.exitCode}, signal ${dev.signalCode}) after ${after} s while waiting for` : `timed out after ${after} s (the limit is ${seconds} s) waiting for`}: ${what}\nthe end of hermet dev's output:\n${log.slice(-3000)}`); return false; };
  try {
    // 0. A file saved while the first build runs is not lost: it is in that build, or built right after it
    await wait(2000);
    fs.writeFileSync(page, title("Watch test 0"));
    check("hermet dev starts and says it watches the site folder", (await until("Ready", () => /^Ready/m.test(log) && /Watching /.test(log), 600)), undefined);
    check("a page saved during the first build is served", await until("the save during the first build", async () => (await get()).body.includes("Watch test 0"), 600), /^Changed: /m.test(log) ? "built right after the first build" : "it was in the first build");

    // When the save landed in the first build itself, hermet dev still builds once more for it (the same output:
    // nothing restarts). The next step starts once it has gone quiet, so that its change is a build of its own
    for (let quiet = 0, size = log.length; quiet < 12; await wait(250)) { if (log.length === size) quiet++; else { quiet = 0; size = log.length; } }

    // 1. A change: the version from before answers while the build runs, then the new one
    const marks = log.length;
    fs.writeFileSync(page, title("Watch test A"));
    const during = [];
    const arrived = await until("the first change is served", async () => { const got = await get(); during.push(got); return got.body.includes("Watch test A"); }, 600);
    check("a changed page is built and served", arrived);
    check("hermet dev said what changed", /Changed: .*home\.html/.test(log.slice(marks)));
    const before = during.filter((g) => !g.body.includes("Watch test A"));
    const old = before.filter((g) => g.status === 200 && g.body.includes("Watch test 0")).length;
    check("while it was built, the version from before answered", old >= 1, { answers: before.length, old });
    // The exchange itself (one workerd stops, the next starts) may refuse a few requests; nothing else is another answer
    check("no other answer in between (only the version from before, or no answer during the exchange)", before.every((g) => (g.status === 200 && g.body.includes("Watch test 0")) || g.status === 0 || g.status === 503), before.filter((g) => g.status !== 200).map((g) => g.status));
    check("admin.json is there for the new one", fs.existsSync(admin));

    // 2. A change that does not build: the version from before stays
    const broke = log.length;
    fs.writeFileSync(lib, original.lib + '\ncompile_error!("watch test: this must not build");\n');
    fs.writeFileSync(page, title("Watch test never"));
    check("a build that fails is reported, and the version from before is said to be still served", await until("the failed build", () => /The version from before is still served/.test(log.slice(broke)), 600));
    const kept = await get();
    check("after the failed build the page is still the one from before", kept.status === 200 && kept.body.includes("Watch test A"), kept.status);

    // 3. Fixed: the next build is served
    fs.writeFileSync(lib, original.lib);
    fs.writeFileSync(page, title("Watch test B"));
    check("once it builds again, the new page is served", await until("the fixed build is served", async () => (await get()).body.includes("Watch test B"), 600));

    // 3b. Saved again during the build, twice in a row: the last save is the one served
    const twice = log.length;
    const builds = () => (log.slice(twice).match(/^Changed: /gm) || []).length;
    fs.writeFileSync(page, title("Watch test D1"));
    await until("the first of the builds begins", () => builds() >= 1, 60);
    fs.writeFileSync(page, title("Watch test D2"));
    await until("the second of the builds begins", () => builds() >= 2, 600);
    fs.writeFileSync(page, title("Watch test D3"));
    check("a save during each of two builds in a row: the last one is served", await until("the last save is served", async () => (await get()).body.includes("Watch test D3"), 600), { builds: builds() });

    // 4. A change that leaves the build as it is (a file the site does not use): workerd is not exchanged
    const same = log.length;
    const note = path.join(root, "tests/watch-note.txt");
    fs.writeFileSync(note, "not part of the site\n");
    const meanwhile = [];
    const said = await until("the build that changes nothing", async () => { meanwhile.push(await get()); return /It keeps running/.test(log.slice(same)); }, 600);
    fs.rmSync(note, { force: true });
    check("a build with the same output is said to be the same, and nothing is restarted", said && !/^Ready/m.test(log.slice(same)) && meanwhile.every((g) => g.status === 200 && g.body.includes("Watch test D3")), meanwhile.filter((g) => g.status !== 200).map((g) => g.status));
    // Removing the note is one more such build: wait for it, so that stopping does not land in the middle of a build
    await until("the build after the note is removed", () => (log.slice(same).match(/It keeps running/g) || []).length >= 2, 600);

    // 5. Told to stop while a change is being built: it ends once that build has, starts nothing new, leaves nothing
    if (windows) {
      spawnSync("taskkill", ["/T", "/F", "/PID", String(dev.pid)]);
      await until("hermet dev ends", () => dev.exitCode !== null || dev.signalCode !== null, 60);
      check("hermet dev and its workerd end when their process tree is ended", dev.exitCode !== null || dev.signalCode !== null, { exitCode: dev.exitCode, signal: dev.signalCode });
    } else {
      const last = log.length;
      fs.writeFileSync(page, title("Watch test C"));
      await until("the build of the last change begins", () => /Changed: .*home\.html/.test(log.slice(last)), 60);
      dev.kill("SIGTERM");
      await until("hermet dev ends", () => dev.exitCode !== null || dev.signalCode !== null, 600);
      check("hermet dev ends when told to stop during a build", dev.exitCode !== null || dev.signalCode !== null, { exitCode: dev.exitCode, signal: dev.signalCode });
      check("the build that was running when it was told to stop is not started", !/^Ready/m.test(log.slice(last)));
    }
    check("the port no longer answers", (await get()).status === 0);
    if (!windows) check("admin.json is gone", !fs.existsSync(admin));
  } finally {
    fs.writeFileSync(page, original.page);
    fs.writeFileSync(lib, original.lib);
    fs.rmSync(path.join(root, "tests/watch-note.txt"), { force: true });
    if (dev.exitCode === null && dev.signalCode === null) { if (windows) spawnSync("taskkill", ["/T", "/F", "/PID", String(dev.pid)]); else dev.kill("SIGKILL"); }
  }
  console.log(`${failed === 0 ? "passed" : "FAILED"}: ${failed} NG`);
  process.exit(failed === 0 ? 0 : 1);
})().catch((e) => { fs.writeFileSync(page, original.page); fs.writeFileSync(lib, original.lib); console.error(e); process.exit(1); });
