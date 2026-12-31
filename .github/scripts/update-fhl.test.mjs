// Tests the fhl updater offline against the pin locations in this checkout.
//   node --test .github/scripts/update-fhl.test.mjs   (from the root of the repository)
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { chmodSync, cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import * as fhl from "./update-fhl.mjs";

const downloads = (t, ...answers) => t.mock.method(fhl.outside, "download", async () => answers.shift());

test("only stable releases, in numeric order", (t) => {
  let answer = [
    ["v1.0.0", false, true], ["v2.0.0", true, false], ["v3.0.0-beta", false, false],
    ["v0.10.0", false, false], ["v0.9.9", false, false],
  ].map(([tag_name, draft, prerelease]) => JSON.stringify({ tag_name, draft, prerelease })).join("\n");
  t.mock.method(fhl.outside, "releases", () => answer);
  assert.equal(fhl.latest(), "v0.10.0");
  answer = "";
  assert.throws(() => fhl.latest(), /no stable fhl releases/);
});

// gh is a stand-in on PATH, so what is asked and what a failure does are the real call's
test("every page is asked for, and a failure of gh is one here", (t) => {
  const bin = mkdtempSync(path.join(tmpdir(), "fhl-gh-"));
  const before = process.env.PATH;
  t.after(() => {
    process.env.PATH = before;
    rmSync(bin, { recursive: true });
  });
  process.env.PATH = `${bin}:${before}`;
  const gh = (script) => {
    writeFileSync(path.join(bin, "gh"), `#!/bin/sh\n${script}\n`);
    chmodSync(path.join(bin, "gh"), 0o755);
  };
  gh('printf "%s\\n" "$@"');
  assert.deepEqual(fhl.outside.releases().trim().split("\n"),
    ["api", "--paginate", "repos/toshi-kuji/fasthighlight/releases", "--jq", ".[] | @json"]);
  gh("exit 1");
  assert.throws(() => fhl.latest(), { status: 1 });
});

test("the archive must match one named checksum", async (t) => {
  const digest = createHash("sha256").update("archive").digest("hex");
  const row = `${digest}  fhl_v0.9.0_linux_amd64.tar.gz\n`;
  downloads(t, Buffer.from(row), Buffer.from("archive"));
  assert.equal(await fhl.verify("v0.9.0"), digest);
  for (const [sums, message] of [
    [row, /checksum mismatch/], ["", /expected one checksum/], [row + row, /expected one checksum/],
    [row.replace("amd64", "arm64"), /expected one checksum/],
  ]) {
    t.mock.restoreAll();
    downloads(t, Buffer.from(sums), Buffer.from("bad"));
    await assert.rejects(fhl.verify("v0.9.0"), message);
  }
});

test("a download: the release's own address, and what is not a file of an expected size", async (t) => {
  let answer = () => new Response("archive");
  const fetch = t.mock.method(globalThis, "fetch", async () => answer());
  assert.equal((await fhl.outside.download("v0.9.0", "SHA256SUMS")).toString(), "archive");
  assert.equal(fetch.mock.calls[0].arguments[0], "https://github.com/toshi-kuji/fasthighlight/releases/download/v0.9.0/SHA256SUMS");
  for (const [next, message] of [
    [() => new Response("not here", { status: 404 }), /HTTP 404/],
    [() => new Response(""), /unexpected size/],
    [() => new Response(new Uint8Array(32 * 1024 * 1024 + 1)), /unexpected size/],
  ]) {
    answer = next;
    await assert.rejects(fhl.outside.download("v0.9.0", "SHA256SUMS"), message);
  }
});

test("the real pin and README are edited, and only for an upgrade", (t) => {
  const root = process.cwd();
  const old = fhl.pin();
  const next = `v${fhl.number(old)[0] + 1}.0.0`;
  const temp = mkdtempSync(path.join(tmpdir(), "fhl-"));
  t.after(() => {
    process.chdir(root);
    rmSync(temp, { recursive: true });
  });
  process.chdir(temp);
  for (const file of [fhl.ACTION, fhl.README]) cpSync(path.join(root, file), file);
  const hash = "a".repeat(64);
  for (const [tag, digest] of [[old, hash], ["v0.0.0", hash], [`${next}-beta`, hash], [next, "bad"]]) {
    assert.throws(() => fhl.apply(tag, digest), /expected a newer stable fhl release/);
  }
  fhl.apply(next, hash);
  assert.equal(fhl.pin(), next);
  const action = readFileSync(fhl.ACTION, "utf8");
  assert.ok(action.includes(`FHL_SHA256: ${hash}`));
  assert.ok(action.includes(`fhl_${next}_linux_amd64.tar.gz`));
  assert.ok(readFileSync(fhl.README, "utf8").includes(`fhl (${next})`));
});
