// Exercises the updater against the real pin locations without using the network.
//   node --test .github/scripts/update-workerd.test.mjs   (from the root of the repository)
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, beforeEach, test } from "node:test";
import * as pins from "./update-workerd.mjs";

const root = process.cwd();
let temp, source, old, runtime, packages, next;

beforeEach(() => {
  temp = mkdtempSync(path.join(tmpdir(), "workerd-"));
  process.chdir(temp);
  for (const file of [pins.SOURCE, "README.md"]) cpSync(path.join(root, file), file);
  source = pins.read(pins.SOURCE);
  ({ wrangler: old, runtime, packages } = pins.current(source));
  next = `${pins.stable(old)[0] + 1}.0.0`;
});
afterEach(() => {
  process.chdir(root);
  rmSync(temp, { recursive: true });
});

const answers = (t, ...list) => t.mock.method(pins.outside, "get", () => list.shift());

test("no update", (t) => {
  const get = answers(t, JSON.stringify({ version: old }));
  assert.equal(pins.discover(source), null);
  assert.equal(get.mock.callCount(), 1);
});

test("versions that are not exact and stable", () => {
  for (const value of ["4.0.0-beta.1", "^1.20261216.1", "1.2.3\nextra", "1.2.3\n"]) {
    assert.throws(() => pins.stable(value), /exact stable version/);
  }
  for (const value of ["1.20260230.1", "1.2026.1", "1.20261301.0"]) {
    assert.throws(() => pins.versionLine(value), /Expected a date/);
  }
  assert.equal(pins.versionLine("1.20261216.1"), "workerd 2026-12-16");
});

test("an archive that is not what the registry signed", (t) => {
  const url = `${pins.REGISTRY}/@cloudflare/workerd-linux-64/-/workerd-linux-64-${runtime}.tgz`;
  const data = JSON.stringify({ dist: { tarball: url, integrity: pins.integrity(Buffer.from("archive")) } });
  answers(t, data, Buffer.from("changed"));
  assert.throws(() => pins.outside.checksum("linux-64", runtime), /integrity/);
});

// A .tgz of what `fill` puts into the folder package/bin
function archive(fill) {
  const folder = mkdtempSync(path.join(temp, "tgz-"));
  mkdirSync(path.join(folder, "package/bin"), { recursive: true });
  fill(path.join(folder, "package/bin"));
  return execFileSync("tar", ["-czf", "-", "-C", folder, "package"]);
}

test("the hashes are those of the archive and of the executable", (t) => {
  for (const [platform, suffix] of [["windows-64", ".exe"], ["linux-64", ""]]) {
    const tgz = archive((bin) => writeFileSync(path.join(bin, "workerd" + suffix), "exe"));
    const url = `${pins.REGISTRY}/@cloudflare/workerd-${platform}/-/workerd-${platform}-${runtime}.tgz`;
    const data = JSON.stringify({ dist: { tarball: url, integrity: pins.integrity(tgz) } });
    answers(t, data, tgz);
    assert.deepEqual(pins.outside.checksum(platform, runtime), [tgz, Buffer.from("exe")].map(pins.sha256));
    t.mock.restoreAll();
  }
});

test("an archive without the executable, or with a link or a folder in its place", () => {
  const read = (fill) => () => pins.fileInArchive(archive((bin) => fill(path.join(bin, "workerd"))), "package/bin/workerd");
  assert.throws(read(() => {}));
  assert.throws(read((file) => symlinkSync("/bin/sh", file)), /Expected one file/);
  assert.throws(read((file) => mkdirSync(file)), /Expected one file/);
});

test("an update, and a candidate without a platform", (t) => {
  const target = "1.20990101.1";
  const hashes = Object.fromEntries(Object.keys(packages).map((p) => [p, ["archive", "exe"].map((part) => pins.sha256(p + part))]));
  answers(t, JSON.stringify({ version: next, dependencies: { workerd: target } }));
  t.mock.method(pins.outside, "checksum", (platform) => hashes[platform]);
  const candidate = pins.discover(source);
  assert.throws(() => pins.apply({ ...candidate, hashes: {} }), /Invalid platform checksums/);
  const halves = Object.fromEntries(Object.entries(hashes).map(([p, pair]) => [p, pair.slice(0, 1)]));
  assert.throws(() => pins.apply({ ...candidate, hashes: halves }), /Invalid platform checksums/);
  assert.equal(pins.read(pins.SOURCE), source);
  pins.apply(candidate);
  const result = pins.read(pins.SOURCE);
  assert.deepEqual(pins.current(result), { wrangler: next, runtime: target, packages: hashes });
  assert.ok(result.includes("workerd 2099-01-01"));
  assert.ok(result.includes(`workerd-linux-64-${target}.tgz`));
  assert.ok(pins.read("README.md").includes(`(${target}, the one Wrangler ${next} ships)`));
});

test("a new Wrangler with the same runtime", () => {
  const expected = pins.read("README.md").replaceAll(`the one Wrangler ${old} ships`, `the one Wrangler ${next} ships`);
  pins.apply({ wrangler: next, workerd: runtime, hashes: packages });
  assert.equal(pins.read("README.md"), expected);
  assert.deepEqual(pins.current(pins.read(pins.SOURCE)), { wrangler: next, runtime, packages });
});
