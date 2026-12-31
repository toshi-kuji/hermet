// The counter's storage across runs of hermet dev (nothing reaches Cloudflare):
//   hermet build && node tests/kept.mjs
// It starts hermet dev itself, three times, on port 8803 (HERMET names the hermet executable; default: hermet on PATH).
//  1. --fresh: the number starts at 0; the form is sent twice
//  2. Started again without --fresh: the number is still 2 (the object's storage is on the disk, under .hermet/dev)
//  3. Started again with --fresh: the number is 0
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import path from "node:path";
import { test } from "node:test";
import { client, wait } from "../../../scripts/site-test.mjs";
import { shownIn } from "./shown.mjs";

const PORT = 8803;
const send = client(`http://127.0.0.1:${PORT}`);
const shown = async () => shownIn((await send("/")).body);
const add = async () => (await send("/", { form: {} })).status;

/** One run of hermet dev: started with the build in place, stopped when `use` ends. */
async function dev(options, use) {
  const child = spawn(process.env.HERMET ?? "hermet", ["dev", "--no-build", "--no-watch", "--port", String(PORT), ...options],
    { cwd: path.join(import.meta.dirname, ".."), stdio: ["ignore", "pipe", "pipe"] });
  const exited = once(child, "exit");
  let log = "";
  for (const output of [child.stdout, child.stderr]) output.on("data", (data) => (log += data));
  try {
    const end = Date.now() + 180_000;
    const ready = async () => /^Ready/m.test(log) && (await send("/").catch(() => null))?.status === 200;
    while (!(await ready())) {
      if (Date.now() > end || child.exitCode !== null) throw new Error("hermet dev did not start:\n" + log.slice(-3000));
      await wait(500);
    }
    await use();
  } finally {
    child.kill("SIGTERM");
    await exited;
  }
}

await dev(["--fresh"], async () => {
  await test("--fresh: the number starts at 0", async () => assert.equal(await shown(), 0));
  await test("the form twice: 303 each", async () => assert.deepEqual([await add(), await add()], [303, 303]));
  await test("the page shows 2", async () => assert.equal(await shown(), 2));
});
await dev([], async () => {
  await test("started again: the number is still 2", async () => assert.equal(await shown(), 2));
  await test("and goes on from there: 3", async () => assert.deepEqual([await add(), await shown()], [303, 3]));
});
await dev(["--fresh"], async () => {
  await test("started again with --fresh: the number is 0", async () => assert.equal(await shown(), 0));
});
