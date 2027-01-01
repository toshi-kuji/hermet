// Checks audio playback through real HTTPS and Cloudflare (D32 stage 3, "before general release"; ToDo d32-https-preview)
// Compares, with the same steps, the members-only /audio/kenpo/1 (Api::get(only_for(…), …); the session is checked on every Range request)
// and the same-for-everyone /audio-shared/kenpo/1 (Api::get(shared(…), …); the Shared Renderer cache slices the Range).
//  1. It plays
//  2. Pause, wait PAUSE_SEC seconds (default 60), resume: playback advances (even if the connection dropped, the rest can be fetched again)
//  3. Seeks to parts not fetched yet (300 s, 560 s) and a backward seek to a fetched part (5 s) complete. Measures the time until seeked
//  4. Every audio request is 200 or 206. Reports the count and the time to first byte (TTFB)
//     For members' audio, each request reads KV 3 times (session, ended marker, revoked marker; read in parallel) and R2 once (get; on 2026-11-20
//     reduced from two calls, head and get) (load_session and serve_file_inner in runtime.rs). So KV reads are counted as requests × 3
//
// Usage: node tests/audio-playback.mjs [https://hermet-law.zushi323.workers.dev]  (HERMET_BROWSER=firefox for Firefox)
import * as playwright from "../../../scripts/playwright.mjs";
const browserName = process.env.HERMET_BROWSER || "chromium";
const base = (process.argv[2] || "https://hermet-law.zushi323.workers.dev").replace(/\/$/, "");
const local = base.startsWith("http://127.0.0.1");
const PAUSE_SEC = Number(process.env.PAUSE_SEC || 60);
const SEEK_LIMIT_MS = 5000;

const median = (a) => { if (!a.length) return NaN; const s = [...a].sort((x, y) => x - y); const m = s.length >> 1; return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2; };

(async () => {
  const results = [];
  const check = (label, ok, detail) => { results.push(ok); console.log(`${ok ? "OK  " : "NG  "} ${label}${detail ? "  " + JSON.stringify(detail) : ""}`); };
  const proxy = !local && process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY } : undefined;
  const launch = { ...(proxy ? { proxy } : {}), ...(browserName === "chromium" ? { args: ["--autoplay-policy=no-user-gesture-required"] } : {}) };
  const browser = await playwright[browserName].launch(launch);
  const summary = [];

  for (const kind of ["member", "public"]) {
    const src = kind === "member" ? "/audio/kenpo/1" : "/audio-shared/kenpo/1";
    const context = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {});
    const page = await context.newPage();
    if (kind === "member") {
      await page.goto(base + "/login?next=/law/kenpo/1");
      await page.fill('input[name="name"]', `play-${Date.now().toString(36)}`);
      await Promise.all([page.waitForURL((u) => u.pathname === "/law/kenpo/1"), page.click('form[action="/login"] button[type="submit"]')]);
    } else {
      await page.goto(base + "/law/kenpo/1");
    }
    // Record as soon as the response arrives (status code, TTFB, when the request was sent). Cache info is added later.
    // Recording after a wait could count the same exchange twice, as "failed" and "206", if the browser aborted it meanwhile (fixed on 2026-11-20 after review).
    // On a seek the browser aborts the previous stream itself (ERR_ABORTED), so that is only marked as "aborted" and not counted as a failure.
    // Requests that failed before a response stay recorded as failures
    const reqs = [];
    const byReq = new Map();
    // Keep every request sent here, without waiting for the response. Counts during the pause and after resuming come from this
    // (fixed on 2026-11-20 after review. Counting only requests that got a response or failed missed requests still waiting at the cutoff)
    const sentAt = new Map();
    const started = [];
    page.on("request", (rq) => {
      if (new URL(rq.url()).pathname !== src) return;
      const at = Date.now();
      sentAt.set(rq, at);
      started.push({ rq, at, range: rq.headers()["range"] || "-" });
    });
    page.on("response", (res) => {
      const rq = res.request();
      if (new URL(rq.url()).pathname !== src) return;
      const t = rq.timing();
      const r = { status: res.status(), range: rq.headers()["range"] || "-", ttfb: Math.round(t.responseStart - t.requestStart), sent: sentAt.get(rq) ?? Date.now(), cache: "-" };
      byReq.set(rq, r);
      reqs.push(r);
      res.allHeaders().then((h) => { r.cache = h["x-hermet-shared-renderer-cache"] || "-"; }).catch(() => {});
    });
    page.on("requestfailed", (rq) => {
      if (new URL(rq.url()).pathname !== src) return;
      const r = byReq.get(rq);
      if (r) r.aborted = rq.failure()?.errorText;
      else {
        // Failed before a response. The label also looks at byReq, so add it here too (otherwise it showed "pending"; fixed on 2026-11-20 after review)
        const f = { status: "failed", range: rq.headers()["range"] || "-", sent: sentAt.get(rq) ?? Date.now(), error: rq.failure()?.errorText };
        byReq.set(rq, f);
        reqs.push(f);
      }
    });
    const state = () => page.evaluate(() => { const a = window.__a; return { t: Math.round(a.currentTime * 10) / 10, paused: a.paused, error: a.error ? a.error.code : null, ready: a.readyState }; });
    // Play
    await page.evaluate((s) => { const a = new Audio(s); a.muted = true; window.__a = a; a.play().catch((e) => { window.__playErr = e.name; }); }, src);
    await page.waitForFunction(() => window.__a.currentTime >= 2, null, { timeout: 15000 }).catch(() => {});
    const playing = await state();
    check(`${kind}: plays`, playing.error === null && playing.t >= 2, playing);
    // Pause → wait → resume
    // Split by request time into during the pause and after resuming (4 seconds) (fixed on 2026-11-20 after review. Before, it went by response arrival order
    // and could not separate requests sent during the pause from those sent on resume)
    await page.evaluate(() => window.__a.pause());
    const pausedAt = await state();
    const pauseStart = Date.now();
    await page.waitForTimeout(PAUSE_SEC * 1000);
    const resumeAt = Date.now();
    await page.evaluate(() => window.__a.play());
    await page.waitForTimeout(4000);
    const resumed = await state();
    const resumeEnd = Date.now();
    const duringPause = started.filter((r) => r.at >= pauseStart && r.at < resumeAt);
    const afterResume = started.filter((r) => r.at >= resumeAt && r.at <= resumeEnd);
    const label = (r) => { const got = byReq.get(r.rq); return `${got ? got.status : "pending"} ${r.range} +${Math.round((r.at - pauseStart) / 1000)}s`; };
    check(`${kind}: after a ${PAUSE_SEC} s pause, resuming advances`, resumed.error === null && !resumed.paused && resumed.t >= pausedAt.t + 2, { pausedAt: pausedAt.t, resumed, duringPause: duringPause.map(label), afterResume: afterResume.map(label) });
    // Seeks: forward twice, backward once
    const seeks = [];
    for (const to of [300, 560, 5]) {
      // Check that the position right after seeked is within ±0.5 s of the target, and that it advanced 2.5 s later (fixed twice on 2026-11-20 after review.
      // Before, it only checked "at or past the target", so it passed both when stuck at the target and when it overshot)
      const { ms, at } = await page.evaluate((to) => new Promise((done) => {
        const a = window.__a, t0 = performance.now();
        const timer = setTimeout(() => done({ ms: -1, at: a.currentTime }), 15000);
        a.addEventListener("seeked", () => { clearTimeout(timer); done({ ms: Math.round(performance.now() - t0), at: a.currentTime }); }, { once: true });
        a.currentTime = to;
      }), to);
      await page.waitForTimeout(2500);
      const s = await state();
      seeks.push({ to, ms, at: Math.round(at * 10) / 10, t: s.t, paused: s.paused, error: s.error });
    }
    check(`${kind}: seeks (300, 560, 5 s) finish within ${SEEK_LIMIT_MS / 1000} s and advance at least 1 s within 2.5 s`, seeks.every((s) => s.ms >= 0 && s.ms <= SEEK_LIMIT_MS && s.error === null && !s.paused && Math.abs(s.at - s.to) <= 0.5 && s.t >= s.at + 1), { seeks });
    await page.evaluate(() => window.__a.pause());
    await page.waitForTimeout(500);
    check(`${kind}: every audio request is 200 or 206 (including streams the browser aborted on seek)`, reqs.length >= 1 && reqs.every((r) => r.status === 200 || r.status === 206), { requests: reqs.map((r) => `${r.status} ${r.range}${r.aborted ? " (aborted by browser)" : ""}${r.error ? " " + r.error : ""}`) });
    const ttfbs = reqs.filter((r) => typeof r.ttfb === "number" && r.ttfb >= 0).map((r) => r.ttfb);
    summary.push({ kind, requests: reqs.length, ranges: reqs.map((r) => r.range), cache: reqs.map((r) => r.cache), aborted: reqs.filter((r) => r.aborted).length, ttfbMedian: median(ttfbs), ttfb: ttfbs, seekMs: seeks.map((s) => s.ms), kvReads: kind === "member" ? reqs.length * 3 : 0, r2Reads: kind === "member" ? reqs.length : reqs.filter((r) => r.cache !== "HIT").length, duringPause: duringPause.length, afterResume: afterResume.length });
    await context.close();
  }
  await browser.close();
  console.log("\nSummary (TTFB and seeks in milliseconds)");
  for (const s of summary) console.log(JSON.stringify(s));
  console.log(`url: ${base}  browser: ${browserName}  pause: ${PAUSE_SEC}s`);
  process.exit(results.every(Boolean) ? 0 : 1);
})().catch((e) => { console.error(String(e.message || e).split("\n")[0]); process.exit(2); });
