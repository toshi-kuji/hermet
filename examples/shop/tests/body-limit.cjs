// Does the body limit for forms and APIs (64 KiB; plan chapter 12) also apply to requests without Content-Length (chunked)?
// The Gate counts while reading the body and stops with 413 as soon as the limit is exceeded (it does not load everything into memory before measuring).
//
// Usage: node tests/body-limit.cjs [http://127.0.0.1:8788]
const { execFileSync } = require("child_process");
const fs = require("fs");
const os = require("os");
const path = require("path");

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");
const big = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "hermet-")), "big.txt");
fs.writeFileSync(big, "name=" + "a".repeat(100_000));

// There are two ways to send without a length: HTTP/1.1 chunked, and HTTP/2 without Content-Length (HTTP/2 has no chunked)
const status = (body, mode, target = "/login") =>
  Number(execFileSync("curl", ["-sS", "-o", "/dev/null", "-w", "%{http_code}", "-X", "POST", base + target,
    "-H", "content-type: application/x-www-form-urlencoded", "-H", "sec-fetch-site: same-origin",
    ...(mode === "chunked" ? ["--http1.1", "-H", "Transfer-Encoding: chunked"] : []),
    ...(mode === "nolength" ? ["-H", "Content-Length:"] : []),
    "--data-binary", body], { encoding: "utf8" }).trim().slice(-3));

const checks = [
  ["A body over 64 KiB with Content-Length is 413", status(`@${big}`, "length") === 413],
  ["A body over 64 KiB with HTTP/1.1 chunked is also 413", status(`@${big}`, "chunked") === 413],
  // Over HTTP/1.1 (local), a body with neither a length nor chunked has no known end, so this is checked only over https, where HTTP/2 is available
  ...(base.startsWith("https://") ? [["A body over 64 KiB over HTTP/2 without Content-Length is also 413", status(`@${big}`, "nolength") === 413]] : []),
  ["A body under the limit with HTTP/1.1 chunked passes (logs in with 303)", status("name=limit-test", "chunked") === 303],
  ...(base.startsWith("https://") ? [["A body under the limit over HTTP/2 without Content-Length passes (303)", status("name=limit-test", "nolength") === 303]] : []),
  ["A form with an empty body (logout) also passes (303)", status("", "length", "/logout") === 303],
];
let ok = true;
for (const [name, pass] of checks) { console.log(`${pass ? "OK  " : "NG  "} ${name}`); ok &&= pass; }
console.log(`url: ${base}`);
process.exit(ok ? 0 : 1);
