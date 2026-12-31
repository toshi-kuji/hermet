// Island timeout (App::island_timeout; plan 8.1). /checks/island-timeout has a fast Island and an Island that does not return for 20 seconds.
//  1. The fast one's content arrives first and is shown
//  2. Only the slow one becomes "Could not load." after the default 5 seconds (from when the Gate starts that Island)
//  3. The response body can be read to the end (</body></html>)
// The body stream is read with curl, with arrival times. The display is checked in a browser.
//
// With hermet dev --mode local-checks --port 8788 running in the site folder.
// Usage: node tests/island-timeout.mjs [http://127.0.0.1:8788]
//   curl reads without compression: hermet dev does not compress, and wrangler dev buffers the stream when it does (plan 8.5).
import { spawn } from "node:child_process";
import * as playwright from "../../../scripts/playwright.mjs";

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");
const url = base + "/checks/island-timeout";
const TIMEOUT_MS = 5000;

// Read the body and record when each fragment arrived (milliseconds since the request was sent)
function stream() {
  return new Promise((resolve, reject) => {
    const t0 = Date.now();
    const p = spawn("curl", ["-sS", "-N", "--max-time", "40", "-H", "accept-encoding: identity", url]);
    let body = "";
    const seen = {};
    // Let stdout decode the text, so a multi-byte character split across chunk boundaries is not broken
    p.stdout.setEncoding("utf8");
    p.stdout.on("data", (d) => {
      body += d;
      const now = Date.now() - t0;
      for (const [key, pat] of [["fast", '<hermet-patch for="check-fast"'], ["slow", '<hermet-patch for="check-slow"'], ["tail", "</body></html>"]]) {
        if (seen[key] === undefined && body.includes(pat)) seen[key] = now;
      }
    });
    p.on("error", reject);
    p.on("close", (code) => resolve({ code, body, seen, total: Date.now() - t0 }));
  });
}

(async () => {
  const s = await stream();
  const slowPatch = (s.body.match(/<hermet-patch for="check-slow"[^>]*>[\s\S]*?<\/hermet-patch>/) || [""])[0];
  const fastPatch = (s.body.match(/<hermet-patch for="check-fast"[^>]*>[\s\S]*?<\/hermet-patch>/) || [""])[0];
  // data-ms="start-end" (milliseconds since the request was received, measured in the Gate)
  const [st, en] = ((slowPatch.match(/data-ms="(\d+)-(\d+)"/) || []).slice(1)).map(Number);
  const waited = en - st;

  // Display: open in a browser and look at the moment the fast one is shown while the slow one is still a placeholder, and at the final display
  const browserName = process.env.HERMET_BROWSER || "chromium";
  const browserType = playwright[browserName];
  const local = base.startsWith("http://127.0.0.1");
  const proxy = !local && process.env.HTTPS_PROXY ? { server: process.env.HTTPS_PROXY } : undefined;
  const browser = await browserType.launch(proxy ? { proxy } : {});
  const context = await browser.newContext(proxy ? { ignoreHTTPSErrors: true } : {});
  if (local) await context.setExtraHTTPHeaders({ "accept-encoding": "identity" });
  const page = await context.newPage();
  const read = () => page.evaluate(() => ({
    fast: document.querySelector('[data-island="check-fast"]')?.textContent.trim(),
    slow: document.querySelector('[data-island="check-slow"]')?.textContent.trim(),
  }));
  const t0 = Date.now();
  await page.goto(url, { waitUntil: "commit" });
  await page.waitForFunction(() => document.querySelector('[data-island="check-fast"] [data-check="fast"]'), null, { timeout: 4000 }).catch(() => {});
  const early = { ...(await read()), at: Date.now() - t0 };
  await page.waitForLoadState("load", { timeout: 30000 });
  const done = { ...(await read()), at: Date.now() - t0 };
  await browser.close();

  console.log(`url: ${url}  browser: ${browserName}`);
  console.log(`Body: fast fragment ${s.seen.fast} ms / slow fragment ${s.seen.slow} ms / tail ${s.seen.tail} ms / done ${s.total} ms (curl exit code ${s.code})`);
  console.log(`Slow Island: ${st}–${en} ms in the Gate (waited ${waited} ms)`);
  console.log(`Display: at ${early.at} ms ${JSON.stringify(early)} / load complete at ${done.at} ms ${JSON.stringify(done)}`);
  const checks = [
    ["The fast Island's fragment arrives before the slow Island's fragment", s.seen.fast !== undefined && s.seen.slow !== undefined && s.seen.fast < s.seen.slow && fastPatch.includes('data-check="fast"')],
    ["The slow Island's fragment is \"Could not load.\" and the slow content is not shown", slowPatch.includes("Could not load.") && !slowPatch.includes('data-check="slow"')],
    [`The slow Island is cut off about ${TIMEOUT_MS / 1000} seconds after it starts (${TIMEOUT_MS}–${TIMEOUT_MS + 1000} ms in the Gate)`, waited >= TIMEOUT_MS && waited <= TIMEOUT_MS + 1000],
    ["The response body can be read to the end (</body></html>)", s.code === 0 && s.seen.tail !== undefined && s.body.trimEnd().endsWith("</body></html>")],
    ["Display: the fast one's content is shown while the slow one is still pending", early.fast === "The fast Island arrived." && early.slow === "Waiting for the slow Island…"],
    ["Display: once loading finishes, the slow one shows \"Could not load.\"", done.slow === "Could not load." && done.fast === "The fast Island arrived."],
  ];
  let ng = 0;
  for (const [label, ok] of checks) { if (!ok) ng++; console.log(`${ok ? "OK  " : "NG  "} ${label}`); }
  process.exit(ng ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
