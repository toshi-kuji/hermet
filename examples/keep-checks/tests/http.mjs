// Shared by local.mjs and deploys.mjs: requests with curl (as the other samples' tests; it follows the proxy settings of
// the machine), and the parts of an answer the checks read.
import { execFileSync } from "node:child_process";
import { workerData } from "node:worker_threads";

const stop = workerData?.stop || new Int32Array(new SharedArrayBuffer(4));

function checkStop() {
  if (Atomics.load(stop, 0)) throw new Error("Interrupted");
}

// Runs a command that must not be cut short, in its own process group: Ctrl+C in a terminal goes to every process of the
// runner's group, and Cloudflare could still finish an upload whose command was stopped, after the cleanup.
// `detached` works with execFileSync although Node.js documents it for spawn only; cleanup.mjs checks it
function runToEnd(command, args, options) {
  return execFileSync(command, args, { ...options, detached: true });
}

function request(base, path, method = "GET", key = "") {
  checkStop();
  const args = ["-q", "-sS", "--max-time", "30", "-i", "-H", "accept-encoding: identity", "-H", "sec-fetch-site: same-origin", "-X", method, base + path];
  if (method === "POST") args.push("-H", "content-type: application/json", "--data-binary", "@-");
  const out = execFileSync("curl", args, { encoding: "utf8", input: JSON.stringify(key) }).replace(/^HTTP\/[\d.]+ 200 Connection established\r\n(?:.*\r\n)*?\r\n/i, "");
  const split = out.indexOf("\r\n\r\n");
  const head = out.slice(0, split);
  const body = out.slice(split + 4);
  const header = (name) => (head.match(new RegExp(`^${name}: (.*)$`, "im")) || [])[1];
  // When the response was rendered: the page says it in #made, the text after "text "
  const made = (body.match(/id="made">(\d+)</) || body.match(/^text (\d+)$/m) || [])[1];
  // For a page with Server Islands: the placeholders in the shared HTML, the ones the Gate sent a fragment for, and
  // the build that ran the Island "who" (its fragment says it)
  const names = (pattern) => [...body.matchAll(pattern)].map((m) => m[1]).sort().join(",");
  const placeholders = names(/<p data-island="([^"]*)"/g);
  const filled = names(/<hermet-patch for="([^"]*)"/g);
  const who = (body.match(/id="who">([^<]*)</) || [])[1];
  return { status: Number(head.split(" ")[1]), cache: header("x-hermet-shared-renderer-cache"), made, body, placeholders, filled, who, colo: (header("cf-ray") || "").split("-").pop() };
}

let failed = 0;
function check(name, ok, detail = "") {
  if (!ok) failed++;
  console.log(`${ok ? "OK  " : "FAIL"} ${name}${detail ? ` | ${detail}` : ""}`);
}

const sleep = (ms) => Atomics.wait(stop, 0, 0, ms);

const failures = () => failed;

export { runToEnd, request, check, sleep, checkStop, failures };
