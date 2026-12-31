// Per-user files (Api::get(only_for(…), …); plan 12.1, D32 stage 3): article read-aloud /audio/{slug}/{num} (members only)
//  1. Guests get 401 (status code only). The response is private, no-store, CSP sandbox, nosniff
//  2. Logged-in user: without Range, 200 (audio/mpeg, Accept-Ranges, inline, Content-Length)
//  3. Range: bytes=0-99 is 206 with Content-Range, bytes=-100 is the tail, outside the file is 416 (bytes */size).
//     HEAD ignores Range: 200 with the full Content-Length (RFC 9110 §14.2; fixed on 2026-11-20 after review feedback)
//  4. 403 from another origin. 404 for an article that does not exist and for an article without audio yet. POST is 405
//  5. Browser: <audio> can play and seek, and every Range request is 206. After logout, the Range of the next seek is 401,
//     and the audio stops (the session is checked on every Range request, so revocation takes effect at once)
//
// Usage: node tests/audio.mjs [http://127.0.0.1:8789]
//   Put kenpo/1.mp3 into the R2 bucket beforehand (locally: hermet dev r2 AUDIO put kenpo/1.mp3 --path kenpo-1.mp3 --content-type audio/mpeg). Make it 10 minutes at 128 kbps (about 9.6 MB). If it is short, the browser
//   fetches all of it in the first request, and no request comes for the seek after logout (what was already fetched keeps playing after revocation)
//   ffmpeg -f lavfi -i "sine=frequency=330:duration=600" -ac 1 -ar 44100 -b:a 128k kenpo-1.mp3
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import * as playwright from "../../../scripts/playwright.mjs";
const browserName = process.env.HERMET_BROWSER || "chromium";
const base = (process.argv[2] || "http://127.0.0.1:8789").replace(/\/$/, "");
const local = base.startsWith("http://127.0.0.1");
const AUDIO = "/audio/kenpo/1";

// Sends one request with curl. Headers and body go to separate files (the body is audio bytes, so it is not read as text)
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "audio-test-"));
function curl(url, args = []) {
  const h = path.join(tmp, "h"), o = path.join(tmp, "o");
  fs.rmSync(o, { force: true });
  execFileSync("curl", ["-sS", "--max-time", "30", "-D", h, "-o", o, ...args, url]);
  const blocks = fs.readFileSync(h, "latin1").split(/\r?\n\r?\n/).filter((b) => /^HTTP\/\S+ \d/.test(b) && !/Connection established/i.test(b));
  const lines = (blocks.pop() || "").split(/\r?\n/);
  const headers = {};
  for (const l of lines.slice(1)) { const i = l.indexOf(":"); if (i > 0) headers[l.slice(0, i).trim().toLowerCase()] = l.slice(i + 1).trim(); }
  return { status: Number(lines[0].split(" ")[1]), headers, body: fs.existsSync(o) ? fs.readFileSync(o) : Buffer.alloc(0) };
}

(async () => {
  const results = [];
  const check = (label, ok, detail) => { results.push(ok); console.log(`${ok ? "OK  " : "NG  "} ${label}${detail ? "  " + JSON.stringify(detail) : ""}`); };
  const so = ["-H", "sec-fetch-site: same-origin"];
  const guardOk = (h) => h["cache-control"] === "private, no-store" && h["content-security-policy"] === "default-src 'none'; sandbox" && h["x-content-type-options"] === "nosniff";

  // 1
  const guest = curl(base + AUDIO, so);
  check("guest gets 401; private, no-store, CSP sandbox, nosniff", guest.status === 401 && guardOk(guest.headers), { status: guest.status, cc: guest.headers["cache-control"] });

  // Log in (form; get the cookie)
  const user = `audio-${Date.now().toString(36)}`;
  const login = curl(base + "/login", [...so, "-X", "POST", "-H", "content-type: application/x-www-form-urlencoded", "--data", `name=${user}&next=%2Flaws`]);
  const cookie = (login.headers["set-cookie"] || "").split(";")[0];
  check("logged in (Set-Cookie)", login.status === 303 && cookie.includes("="), { status: login.status });
  const auth = [...so, "-H", `cookie: ${cookie}`];

  // 2
  const full = curl(base + AUDIO, auth);
  const size = Number(full.headers["content-length"]);
  check("without Range: 200, audio/mpeg, Accept-Ranges, inline, Content-Length", full.status === 200 && full.headers["content-type"] === "audio/mpeg" && full.headers["accept-ranges"] === "bytes" && full.headers["content-disposition"] === "inline" && size > 100000 && full.body.length === size && guardOk(full.headers), { status: full.status, size, got: full.body.length });

  // 3
  const r1 = curl(base + AUDIO, [...auth, "-H", "range: bytes=0-99"]);
  check("bytes=0-99 is 206, Content-Range bytes 0-99/size, 100 bytes", r1.status === 206 && r1.headers["content-range"] === `bytes 0-99/${size}` && r1.body.length === 100 && r1.body.equals(full.body.subarray(0, 100)), { status: r1.status, cr: r1.headers["content-range"] });
  const r2 = curl(base + AUDIO, [...auth, "-H", "range: bytes=-100"]);
  check("bytes=-100 is the last 100 bytes", r2.status === 206 && r2.headers["content-range"] === `bytes ${size - 100}-${size - 1}/${size}` && r2.body.equals(full.body.subarray(size - 100)), { cr: r2.headers["content-range"] });
  const r3 = curl(base + AUDIO, [...auth, "-H", "range: bytes=1000-"]);
  check("bytes=1000- is from byte 1000 to the end", r3.status === 206 && r3.body.length === size - 1000 && r3.body.equals(full.body.subarray(1000)), { cr: r3.headers["content-range"] });
  const r4 = curl(base + AUDIO, [...auth, "-H", `range: bytes=${size}-`]);
  check("outside the file is 416, Content-Range bytes */size", r4.status === 416 && r4.headers["content-range"] === `bytes */${size}` && guardOk(r4.headers), { status: r4.status, cr: r4.headers["content-range"] });
  // R2 is read in a single call (2026-11-20): the Range is passed to R2 as is before the size is known, so check overruns and large numbers
  const over = curl(base + AUDIO, [...auth, "-H", `range: bytes=${size - 10}-${size + 1000}`]);
  check("a range past the end is a 206 up to the end (the last 10 bytes)", over.status === 206 && over.headers["content-range"] === `bytes ${size - 10}-${size - 1}/${size}` && over.headers["content-length"] === "10" && over.body.equals(full.body.subarray(size - 10)), { status: over.status, cr: over.headers["content-range"] });
  const bigSuffix = curl(base + AUDIO, [...auth, "-H", `range: bytes=-${size + 5000}`]);
  check("a suffix larger than the file is a 206 for the whole file (bytes 0-last/size)", bigSuffix.status === 206 && bigSuffix.headers["content-range"] === `bytes 0-${size - 1}/${size}` && bigSuffix.body.length === size, { status: bigSuffix.status, cr: bigSuffix.headers["content-range"] });
  const huge = curl(base + AUDIO, [...auth, "-H", "range: bytes=18446744073709551615-"]);
  const zeroSuffix = curl(base + AUDIO, [...auth, "-H", "range: bytes=-0"]);
  const hugeEnd = curl(base + AUDIO, [...auth, "-H", "range: bytes=5-18446744073709551615"]);
  check("a huge start and bytes=-0 are 416 (bytes */size); a huge end is a 206 up to the end", huge.status === 416 && huge.headers["content-range"] === `bytes */${size}` && zeroSuffix.status === 416 && zeroSuffix.headers["content-range"] === `bytes */${size}` && hugeEnd.status === 206 && hugeEnd.headers["content-range"] === `bytes 5-${size - 1}/${size}`, { huge: huge.status, zeroSuffix: zeroSuffix.status, hugeEnd: [hugeEnd.status, hugeEnd.headers["content-range"]] });
  const one = curl(base + AUDIO, [...auth, "-H", `range: bytes=${size - 1}-`]);
  check("the last byte (bytes=size-1-) is 206, 1 byte", one.status === 206 && one.headers["content-range"] === `bytes ${size - 1}-${size - 1}/${size}` && one.body.length === 1, { status: one.status, cr: one.headers["content-range"] });
  const h1 = curl(base + AUDIO, [...auth, "-I", "-H", "range: bytes=0-9"]);
  check("HEAD ignores Range (bytes=0-9): 200, no Content-Range, Content-Length of the whole (curl -I does not read the body)", h1.status === 200 && !h1.headers["content-range"] && Number(h1.headers["content-length"]) === size && guardOk(h1.headers), { status: h1.status, len: h1.headers["content-length"] });

  // A Range with If-Range is not used; the whole file is returned with 200 (no ETag is sent yet, so there is nothing to compare)
  const ir = curl(base + AUDIO, [...auth, "-H", "range: bytes=0-99", "-H", 'if-range: "old-version"']);
  check("a Range with If-Range gets 200 and the whole file (no Content-Range)", ir.status === 200 && !ir.headers["content-range"] && ir.body.length === size, { status: ir.status, got: ir.body.length });
  // logged_in(…), without member types, gives guests 401 too (the handler is not called). Logged-in users can get it
  const dGuest = curl(base + "/checks/private-default", so);
  check("logged_in(…): guests get 401", dGuest.status === 401 && guardOk(dGuest.headers), { status: dGuest.status });
  const dUser = curl(base + "/checks/private-default", auth);
  check("logged_in(…): logged-in users get 200, attachment, their own ID", dUser.status === 200 && dUser.headers["content-disposition"].startsWith('attachment; filename="me.csv"') && dUser.body.toString() === `user\n${user}\n`, { status: dUser.status, cd: dUser.headers["content-disposition"] });

  // 4
  const cross = curl(base + AUDIO, ["-H", "sec-fetch-site: cross-site", "-H", `cookie: ${cookie}`]);
  check("403 from another origin, even with the cookie", cross.status === 403 && !cross.headers["content-type"]?.startsWith("audio"), { status: cross.status });
  check("404 for an article that does not exist", curl(base + "/audio/kenpo/9999", auth).status === 404);
  check("404 for an article without audio yet", curl(base + "/audio/kenpo/2", auth).status === 404);
  const post = curl(base + AUDIO, [...auth, "-X", "POST", "-H", "content-type: application/x-www-form-urlencoded", "--data", "a=1"]);
  check("POST is 405 (Allow: GET, HEAD)", post.status === 405 && post.headers["allow"] === "GET, HEAD", { status: post.status, allow: post.headers["allow"] });

  // 5: browser
  const proxy = !local && process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY } : undefined;
  const launch = { ...(proxy ? { proxy } : {}), ...(browserName === "chromium" ? { args: ["--autoplay-policy=no-user-gesture-required"] } : {}) };
  const browser = await playwright[browserName].launch(launch);
  const context = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {});
  const page = await context.newPage();
  const audioReqs = [];
  page.on("response", (r) => { if (new URL(r.url()).pathname === AUDIO) audioReqs.push({ status: r.status(), range: r.request().headers()["range"] || "-" }); });
  const violations = [];
  page.on("console", (m) => { if (/Content.Security.Policy/i.test(m.text())) violations.push(m.text().slice(0, 100)); });
  await page.goto(base + "/login?next=/law/kenpo/1");
  await page.fill('input[name="name"]', `${user}b`);
  await Promise.all([page.waitForURL((u) => u.pathname === "/law/kenpo/1"), page.click('form[action="/login"] button[type="submit"]')]);
  const state = () => page.evaluate(() => { const a = window.__a; return { t: Math.round(a.currentTime), error: a.error ? a.error.code : null, ready: a.readyState }; });
  await page.evaluate((src) => { const a = new Audio(src); a.muted = true; window.__a = a; a.play().catch((e) => { window.__playErr = e.name; }); }, AUDIO);
  await page.waitForTimeout(2500);
  const playing = await state();
  await page.evaluate(() => { window.__a.currentTime = 120; });
  await page.waitForTimeout(2500);
  const seeked = await state();
  check("logged-in user: <audio> plays (no error) and can seek to 120 seconds", playing.error === null && playing.t >= 1 && seeked.error === null && seeked.t >= 120, { playing, seeked });
  check("every audio request in the meantime is 206 (with Range)", audioReqs.length >= 1 && audioReqs.every((r) => r.status === 206 && r.range !== "-"), { audioReqs });
  check("no CSP violations (media-src 'self')", violations.length === 0, { violations });
  // Log out (the header form), then seek
  const before = audioReqs.length;
  // Log out in another tab (the page with the audio stays open)
  const other = await context.newPage();
  await other.goto(base + "/law/kenpo/1");
  await other.locator('form[action="/logout"] button').waitFor({ timeout: 10000 });
  await Promise.all([other.waitForURL((u) => u.pathname === "/laws"), other.locator('form[action="/logout"] button').click()]);
  // Seek to a part not fetched yet (near the end). For parts already fetched the browser plays from its own copy, so no request comes
  await page.evaluate(() => { window.__a.currentTime = 560; });
  await page.waitForTimeout(3000);
  const after = await state();
  const later = audioReqs.slice(before);
  check("after logout, the Range of the seek is 401 and the audio stops (revocation takes effect at once)", later.length >= 1 && later.every((r) => r.status === 401) && after.error !== null, { later, after });
  await browser.close();
  console.log(`url: ${base}  browser: ${browserName}`);
  process.exit(results.every(Boolean) ? 0 : 1);
})().catch((e) => { console.error(String(e.message || e).split("\n")[0]); process.exit(2); });
