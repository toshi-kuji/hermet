// Verifies live HTTP responses from the deployed Hermet website.
//   node smoke-website.mjs [--origin https://hermet.build] [--timeout-ms 10000] [--retries 5] [--backoff-ms 1000]
// Needs only Node.js (22 or later).
import { setTimeout as delay } from "node:timers/promises";
import { parseArgs } from "node:util";

const DEFAULT_ORIGIN = "https://hermet.build";
const DEFAULT_TIMEOUT_MS = 10_000;
const DEFAULT_RETRIES = 5;
const DEFAULT_BACKOFF_MS = 1_000;
const MAX_BACKOFF_MS = 30_000;

const CHECKS = [
  {
    path: "/",
    contentType: /^text\/html(?:\s*;|$)/i,
    expectedContentType: "text/html",
    markers: ['<html lang="en"', 'rel="canonical" href="https://hermet.build/"'],
  },
  {
    path: "/guide",
    contentType: /^text\/html(?:\s*;|$)/i,
    expectedContentType: "text/html",
    markers: ['<html lang="en"', 'rel="canonical" href="https://hermet.build/guide"'],
  },
  {
    path: "/ja",
    contentType: /^text\/html(?:\s*;|$)/i,
    expectedContentType: "text/html",
    markers: ['<html lang="ja"', 'rel="canonical" href="https://hermet.build/ja"'],
  },
  {
    path: "/book/",
    contentType: /^text\/html(?:\s*;|$)/i,
    expectedContentType: "text/html",
    markers: ['<html lang="en"', 'rel="canonical" href="https://hermet.build/book/"'],
  },
  {
    path: "/llms.txt",
    contentType: /^text\/plain\s*;\s*charset=utf-8(?:\s*;|$)/i,
    expectedContentType: "text/plain; charset=utf-8",
    markers: ["# Hermet", "https://hermet.build/llms-full.txt"],
  },
  {
    path: "/sitemap.xml",
    contentType: /^(?:application|text)\/xml(?:\s*;|$)/i,
    expectedContentType: "application/xml or text/xml",
    markers: [
      '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">',
      "<loc>https://hermet.build/</loc>",
    ],
  },
];

function refuse(message) {
  console.error(message);
  process.exit(1);
}

function parseIntOption(name, raw, min) {
  if (!/^\d+$/.test(raw)) refuse(`Invalid ${name}: ${JSON.stringify(raw)}`);
  const value = Number.parseInt(raw, 10);
  if (!Number.isSafeInteger(value) || value < min) {
    refuse(`Invalid ${name}: ${JSON.stringify(raw)} (expected integer >= ${min})`);
  }
  return value;
}

function parseOrigin(raw) {
  let parsed;
  try {
    parsed = new URL(raw);
  } catch {
    refuse(`Invalid --origin URL: ${JSON.stringify(raw)}`);
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    refuse(`Unsupported --origin protocol: ${parsed.protocol}`);
  }
  if (parsed.pathname !== "/" || parsed.search || parsed.hash) {
    refuse(`--origin must not include a path, query, or fragment: ${JSON.stringify(raw)}`);
  }
  return parsed.origin;
}

function isTransientStatus(status) {
  return status === 429 || (status >= 500 && status <= 599);
}

function formatError(err) {
  if (err?.name === "TimeoutError") return "request timed out";
  if (err?.cause?.message) return `${err.message} (${err.cause.message})`;
  return err?.message ?? String(err);
}

async function checkOnce(origin, check, timeoutMs) {
  const url = new URL(check.path, origin).toString();
  let response;
  try {
    response = await fetch(url, {
      method: "GET",
      redirect: "manual",
      signal: AbortSignal.timeout(timeoutMs),
      headers: { "user-agent": "hermet-website-smoke-check" },
    });
  } catch (err) {
    return { ok: false, retryable: true, reason: formatError(err) };
  }

  if (response.status !== 200) {
    const location = response.headers.get("location");
    await response.body?.cancel();
    const detail = location ? ` (location: ${location})` : "";
    return {
      ok: false,
      retryable: isTransientStatus(response.status),
      reason: `HTTP ${response.status}${detail}`,
    };
  }

  const contentType = response.headers.get("content-type") ?? "";
  if (!check.contentType.test(contentType)) {
    await response.body?.cancel();
    return {
      ok: false,
      retryable: false,
      reason: `unexpected Content-Type ${JSON.stringify(contentType || "(missing)")} (expected ${check.expectedContentType})`,
    };
  }

  let body;
  try {
    body = await response.text();
  } catch (err) {
    return { ok: false, retryable: true, reason: formatError(err) };
  }

  for (const marker of check.markers) {
    if (!body.includes(marker)) {
      return {
        ok: false,
        retryable: false,
        reason: `missing expected body marker ${JSON.stringify(marker)}`,
      };
    }
  }

  return { ok: true, status: response.status, contentType };
}

async function checkRoute(origin, check, { timeoutMs, retries, backoffMs }) {
  const maxAttempts = retries + 1;
  let lastResult;
  for (let attempt = 1; attempt <= maxAttempts; attempt++) {
    lastResult = await checkOnce(origin, check, timeoutMs);
    if (lastResult.ok) {
      return { ...lastResult, attempts: attempt };
    }
    if (!lastResult.retryable || attempt === maxAttempts) {
      return { ...lastResult, attempts: attempt };
    }
    const waitMs = Math.min(backoffMs * 2 ** (attempt - 1), MAX_BACKOFF_MS);
    if (waitMs > 0) await delay(waitMs);
  }
  return { ...lastResult, attempts: maxAttempts };
}

async function main() {
  let parsed;
  try {
    parsed = parseArgs({
      allowPositionals: false,
      options: {
        origin: { type: "string", default: DEFAULT_ORIGIN },
        "timeout-ms": { type: "string", default: String(DEFAULT_TIMEOUT_MS) },
        retries: { type: "string", default: String(DEFAULT_RETRIES) },
        "backoff-ms": { type: "string", default: String(DEFAULT_BACKOFF_MS) },
      },
    });
  } catch (err) {
    refuse(`usage: smoke-website.mjs [--origin URL] [--timeout-ms N] [--retries N] [--backoff-ms N]\n${err.message}`);
  }

  const origin = parseOrigin(parsed.values.origin);
  const timeoutMs = parseIntOption("--timeout-ms", parsed.values["timeout-ms"], 1);
  const retries = parseIntOption("--retries", parsed.values.retries, 0);
  const backoffMs = parseIntOption("--backoff-ms", parsed.values["backoff-ms"], 0);

  let failures = 0;
  for (const check of CHECKS) {
    const result = await checkRoute(origin, check, { timeoutMs, retries, backoffMs });
    const tries = result.attempts === 1 ? "1 attempt" : `${result.attempts} attempts`;
    if (result.ok) {
      console.log(`OK   ${check.path} (${result.status}, ${result.contentType}, ${tries})`);
    } else {
      failures++;
      console.error(`FAIL ${check.path} (${result.reason}, ${tries})`);
    }
  }

  if (failures > 0) {
    console.error(`Smoke check failed for ${origin}: ${failures}/${CHECKS.length} route(s) failed.`);
    process.exit(1);
  }
  console.log(`Smoke check passed for ${origin}: ${CHECKS.length}/${CHECKS.length} routes verified.`);
}

await main();
