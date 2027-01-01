// The same file for everyone (a File of Api::get(shared(…), …); plan 12.1, continuing D32): the public read-aloud /audio-shared/{slug}/{num}
//  1. 200 for a guest, the whole file (audio/mpeg, Accept-Ranges, inline, Content-Length). CSP sandbox, nosniff, no Set-Cookie.
//     The browser gets public, max-age=3600 (the shorter of the time left in the Shared Renderer cache and one hour). The Shared Renderer's creation time is not exposed
//  2. Range: bytes=0-99 is 206 with Content-Range, bytes=-100 is the tail, bytes=1000- goes to the end, outside the file is 416.
//     HEAD ignores Range: 200 with the full Content-Length (RFC 9110 §14.2; fixed on 2026-11-20 after review feedback)
//  3. Multiple ranges, and a Range with If-Range, return the whole file with 200
//  4. Production (with Workers Cache): the second request is a HIT in the Shared Renderer cache. Range is also a 206 from the cache.
//     With the check entry point whose Shared Renderer TTL is 120 seconds (/checks/audio-ttl/…), the browser max-age shrinks to match the time left in the cache
//     (fixed on 2026-11-20 after review feedback. Before, the original TTL was passed through, so a copy near its expiry stayed for another full TTL)
//  5. 404 for an article that does not exist and for one without public audio. POST is 405. The members-only /audio/{slug}/{num} still gives guests 401.
//     A public entry point that returns a key outside the location declared with App::shared_r2 (shared/ in AUDIO) is 500 (added on 2026-11-20 after review)
//  6. Browser: a guest can play and seek with <audio>, and every Range request is 206
//
// Usage: node tests/audio-shared.mjs [http://127.0.0.1:8789]
//   Put shared/kenpo/1.mp3 (the public audio) into the R2 bucket beforehand (locally: hermet dev r2 AUDIO put shared/kenpo/1.mp3 --path …). With wrangler dev there is no cache, so the Gate slices the range
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import * as playwright from "../../../scripts/playwright.mjs";
const browserName = process.env.HERMET_BROWSER || "chromium";
const base = (process.argv[2] || "http://127.0.0.1:8789").replace(/\/$/, "");
const local = base.startsWith("http://127.0.0.1");
const AUDIO = "/audio-shared/kenpo/1";

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "audio-shared-test-"));
function curl(url, args = []) {
  const h = path.join(tmp, "h"), o = path.join(tmp, "o");
  fs.rmSync(o, { force: true });
  execFileSync("curl", ["-sS", "--max-time", "60", "-D", h, "-o", o, ...args, url]);
  const blocks = fs.readFileSync(h, "latin1").split(/\r?\n\r?\n/).filter((b) => /^HTTP\/\S+ \d/.test(b) && !/Connection established/i.test(b));
  const lines = (blocks.pop() || "").split(/\r?\n/);
  const headers = {};
  for (const l of lines.slice(1)) { const i = l.indexOf(":"); if (i > 0) headers[l.slice(0, i).trim().toLowerCase()] = l.slice(i + 1).trim(); }
  return { status: Number(lines[0].split(" ")[1]), headers, body: fs.existsSync(o) ? fs.readFileSync(o) : Buffer.alloc(0) };
}

(async () => {
  const results = [];
  const check = (label, ok, detail) => { results.push(ok); console.log(`${ok ? "OK  " : "NG  "} ${label}${detail ? "  " + JSON.stringify(detail) : ""}`); };
  const guardOk = (h) => h["content-security-policy"] === "default-src 'none'; sandbox" && h["x-content-type-options"] === "nosniff" && !h["set-cookie"];
  const browserCache = (h) => h["cache-control"] === "public, max-age=3600";

  // 1
  const full = curl(base + AUDIO);
  const size = Number(full.headers["content-length"]);
  check("guest gets 200, audio/mpeg, Accept-Ranges, inline, Content-Length, the whole file", full.status === 200 && full.headers["content-type"] === "audio/mpeg" && full.headers["accept-ranges"] === "bytes" && full.headers["content-disposition"] === "inline" && size > 100000 && full.body.length === size, { status: full.status, size, got: full.body.length });
  check("CSP sandbox, nosniff, no Set-Cookie. The browser gets public, max-age=3600. The creation time is not exposed", guardOk(full.headers) && browserCache(full.headers) && !full.headers["x-hermet-shared-renderer-made-at"], { cc: full.headers["cache-control"], sharedRenderer: full.headers["x-hermet-shared-renderer-cache-control"] });

  // 2
  const r1 = curl(base + AUDIO, ["-H", "range: bytes=0-99"]);
  check("bytes=0-99 is 206, Content-Range bytes 0-99/size, the same 100 bytes", r1.status === 206 && r1.headers["content-range"] === `bytes 0-99/${size}` && r1.body.length === 100 && r1.body.equals(full.body.subarray(0, 100)) && guardOk(r1.headers) && browserCache(r1.headers), { status: r1.status, cr: r1.headers["content-range"], cache: r1.headers["x-hermet-shared-renderer-cache"] });
  const r2 = curl(base + AUDIO, ["-H", "range: bytes=-100"]);
  check("bytes=-100 is the last 100 bytes", r2.status === 206 && r2.headers["content-range"] === `bytes ${size - 100}-${size - 1}/${size}` && r2.body.equals(full.body.subarray(size - 100)), { cr: r2.headers["content-range"] });
  const r3 = curl(base + AUDIO, ["-H", "range: bytes=1000-"]);
  check("bytes=1000- is from byte 1000 to the end", r3.status === 206 && r3.body.length === size - 1000 && r3.body.equals(full.body.subarray(1000)), { cr: r3.headers["content-range"], got: r3.body.length });
  const mid = curl(base + AUDIO, ["-H", "range: bytes=5000000-5065535"]);
  check("the middle 64 KiB (bytes=5000000-5065535) are the same bytes too", mid.status === 206 && mid.body.equals(full.body.subarray(5000000, 5065536)), { cr: mid.headers["content-range"] });
  const r4 = curl(base + AUDIO, ["-H", `range: bytes=${size}-`]);
  // A 416 is text/plain, no-cache, without Content-Disposition, both when the cache returns it and when the Gate slices from the whole file (locally)
  check("outside the file is 416, Content-Range bytes */size, text/plain, no-cache, no Content-Disposition", r4.status === 416 && r4.headers["content-range"] === `bytes */${size}` && guardOk(r4.headers) && r4.headers["content-type"] === "text/plain; charset=utf-8" && r4.headers["cache-control"] === "no-cache" && !r4.headers["content-disposition"], { status: r4.status, cr: r4.headers["content-range"], type: r4.headers["content-type"], cc: r4.headers["cache-control"], cd: r4.headers["content-disposition"] });
  const h1 = curl(base + AUDIO, ["-I", "-H", "range: bytes=0-9"]);
  check("HEAD ignores Range (bytes=0-9): 200, no Content-Range, Content-Length of the whole", h1.status === 200 && !h1.headers["content-range"] && Number(h1.headers["content-length"]) === size, { status: h1.status, cr: h1.headers["content-range"], len: h1.headers["content-length"] });
  const h3 = curl(base + AUDIO, ["-I", "-H", `range: bytes=${size}-`]);
  check("HEAD with a Range outside the file is 200, not 416", h3.status === 200 && Number(h3.headers["content-length"]) === size, { status: h3.status });
  const h2 = curl(base + AUDIO, ["-I"]);
  check("HEAD (no Range) is 200, Content-Length of the whole", h2.status === 200 && Number(h2.headers["content-length"]) === size, { status: h2.status });

  // 3
  const multi = curl(base + AUDIO, ["-H", "range: bytes=0-9,100-109"]);
  check("multiple ranges get 200 and the whole file (no multipart)", multi.status === 200 && !multi.headers["content-range"] && multi.body.length === size && multi.headers["content-type"] === "audio/mpeg", { status: multi.status, type: multi.headers["content-type"] });
  const ir = curl(base + AUDIO, ["-H", "range: bytes=0-99", "-H", 'if-range: "old-version"']);
  check("a Range with If-Range gets 200 and the whole file", ir.status === 200 && !ir.headers["content-range"] && ir.body.length === size, { status: ir.status, got: ir.body.length });

  // 4
  if (!local) {
    const again = curl(base + AUDIO, ["-I"]);
    const againRange = curl(base + AUDIO, ["-H", "range: bytes=200-299"]);
    check("production: the second request is a HIT in the Shared Renderer cache (Shared Renderer TTL is 1 day)", again.headers["x-hermet-shared-renderer-cache"] === "HIT" && /max-age=86400/.test(again.headers["x-hermet-shared-renderer-cache-control"] || ""), { cache: again.headers["x-hermet-shared-renderer-cache"], sharedRenderer: again.headers["x-hermet-shared-renderer-cache-control"] });
    check("production: Range is also a 206 from the cache (HIT)", againRange.status === 206 && againRange.headers["x-hermet-shared-renderer-cache"] === "HIT" && againRange.body.equals(full.body.subarray(200, 300)), { status: againRange.status, cache: againRange.headers["x-hermet-shared-renderer-cache"] });
    // The entry point with a Shared Renderer TTL of 120 seconds. After the first request, a second one (HIT) 4 seconds later has its max-age reduced by that much
    const ttlUrl = base + "/checks/audio-ttl/kenpo/1";
    // max-age. no-cache (the Shared Renderer entry just expired) counts as 0 (fixed on 2026-11-20 after review. Before, it became NaN and crashed)
    const maxAge = (r) => /no-cache/.test(r.headers["cache-control"] || "") ? 0 : Number((/max-age=(\d+)/.exec(r.headers["cache-control"] || "") || [])[1]);
    // Fetch a HIT twice, 3 seconds apart, and look for a pair where the second max-age is at least 2 seconds lower (up to 10 pairs). All must be 120 or less.
    // A broken implementation that returns a fixed value (always 115, say) never yields such a pair (fixed on 2026-11-20 after review. Before, one HIT at 115 or below passed).
    // The second request may hit the cache at another location and not decrease, so the pairs are repeated. Right after a deploy, MISSes can go on for a while
    const seen = [];
    let pair = null;
    const sleep = (ms) => new Promise((res) => setTimeout(res, ms));
    for (let i = 0; i < 10 && !pair; i++) {
      const a = curl(ttlUrl, ["-I"]);
      await sleep(3000);
      const b = curl(ttlUrl, ["-I"]);
      // Keep the observed values as numbers (fixed on 2026-11-20 after review. Before, numbers were re-extracted from the display strings, so a side missing
      // max-age dropped out of the check, and when both were missing it stopped with a TypeError)
      seen.push([{ cache: a.headers["x-hermet-shared-renderer-cache"], age: maxAge(a) }, { cache: b.headers["x-hermet-shared-renderer-cache"], age: maxAge(b) }]);
      const hits = a.headers["x-hermet-shared-renderer-cache"] === "HIT" && b.headers["x-hermet-shared-renderer-cache"] === "HIT";
      if (hits && maxAge(b) > 0 && maxAge(b) <= maxAge(a) - 2) pair = [a, b];
      else await sleep(1000);
    }
    const all = seen.flat();
    check("production: at the entry point with a 120 s Shared Renderer TTL, the max-age of a HIT shrinks with the time left (a pair exists where the HIT 3 s later is at least 2 s lower; every response has a numeric max-age of 0 to 120, no-cache counts as 0)", !!pair && all.every((o) => Number.isFinite(o.age) && o.age >= 0 && o.age <= 120), { seen: seen.map(([a, b]) => `${a.cache} ${a.age} → ${b.cache} ${b.age}`) });
  }

  // 5
  const nf = curl(base + "/audio-shared/kenpo/9999");
  check("404 for an article that does not exist", nf.status === 404 && guardOk(nf.headers), { status: nf.status });
  const nf2 = curl(base + "/audio-shared/kenpo/2");
  check("404 for an article without public audio", nf2.status === 404, { status: nf2.status });
  const post = curl(base + AUDIO, ["-X", "POST", "-H", "sec-fetch-site: same-origin", "-H", "content-type: application/x-www-form-urlencoded", "--data", "a=1"]);
  check("POST is 405 (Allow: GET, HEAD)", post.status === 405 && post.headers["allow"] === "GET, HEAD", { status: post.status, allow: post.headers["allow"] });
  const outside = curl(base + "/checks/audio-outside");
  check("a public entry point returning a key outside the location declared with App::shared_r2 is 500 (Hermet does not read it; without the protection it would be 404)", outside.status === 500 && !(outside.headers["content-type"] || "").startsWith("audio"), { status: outside.status });
  const member = curl(base + "/audio/kenpo/1", ["-H", "sec-fetch-site: same-origin"]);
  check("the members-only /audio/kenpo/1 still gives guests 401 (private, no-store)", member.status === 401 && member.headers["cache-control"] === "private, no-store", { status: member.status });

  // 6: browser (guest)
  const proxy = !local && process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY } : undefined;
  const launch = { ...(proxy ? { proxy } : {}), ...(browserName === "chromium" ? { args: ["--autoplay-policy=no-user-gesture-required"] } : {}) };
  const browser = await playwright[browserName].launch(launch);
  const context = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {});
  const page = await context.newPage();
  const audioReqs = [];
  page.on("response", (r) => { if (new URL(r.url()).pathname === AUDIO) audioReqs.push({ status: r.status(), range: r.request().headers()["range"] || "-" }); });
  const violations = [];
  page.on("console", (m) => { if (/Content.Security.Policy/i.test(m.text())) violations.push(m.text().slice(0, 100)); });
  await page.goto(base + "/law/kenpo/1");
  const state = () => page.evaluate(() => { const a = window.__a; return { t: Math.round(a.currentTime), error: a.error ? a.error.code : null, ready: a.readyState }; });
  await page.evaluate((src) => { const a = new Audio(src); a.muted = true; window.__a = a; a.play().catch((e) => { window.__playErr = e.name; }); }, AUDIO);
  await page.waitForTimeout(2500);
  const playing = await state();
  await page.evaluate(() => { window.__a.currentTime = 500; });
  await page.waitForTimeout(2500);
  const seeked = await state();
  check("guest: <audio> plays and can seek to 500 seconds", playing.error === null && playing.t >= 1 && seeked.error === null && seeked.t >= 500, { playing, seeked });
  check("every audio request in the meantime is 206 (with Range)", audioReqs.length >= 1 && audioReqs.every((r) => r.status === 206 && r.range !== "-"), { audioReqs });
  check("no CSP violations (media-src 'self')", violations.length === 0, { violations });
  await browser.close();
  console.log(`url: ${base}  browser: ${browserName}`);
  process.exit(results.every(Boolean) ? 0 : 1);
})().catch((e) => { console.error(String(e.message || e).split("\n")[0]); process.exit(2); });
