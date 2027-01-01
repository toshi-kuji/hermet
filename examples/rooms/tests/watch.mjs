// A page that is open while hermet dev builds a change, in a browser (#747): it loads again by itself once the new build
// is served, and what stays open (its WebSocket, the connection it waits on) does not hold the exchange up. Needs Playwright.
// The test edits this sample's own files (src/pages/room.html, src/lib.rs) and puts them back as they were.
// Usage (in examples/rooms; hermet on PATH): node tests/watch.mjs
//
//  1. Two windows on a room: a saved change is on both screens without a reload by hand, each loaded once, connected
//     again, and nothing in the console but the connections that ended. The time without an answer is short
//  2. A form that is being sent when the exchange begins is answered
//     With eight windows of one browser open, more than it opens connections to a host, the site's own requests are
//     answered, and the next change is on all of them
//  3. A build that fails loads nothing again
//  4. Saved again during the build: what was built first is not served, and the page loads once
//  5. Only a page that is opened gets the script, and its policy allows that script alone
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { chromium } from "../../../scripts/playwright.mjs";

const root = path.join(import.meta.dirname, "..");
const PORT = 8808;
const base = `http://127.0.0.1:${PORT}`;
const file = path.join(root, "src/pages/room.html");
const lib = path.join(root, "src/lib.rs");
const original = { page: fs.readFileSync(file, "utf8"), lib: fs.readFileSync(lib, "utf8") };
const title = (text) => original.page.replace("<h2>Room: {room}</h2>", `<h2>${text} {room}</h2>`);
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
let ng = 0;
const check = (name, ok, extra) => { if (!ok) ng += 1; console.log((ok ? "OK  " : "NG  ") + name + (extra === undefined ? "" : " | " + (typeof extra === "string" ? extra : JSON.stringify(extra)))); };

const dev = spawn("hermet", ["dev", "--fresh", "--port", String(PORT)], { cwd: root, stdio: ["ignore", "pipe", "pipe"] });
let log = "";
dev.stdout.on("data", (d) => (log += d));
dev.stderr.on("data", (d) => (log += d));
const until = async (what, test, seconds) => {
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await wait(20)) {
    if (await test()) return true;
    if (dev.exitCode !== null) break;
  }
  console.log(`not seen: ${what}\nthe end of hermet dev's output:\n${log.slice(-3000)}`);
  return false;
};
// A wait of its own limit: what does not come fails the test, and does not hold CI up
const within = (what, seconds, promise) => {
  let timer;
  return Promise.race([promise, new Promise((_, j) => (timer = setTimeout(() => j(new Error(`not within ${seconds} s: ${what}\n${log.slice(-3000)}`)), seconds * 1000)))]).finally(() => clearTimeout(timer));
};
let browser;
let given;
try {
  if (title("x") === original.page) throw new Error("src/pages/room.html has no <h2>Room: {room}</h2> to edit");
  if (!(await until("Ready", () => /^Ready/m.test(log) && /Watching /.test(log), 600))) throw new Error("hermet dev did not start");
  browser = await chromium.launch();
  const errors = [];
  // Windows of one browser (one context): they share its connections to the site
  const context = await browser.newContext();
  const open = async () => {
    const page = await context.newPage();
    page.loads = 0;
    page.on("load", () => (page.loads += 1));
    page.on("pageerror", (e) => errors.push(String(e)));
    page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
    await page.goto(`${base}/rooms/watch`);
    return page;
  };
  const shows = (page, text, seconds = 300) => page.locator("h2", { hasText: text }).waitFor({ timeout: seconds * 1000 }).then(() => true, () => false);
  const connected = (page) => page.locator("x-room [data-status]", { hasText: /^Connected\.$/ }).waitFor({ timeout: 10000 }).then(() => true, () => false);

  // 1 and 2
  const [a, b] = [await open(), await open()];
  check("two windows connect", (await connected(a)) && (await connected(b)));
  // The form, its last byte kept back until the exchange has begun: a client's connection to the room ends first
  const socket = new WebSocket(`ws://127.0.0.1:${PORT}/rooms/watch/ws`, { headers: { origin: base } });
  const closed = new Promise((r) => socket.addEventListener("close", (e) => r(e.code)));
  await within("the test's own connection", 10, new Promise((r, j) => { socket.addEventListener("open", r); socket.addEventListener("error", () => j(new Error("the test's own connection was refused"))); }));
  const body = "room=watch";
  const answered = new Promise((r) => {
    const form = http.request(`${base}/bell`, { method: "POST", headers: { origin: base, "content-type": "application/x-www-form-urlencoded", "content-length": body.length } }, (res) => { res.resume(); r(res.statusCode); });
    form.on("error", (e) => r(e.code || String(e)));
    form.write(body.slice(0, -1));
    closed.then(() => wait(1000)).then(() => form.end(body.slice(-1)));
    given = form;
  });
  const marks = log.length;
  fs.writeFileSync(file, title("Changed once in"));
  const code = await within("the end of the test's own connection, when the build is served", 120, closed);
  const ended = Date.now();
  check("the connection of a WebSocket client is closed for a restart (1012)", code === 1012, String(code));
  check("a form that was being sent when the exchange began is answered", (await within("the answer to the form", 15, answered)) === 303, await answered);
  check("the change is on both screens, without a reload by hand", (await shows(a, "Changed once in")) && (await shows(b, "Changed once in")));
  check("from the end of the old connections to the new page: under 4 s, the form's second included", Date.now() - ended < 4000, `${Date.now() - ended} ms`);
  check("both are connected again", (await connected(a)) && (await connected(b)));
  await wait(500);
  check("each was loaded once more, not twice", a.loads === 2 && b.loads === 2, [a.loads, b.loads]);
  check("one build for it", (log.slice(marks).match(/^Changed: /gm) || []).length === 1);
  const other = errors.filter((e) => !/ERR_(CONNECTION_REFUSED|CONNECTION_RESET|EMPTY_RESPONSE|INCOMPLETE_CHUNKED_ENCODING)|WebSocket connection to .* failed/.test(e));
  check("nothing in the console but connections that ended (the policy refuses nothing)", other.length === 0, other);

  // 2b. A browser opens six connections to a host at most: with more windows than that, the site's requests still go through
  const more = [];
  for (let i = 0; i < 6; i++) more.push(await open());
  await Promise.all(more.map(connected));
  const reached = await Promise.all([a, b, ...more].map((page) => page.evaluate(() => fetch("/", { signal: AbortSignal.timeout(5000) }).then((r) => r.status, (e) => String(e)))));
  check("eight windows of one browser are open: a request from each is answered", reached.every((status) => status === 200), reached);
  const loads = more.map((page) => page.loads);
  const many = log.length;
  fs.writeFileSync(file, title("Changed for eight in"));
  check("and a change is on all eight screens", (await Promise.all([a, b, ...more].map((page) => shows(page, "Changed for eight in", 120)))).every(Boolean));
  await wait(500);
  check("each loaded once more, for one build", more.every((page, i) => page.loads === loads[i] + 1) && (log.slice(many).match(/^Changed: /gm) || []).length === 1, more.map((page, i) => page.loads - loads[i]));
  for (const page of more) await page.close();
  errors.length = 0;

  // 3
  const broke = log.length;
  fs.writeFileSync(lib, original.lib + '\ncompile_error!("watch test: this must not build");\n');
  fs.writeFileSync(file, title("Never in"));
  check("a build that fails is reported", await until("the failed build", () => /The version from before is still served/.test(log.slice(broke)), 300));
  await wait(500);
  check("the pages were not loaded again", a.loads === 3 && b.loads === 3 && (await shows(a, "Changed for eight in", 1)), [a.loads, b.loads]);

  // 4
  fs.writeFileSync(lib, original.lib);
  fs.writeFileSync(file, title("Fixed in"));
  check("once it builds again, the page shows it", await shows(a, "Fixed in"));
  await wait(500);
  const twice = { log: log.length, loads: a.loads };
  fs.writeFileSync(file, title("First of two in"));
  await until("the build of the first save", () => /^Changed: /m.test(log.slice(twice.log)), 60);
  await wait(300);
  fs.writeFileSync(file, title("Second of two in"));
  check("saved again during the build: the last save is on the screen", await shows(a, "Second of two in"));
  await wait(500);
  check("what was built first was not served, and the page was loaded once", a.loads === twice.loads + 1 && /changed again meanwhile: not served/.test(log.slice(twice.log)), a.loads - twice.loads);

  // A file that is there only while the build runs: that build is not served, and the files are then as it found them
  const passing = log.length;
  const note = path.join(root, "tests/watch-note.txt");
  fs.writeFileSync(file, title("With a passing file in"));
  await until("the build beside which a file comes", () => /^Changed: /m.test(log.slice(passing)), 60);
  await wait(300);
  fs.writeFileSync(note, "not part of the site\n");
  await until("the build that is not served", () => /changed again meanwhile: not served/.test(log.slice(passing)), 300);
  fs.rmSync(note, { force: true });
  check("a file that came and went during the build: the change is on the screen", await shows(a, "With a passing file in", 60));

  // 5
  const script = "/__hermet_dev/events";
  const document = await fetch(`${base}/rooms/watch`, { headers: { accept: "text/html", "sec-fetch-dest": "document" } });
  const fetched = await fetch(`${base}/rooms/watch`, { headers: { "sec-fetch-dest": "empty" } });
  const hashes = (answer) => (answer.headers.get("content-security-policy").match(/script-src[^;]*/)[0].match(/'sha256-[^']+'/g) || []).length;
  check("a page that is opened has the script", (await document.text()).includes(script));
  check("the same address read by a script has not", !(await fetched.text()).includes(script));
  check("its policy has one hash more, and still no 'unsafe-inline'", hashes(document) === hashes(fetched) + 1 && !/script-src[^;]*'unsafe-inline'/.test(document.headers.get("content-security-policy")), [hashes(fetched), hashes(document)]);
} catch (e) {
  ng += 1;
  console.error(e);
} finally {
  fs.writeFileSync(file, original.page);
  fs.writeFileSync(lib, original.lib);
  fs.rmSync(path.join(root, "tests/watch-note.txt"), { force: true });
  given?.destroy();
  await browser?.close();
  dev.kill("SIGTERM");
  if (!(await Promise.race([new Promise((r) => (dev.exitCode !== null ? r(true) : dev.on("exit", () => r(true)))), wait(60000)]))) dev.kill("SIGKILL");
}
console.log(ng === 0 ? "passed" : `FAILED: ${ng} NG`);
process.exit(ng === 0 ? 0 : 1);
