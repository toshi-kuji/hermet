// What the tests of this site share: hermet build, hermet dev, and the calls to the site's own APIs (src/lib.rs). HERMET
// names the hermet executable (default: hermet on PATH).
import { spawn, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { closeSync, existsSync, mkdtempSync, openSync, readFileSync, rmSync } from "node:fs";
import https from "node:https";
import { tmpdir } from "node:os";
import path from "node:path";
import { request, wait } from "../../../scripts/site-test.mjs";
import { Client, isClose } from "./ws.mjs";

export const HOST = "127.0.0.1:8805";
export const B = `http://${HOST}`;
export const SITE = path.join(import.meta.dirname, "..");
export const HERMET = process.env.HERMET ?? "hermet";
/** The most bytes of a message. */
export const LARGEST = 65536;

/** Runs hermet in the site's folder. `shape`: the code in another shape (WEBSOCKET_CHECKS; src/lib.rs has the words). */
export function hermet(args, shape) {
  const env = { ...process.env, WEBSOCKET_CHECKS: shape };
  if (!shape) delete env.WEBSOCKET_CHECKS;
  const { status, stdout, stderr, error } = spawnSync(HERMET, args, { cwd: SITE, env, encoding: "utf8", timeout: 1_800_000, maxBuffer: Infinity });
  if (error) throw error;
  return { status, said: stdout + stderr };
}

/** One hermet build of the mode. Returns what it said. */
export function build(mode, shape) {
  const { status, said } = hermet(["build", "--mode", mode], shape);
  if (status !== 0) throw new Error(`hermet build --mode ${mode} failed:\n${said.slice(-3000)}`);
  return said;
}

/** The folder of hermet dev's local storage for a mode. */
export const state = (mode) => path.join(SITE, ".hermet", "dev", mode, "state");

/**
 * One run of hermet dev on the build in place, for the time of `during`. `during` gets a function that returns the log
 * so far. `fresh: false`: on the local storage that is in place for the mode.
 */
export async function withDev(mode, during, { fresh = true, host = HOST } = {}) {
  const folder = mkdtempSync(path.join(tmpdir(), "hermet-dev-"));
  const file = path.join(folder, "log");
  const log = openSync(file, "w");
  const said = () => readFileSync(file, "utf8");
  const dev = spawn(HERMET, ["dev", "--no-build", "--no-watch", ...(fresh ? ["--fresh"] : []), "--mode", mode, "--port", host.split(":")[1]], { cwd: SITE, stdio: ["ignore", log, log] });
  closeSync(log);
  let failed;
  const exited = new Promise((resolve) => dev.on("exit", resolve).on("error", (error) => resolve((failed = error))));
  const running = () => !failed && dev.exitCode === null && dev.signalCode === null;
  const answers = async () => /^Ready/m.test(said()) && (await request(`http://${host}/classes`).catch(() => ({}))).status === 200;
  try {
    const until = Date.now() + 180_000;
    while (!(await answers())) {
      if (!running() || Date.now() > until) throw new Error(`hermet dev did not start: ${failed ?? ""}\n${said().slice(-3000)}`);
      await wait(500);
    }
    await during(said);
  } finally {
    Client.cutAll();
    if (running()) {
      dev.kill("SIGTERM");
      const stopped = await Promise.race([exited.then(() => true), new Promise((resolve) => setTimeout(resolve, 60_000, false).unref())]);
      if (!stopped) {
        dev.kill("SIGKILL");
        throw new Error("hermet dev did not stop within 60 seconds of SIGTERM");
      }
    }
    if (existsSync(folder)) rmSync(folder, { recursive: true });
  }
}

/** Reads the local session KV over hermet dev's own door for it. */
export function sessionKv(mode, at) {
  const admin = JSON.parse(readFileSync(path.join(SITE, ".hermet", "dev", mode, "admin.json"), "utf8"));
  return new Promise((resolve, reject) => {
    https.get({ host: "127.0.0.1", port: admin.port, path: `/kv/SESSIONS/${at}`, ca: admin.certificate, headers: { "x-hermet-dev-token": admin.token }, timeout: 5000 }, async (answer) => {
      const text = (await answer.toArray()).join("");
      if (answer.statusCode === 200) resolve(text);
      else reject(new Error(`session KV returned HTTP ${answer.statusCode}`));
    }).on("error", reject);
  });
}

/** The keys of the local session KV under a prefix, sorted. */
export async function keys(mode, prefix = "") {
  const names = [];
  let cursor;
  do {
    const page = JSON.parse(await sessionKv(mode, "?" + new URLSearchParams({ prefix, ...(cursor && { cursor }) })));
    names.push(...page.keys.map((key) => key.name));
    cursor = page.list_complete === false ? page.cursor : undefined;
  } while (cursor);
  return names.sort();
}

// --- Connections ------------------------------------------------------------------------------------------------------

export const connect = (at, options) => Client.connect(HOST, at, options);

/** Connects to a room of the route "rooms" and reads the greeting its callback sends. */
export async function enter(room, options) {
  const client = await connect(`/rooms/${encodeURIComponent(room)}/ws`, options);
  return [client, client.status === 101 ? await client.line() : undefined];
}
/** Connects to a room of the members' route with a session's cookie, and reads the greeting. */
export async function member(room, cookie, route = "members") {
  const client = await connect(`/${route}/${encodeURIComponent(room)}/ws`, { headers: [`Cookie: ${cookie}`] });
  return [client, client.status === 101 ? await client.line() : undefined];
}
/** Whether the next thing the client receives is a Close of this code, and what it was. */
export async function closedWith(client, code, wait) {
  const got = await client.read(wait);
  return [isClose(got, code), got];
}

// --- The site's APIs --------------------------------------------------------------------------------------------------

/** A POST of JSON from a page of the site: the status, the answer (its JSON, or the text), and the cookie it sets. */
export async function post(at, value, cookie) {
  const { status, body, headers } = await request(B + at, { body: JSON.stringify(value), headers: { origin: B, "content-type": "application/json", cookie } });
  let answer = body;
  try {
    answer = JSON.parse(body);
  } catch {}
  return { status, answer, cookie: headers["set-cookie"]?.[0].split(";")[0] };
}
const get = async (at, cookie) => JSON.parse((await request(B + at, { headers: { cookie } })).body);

/** Logs a user in. Returns the new session's cookie. */
export const login = async (user, more) => (await post("/login", { user, ...more })).cookie;
/** Who the site takes a cookie's visitor for: "guest", or the user and the member type. */
export const whoami = (cookie) => get("/whoami", cookie);
/** Which of Hermet's classes the site's code was compiled with. */
export const classes = () => get("/classes");
/** Deletes the stored session of a cookie and nothing else: the session KV no longer shows it. */
export const forget = (cookie) => post("/forget", {}, cookie);
/** Revokes a user's sessions. `with: true`: the call that answers the state of the closing. */
export const revoke = (user, more) => post("/revoke", { user, with: false, ...more });
/** Takes a user out of one room, under an operation ID. */
export const disconnect = (room, user, operation) => post("/disconnect", { room, user, operation });
/** A handler's send to a room. Returns what the send answered. */
export const notify = async (route, room, what) => (await post("/notify", { route, room, ...what })).answer;
/** Makes a room fail (hermet's feature test-faults). */
export const fault = (room, what) => post("/fault", { room, fault: what });
/** Makes the record of a user's connections fail. */
export const recordFault = (user, what) => post("/record-fault", { user, fault: what });
/** What the user's record did since this was last asked, and its size as stored now (tests/cost.mjs has the words). */
export const recordCounts = async (user) => JSON.parse((await post("/record-counts", { user })).answer);

/**
 * The record's counts, added up until it has answered `calls` calls (a room tells the record of a close after the
 * close) or `wait` milliseconds are over. The size is the last one read.
 */
export async function settle(user, calls, limit) {
  const until = Date.now() + limit;
  let total;
  for (;;) {
    const got = await recordCounts(user);
    total = Object.fromEntries(Object.entries(got).map(([key, n]) => [key, total && key !== "stored_bytes" ? total[key] + n : n]));
    if (total.calls >= calls || Date.now() > until) return total;
    await wait(200);
  }
}

/** A new operation ID: Hermet's own, or a UUIDv7 of a chosen time (Unix milliseconds). */
export async function operation(at) {
  if (at === undefined) return get("/operation");
  const hex = at.toString(16).padStart(12, "0") + "7" + randomBytes(2).toString("hex").slice(0, 3) + "8" + randomBytes(8).toString("hex").slice(0, 15);
  return hex.replace(/^(.{8})(.{4})(.{4})(.{4})(.{12})$/, "$1-$2-$3-$4-$5");
}

/** A session's cookie with one part made up: 0 the user tag, 1 the session ID, 4 the MAC. The site did not issue it. */
export function madeUp(cookie, part = 1) {
  const [name, value] = cookie.split("=");
  const parts = value.split(".");
  parts[part] = randomBytes(17).toString("base64url").slice(0, 22);
  return `${name}=${parts.join(".")}`;
}
/** A session's cookie without its key number, expiry and MAC, as versions before wrote it. */
export const withoutMac = (cookie) => cookie.split(".").slice(0, -2).join(".");
