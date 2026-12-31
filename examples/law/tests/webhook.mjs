// Webhook (Webhook::at, Verify::stripe; plan 12.1, D33): POST /webhooks/demo (a signal that this subscription changed)
// The example re-fetches the current state from the sender (the fake payment provider: set per subscription with POST /webhooks/provider),
// processes one event at a time per subscription, and writes state per subscription. Entitlements (GET /api/plan) are decided at read time from the user's active subscriptions.
//  0. The SQL in the README's Webhook example parses in SQLite (no syntax errors)
//  1. A correct signature gets 200 (no body, no-store). paid with an active subscription. A second delivery of the same event gets 200 and does nothing
//  2. 400 (no reason given) when the signature differs by one character, the body was altered, another secret was used, the timestamp is more than 5 minutes old or ahead, or the header is missing or broken
//  3. Requests from a browser (with Sec-Fetch-Site) get 403 even with a correct signature. Origin alone passes
//  4. 413 for a body over 1 MiB. GET is 405 (Allow: POST). 400 for unreadable JSON, an unknown status, or an unknown subscription
//  5. 500 for an entry point whose secret is not set, and for one with no first secret and only the .or secret
//  6. Interleaving: while A waits right after fetching the current state (active), cancel and send B: B gets 429.
//     When A finishes it is paid; resending B gets 200 and free (the cancellation is what remains)
//  7. Expiry: while A waits past the lock expiry (5 seconds), B takes the lock and writes the cancellation. A has lost its token and gets 429 without writing anything
//  8. Resubscription: cancel subscription 1 and activate subscription 2. Even if the notice for 2 arrives first and the cancellation of 1 arrives later, it stays paid
//  9. For comparison: the version without one-at-a-time (/webhooks/check-unlocked) keeps a stale paid after the interleaving in 6.
//     The one-row-per-user version (/webhooks/check-per-user) goes back to free after the resubscription in 8 (both reproduce the hole)
//
// Usage: WEBHOOK_SECRET=… node tests/webhook.mjs [http://127.0.0.1:8789]
//   Locally, DEMO_WEBHOOK_SECRET=whsec_local_test from .dev.vars (the default). In production, pass the value set with hermet secret put as WEBHOOK_SECRET
import { execFileSync, execFile } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
const base = (process.argv[2] || "http://127.0.0.1:8789").replace(/\/$/, "");
const SECRET = process.env.WEBHOOK_SECRET || "whsec_local_test";
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "webhook-test-"));
let n = 0;

function parse(h, o) {
  const blocks = fs.readFileSync(h, "latin1").split(/\r?\n\r?\n/).filter((x) => /^HTTP\/\S+ \d/.test(x) && !/Connection established/i.test(x) && !/^HTTP\/\S+ 100/.test(x));
  const lines = (blocks.pop() || "").split(/\r?\n/);
  const headers = {};
  for (const l of lines.slice(1)) { const i = l.indexOf(":"); if (i > 0) headers[l.slice(0, i).trim().toLowerCase()] = l.slice(i + 1).trim(); }
  return { status: Number(lines[0].split(" ")[1]), headers, body: fs.existsSync(o) ? fs.readFileSync(o, "utf8") : "" };
}
function args(url, extra, body) {
  const k = n++;
  const h = path.join(tmp, `h${k}`), o = path.join(tmp, `o${k}`), b = path.join(tmp, `b${k}`);
  if (body !== undefined) fs.writeFileSync(b, body);
  return { h, o, list: ["-sS", "--max-time", "40", "-D", h, "-o", o, ...(body !== undefined ? ["--data-binary", "@" + b] : []), ...extra, url] };
}
function curl(url, extra = [], body) { const a = args(url, extra, body); execFileSync("curl", a.list); return parse(a.h, a.o); }
function curlAsync(url, extra = [], body) { const a = args(url, extra, body); return new Promise((ok, no) => execFile("curl", a.list, (e) => (e ? no(e) : ok(parse(a.h, a.o))))); }
const sign = (body, t = Math.floor(Date.now() / 1000), secret = SECRET) => `t=${t},v1=${crypto.createHmac("sha256", secret).update(`${t}.${body}`).digest("hex")}`;
const hookArgs = (sig, extra = []) => ["-X", "POST", "-H", "content-type: application/json", "-H", "expect:", ...(sig ? ["-H", `stripe-signature: ${sig}`] : []), ...extra];
const send = (body, sig, extra = [], p = "/webhooks/demo") => curl(base + p, hookArgs(sig, extra), body);
const sendAsync = (body, p = "/webhooks/demo") => curlAsync(base + p, hookArgs(sign(body)), body);
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

(async () => {
  const results = [];
  const check = (label, ok, detail) => { results.push(ok); console.log(`${ok ? "OK  " : "NG  "} ${label}${detail ? "  " + JSON.stringify(detail) : ""}`); };
  const run = Date.now().toString(36);
  const so = ["-H", "sec-fetch-site: same-origin"];
  const signIn = (name) => (curl(base + "/login", [...so, "-X", "POST", "-H", "content-type: application/x-www-form-urlencoded"], `name=${name}&next=%2Flaws`).headers["set-cookie"] || "").split(";")[0];
  const planOf = (cookie, view = "") => JSON.parse(curl(base + "/api/plan" + (view ? `?view=${view}` : ""), [...so, "-H", `cookie: ${cookie}`]).body).plan;
  const provider = (subscription, user, status) => { const b = JSON.stringify({ subscription, user, status }); return send(b, sign(b), [], "/webhooks/provider").status; };
  const ev = (k, subscription, delay_ms = 0) => JSON.stringify({ id: `evt_${run}_${k}`, subscription, ...(delay_ms ? { delay_ms } : {}) });

  // 0: does the SQL in the README example parse in SQLite (prepare only, no execution)
  {
    const db = new DatabaseSync(":memory:");
    db.exec(fs.readFileSync(path.join(import.meta.dirname, "../db/migrations/DB/0002_users.sql"), "utf8"));
    const readme = fs.readFileSync(path.join(import.meta.dirname, "../../../README.md"), "utf8");
    const part = readme.slice(readme.indexOf("### Webhook"), readme.indexOf("### Middleware"));
    const held = (part.match(/let held = "([^"]+)"/) || [])[1];
    const sqls = [...part.matchAll(/prepare\((?:format!\()?"((?:[^"\\]|\\[\s\S])*)"/g)].map((m) => m[1].replace(/\\\n\s*/g, "").replace("{held}", held));
    sqls.push(...[...part.matchAll(/```sql\n([\s\S]*?)```/g)].map((m) => m[1].trim()));
    const bad = [];
    for (const q of sqls) { try { db.prepare(q); } catch (e) { bad.push(`${e.message}: ${q.slice(0, 60)}`); } }
    check(`the README example SQL (${sqls.length} statements) parses in SQLite`, held && sqls.length >= 6 && bad.length === 0, { bad });
  }

  const user = `hook-${run}`;
  const sub = `sub_${run}_1`;
  const cookie = signIn(user);
  const plan = () => planOf(cookie);
  check("free at first", plan() === "free");
  // 1
  check("activate the subscription at the fake payment provider (signed entry point)", provider(sub, user, "active") === 200);
  const e1 = ev(1, sub);
  const r1 = send(e1, sign(e1));
  check("a correct signature gets 200, no body, no-store. paid with an active subscription", r1.status === 200 && r1.body === "" && r1.headers["cache-control"] === "no-store" && plan() === "paid", { status: r1.status });
  provider(sub, user, "canceled");
  check("a second delivery of the same event gets 200 and does nothing (stays paid even though the provider says canceled)", send(e1, sign(e1)).status === 200 && plan() === "paid");
  // 2
  const now = Math.floor(Date.now() / 1000);
  const e2 = ev(2, sub);
  const good = sign(e2);
  const flip = good.slice(0, -1) + (good.endsWith("0") ? "1" : "0");
  for (const [label, body, sig] of [
    ["signature differs by one character", e2, flip],
    ["body was altered", e2.replace(`"subscription"`, `"subscription" `), good],
    ["signed with another secret", e2, sign(e2, now, "whsec_wrong")],
    ["timestamp more than 5 minutes old (signature correct)", e2, sign(e2, now - 400)],
    ["timestamp more than 5 minutes ahead (signature correct)", e2, sign(e2, now + 400)],
    ["no signature header", e2, null],
    ["broken signature header", e2, "garbage"],
  ]) {
    const r = send(body, sig);
    check(`${label} → 400, no reason given`, r.status === 400 && r.body === "Bad Request", { status: r.status });
  }
  check("rejected events do not change the entitlement (stays paid)", plan() === "paid");
  // 3
  const rb = send(e2, sign(e2), ["-H", "sec-fetch-site: cross-site"]);
  const rb2 = send(e2, sign(e2), ["-H", "sec-fetch-site: same-origin"]);
  check("with Sec-Fetch-Site, 403 even with a correct signature (both cross-site and same-origin)", rb.status === 403 && rb2.status === 403 && plan() === "paid", { a: rb.status, b: rb2.status });
  const ro = send(e2, sign(e2), ["-H", "origin: https://relay.example"]);
  check("with Origin alone, a correct signature passes (200; free from the current state, canceled)", ro.status === 200 && plan() === "free", { status: ro.status });
  // 4
  const big = JSON.stringify({ id: `evt_${run}_big`, subscription: sub, pad: "x".repeat(1024 * 1024) });
  check("413 for a body over 1 MiB", send(big, sign(big)).status === 413);
  const rget = curl(base + "/webhooks/demo");
  check("GET is 405 (Allow: POST)", rget.status === 405 && rget.headers["allow"] === "POST", { status: rget.status });
  check("unreadable JSON is 400 (signature correct)", send("not json", sign("not json")).status === 400);
  const badStatus = JSON.stringify({ subscription: sub, user, status: "admin" });
  check("an unknown status for the fake payment provider is 400", send(badStatus, sign(badStatus), [], "/webhooks/provider").status === 400);
  const unknown = ev("unknown", `sub_${run}_none`);
  check("a notice for an unknown subscription is 400 (no lock left behind)", send(unknown, sign(unknown)).status === 400);
  // 5
  const e5 = ev(5, sub);
  check("an entry point whose secret is not set is 500", send(e5, sign(e5), [], "/webhooks/unset").status === 500);
  check("an entry point with no first secret and only the .or secret is 500 too", send(e5, sign(e5), [], "/webhooks/first-unset").status === 500);

  // 6: interleaving
  provider(sub, user, "active");
  const a6 = ev("6a", sub, 3000), b6 = ev("6b", sub);
  const pa6 = sendAsync(a6);
  await wait(1000);
  provider(sub, user, "canceled");
  const rb6 = send(b6, sign(b6));
  check("interleaving: B (after the cancellation), arriving while A is in progress, gets 429 (waits for a retry)", rb6.status === 429, { status: rb6.status });
  const ra6 = await pa6;
  check("A gets 200; the active state A fetched is written, and it is paid", ra6.status === 200 && plan() === "paid", { status: ra6.status, plan: plan() });
  const rb6b = send(b6, sign(b6));
  check("resending B gets 200 and the current canceled state, so free (the cancellation is what remains)", rb6b.status === 200 && plan() === "free", { status: rb6b.status, plan: plan() });

  // 7: expiry
  provider(sub, user, "active");
  const a7 = ev("7a", sub, 7000), b7 = ev("7b", sub);
  const pa7 = sendAsync(a7);
  await wait(5800);
  provider(sub, user, "canceled");
  const rb7 = send(b7, sign(b7));
  check("expiry: B, after the lock expiry (5 seconds), takes the lock again and gets 200, free", rb7.status === 200 && plan() === "free", { status: rb7.status, plan: plan() });
  const ra7 = await pa7;
  check("A, having lost its token, gets 429 without writing anything (stays free)", ra7.status === 429 && plan() === "free", { status: ra7.status, plan: plan() });
  check("resending A gets 200 and it stays free", send(a7, sign(a7)).status === 200 && plan() === "free");

  // 8: resubscription (cancel subscription 1, activate subscription 2; the notice for 2 first, the cancellation of 1 later)
  const user3 = `hook3-${run}`, cookie3 = signIn(user3);
  const s3a = `sub_${run}_3a`, s3b = `sub_${run}_3b`;
  provider(s3a, user3, "active");
  const e8a = ev("8a", s3a);
  send(e8a, sign(e8a));
  provider(s3a, user3, "canceled");
  provider(s3b, user3, "active");
  const e8b = ev("8b", s3b), e8c = ev("8c", s3a);
  const r8b = send(e8b, sign(e8b));
  const r8c = send(e8c, sign(e8c));
  check("resubscription: stays paid even when the old subscription's cancellation arrives late, after the new subscription's notice", r8b.status === 200 && r8c.status === 200 && planOf(cookie3) === "paid", { b: r8b.status, c: r8c.status, plan: planOf(cookie3) });

  // 9: for comparison
  const user2 = `hook2-${run}`, cookie2 = signIn(user2), s2 = `sub_${run}_2`;
  provider(s2, user2, "active");
  const a9 = ev("9a", s2, 3000), b9 = ev("9b", s2);
  const pa9 = sendAsync(a9, "/webhooks/check-unlocked");
  await wait(1000);
  provider(s2, user2, "canceled");
  const rb9 = send(b9, sign(b9), [], "/webhooks/check-unlocked");
  const ra9 = await pa9;
  check("for comparison: without one-at-a-time, both B and A get 200 and a stale active (paid) remains (reproduces the hole)", rb9.status === 200 && ra9.status === 200 && planOf(cookie2) === "paid", { b: rb9.status, a: ra9.status, plan: planOf(cookie2) });
  const user4 = `hook4-${run}`, cookie4 = signIn(user4);
  const s4a = `sub_${run}_4a`, s4b = `sub_${run}_4b`;
  provider(s4a, user4, "active");
  const e9c = ev("9c", s4a);
  send(e9c, sign(e9c), [], "/webhooks/check-per-user");
  provider(s4a, user4, "canceled");
  provider(s4b, user4, "active");
  const e9d = ev("9d", s4b), e9e = ev("9e", s4a);
  send(e9d, sign(e9d), [], "/webhooks/check-per-user");
  send(e9e, sign(e9e), [], "/webhooks/check-per-user");
  check("for comparison: with one row per user, a cancellation of the old subscription arriving after the resubscription goes back to free (reproduces the hole)", planOf(cookie4, "per-user") === "free", { plan: planOf(cookie4, "per-user") });

  console.log(`url: ${base}`);
  process.exit(results.every(Boolean) ? 0 : 1);
})().catch((e) => { console.error(String(e.message || e).split("\n")[0]); process.exit(2); });
