// A secret name registered only in a webhook's .or() cannot be read from the site's code (Bindings) either (2026-11-21).
// Not run in production. The .or()-only value and the control variable are given only to the Worker for local tests (putting
// a public value into production's .or() would make it a valid signing key).
//  0. Setup check: a notice signed with the .or()-only value gets 200 at /webhooks/or-only (the value is in the Worker and is read via .or()).
//     Signing with a different value gets 400 (control)
//  1. /checks/webhook-secret: the .or()-only name cannot be read (or_only: false). An unregistered variable can be read (plain: true)
//
// Usage:
//   hermet build --mode local-checks
//   add DEMO_OR_ONLY=whsec_or_only_local and DEMO_PLAIN_VAR=plain to .dev.vars, then: hermet dev --mode local-checks --port 8789
//   (/webhooks/or-only is registered only with feature local-checks, which the build of mode local-checks in cloudflare.rs enables. curl uses --noproxy to connect directly to the local Worker)
//   node tests/webhook-or-only.cjs
const { execFileSync } = require("child_process");
const crypto = require("crypto");
const base = (process.argv[2] || "http://127.0.0.1:8789").replace(/\/$/, "");
const OR_ONLY_VALUE = process.env.OR_ONLY_VALUE || "whsec_or_only_local";
if (!/^http:\/\/(127\.0\.0\.1|localhost)(:\d+)?$/.test(base)) {
  console.error("Runs only against the Worker for local tests (http://127.0.0.1:…)");
  process.exit(2);
}

function curl(url, args = []) {
  const out = execFileSync("curl", ["-sS", "-i", "--noproxy", "*", "--max-time", "20", ...args, url], { encoding: "utf8" });
  const [head, ...rest] = out.split(/\r?\n\r?\n/);
  return { status: Number(head.split(/\r?\n/)[0].split(" ")[1]), body: rest.join("\n\n") };
}
const sign = (body, secret) => { const t = Math.floor(Date.now() / 1000); return `t=${t},v1=${crypto.createHmac("sha256", secret).update(`${t}.${body}`).digest("hex")}`; };
const hook = (secret) => { const body = JSON.stringify({ id: `evt_or_${Date.now()}` }); return curl(base + "/webhooks/or-only", ["-X", "POST", "-H", "content-type: application/json", "-H", `stripe-signature: ${sign(body, secret)}`, "--data-binary", body]).status; };

const results = [];
const check = (label, ok, detail) => { results.push(ok); console.log(`${ok ? "OK  " : "NG  "} ${label}${detail ? "  " + JSON.stringify(detail) : ""}`); };

const good = hook(OR_ONLY_VALUE), wrong = hook(OR_ONLY_VALUE + "x");
check("setup: signing with the .or()-only value gets 200 (the value is in the Worker and is read via .or()); a different value gets 400", good === 200 && wrong === 400, { good, wrong });
const r = curl(base + "/checks/webhook-secret", ["-H", "sec-fetch-site: same-origin"]);
let body = null;
try { body = JSON.parse(r.body); } catch {}
check("a name registered only in .or() cannot be read from Bindings (or_only: false); an unregistered variable can (plain: true)", r.status === 200 && body && body.or_only === false && body.plain === true, { status: r.status, body });
console.log(`url: ${base}`);
process.exit(results.every(Boolean) ? 0 : 1);
