// Resolves Wrangler's runtime and prepares a reproducible update without running npm code.
//   node update-workerd.mjs discover | apply   (from the root of the repository; the test is update-workerd.test.mjs)
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { isDeepStrictEqual } from "node:util";

export const SOURCE = "crates/hermet-cli/src/workerd.rs";
export const REGISTRY = "https://registry.npmjs.org";
const README = "README.md";
// The strings of a row can be on one line or on a line each
const PACKAGE = /"((?:linux|darwin|windows)-(?:64|arm64))"(,\s*)"([0-9a-f]{64})"(,\s*)"([0-9a-f]{64})"/g;

export const read = (file) => readFileSync(file, "utf8");
export const sha256 = (data) => createHash("sha256").update(data).digest("hex");
export const integrity = (data) => "sha512-" + createHash("sha512").update(data).digest("base64");

// What reaches the network. The tests put their own functions here
export const outside = {
  get: (url) => execFileSync("curl", ["-fsS", "--retry", "3", "--max-time", "120", url], { maxBuffer: Infinity, stdio: ["ignore", "pipe", "inherit"] }),
  checksum,
};

export function stable(version) {
  if (!/^[0-9]+\.[0-9]+\.[0-9]+$/.test(version)) throw new Error(`Expected an exact stable version, got ${JSON.stringify(version)}`);
  return version.split(".").map(Number);
}

// Above 0 when `a` is the newer of two versions
export function compare(a, b) {
  const [left, right] = [stable(a), stable(b)];
  return left[0] - right[0] || left[1] - right[1] || left[2] - right[2];
}

export function versionLine(version) {
  stable(version);
  const parts = /^(\d{4})(\d\d)(\d\d)$/.exec(version.split(".")[1]);
  const date = parts?.slice(1).join("-");
  // A day that does not exist (2026-02-30) is another day once it is read, or none
  const read = new Date(`${date}T00:00:00Z`);
  if (Number.isNaN(read.getTime()) || read.toISOString().slice(0, 10) !== date) throw new Error(`Expected a date in workerd ${version}`);
  return `workerd ${date}`;
}

export function current(source) {
  const wrangler = source.match(/workerd version shipped with Wrangler ([0-9.]+)\./)[1];
  const runtime = source.match(/const VERSION: &str = "([0-9.]+)"/)[1];
  const packages = Object.fromEntries([...source.matchAll(PACKAGE)].map((row) => [row[1], [row[3], row[5]]]));
  if (Object.keys(packages).length !== Number(source.match(/; (\d+)\] = \[/)[1])) throw new Error("Unrecognized platform table");
  return { wrangler, runtime, packages };
}

// The bytes of the one regular file of that name in a .tgz (with the system's tar)
export function fileInArchive(archive, member) {
  const tar = (options) => execFileSync("tar", [options, "-", member], { input: archive, maxBuffer: Infinity, stdio: ["pipe", "pipe", "inherit"] });
  const entries = tar("-tzvf").toString().split("\n").filter(Boolean);
  if (entries.length !== 1 || !entries[0].startsWith("-")) throw new Error(`Expected one file ${member} in the archive`);
  return tar("-xzOf");
}

function checksum(platform, version) {
  const name = `@cloudflare/workerd-${platform}`;
  const metadata = JSON.parse(outside.get(`${REGISTRY}/${name}/${version}`));
  const url = `${REGISTRY}/${name}/-/workerd-${platform}-${version}.tgz`;
  if (metadata.dist.tarball !== url) throw new Error(`Unexpected package URL for ${name}`);
  const archive = outside.get(url);
  if (integrity(archive) !== metadata.dist.integrity) throw new Error(`Bad registry integrity for ${name}`);
  return [sha256(archive), sha256(fileInArchive(archive, "package/bin/workerd" + (platform === "windows-64" ? ".exe" : "")))];
}

export function discover(source) {
  const { wrangler: old, runtime, packages } = current(source);
  const latest = JSON.parse(outside.get(`${REGISTRY}/wrangler/latest`));
  if (compare(latest.version, old) <= 0) return null;
  const target = latest.dependencies.workerd;
  if (compare(target, runtime) < 0) throw new Error("Wrangler would downgrade workerd");
  versionLine(target);
  const hashes = Object.fromEntries(Object.keys(packages).map((platform) => [platform, outside.checksum(platform, target)]));
  if (target === runtime && !isDeepStrictEqual(hashes, packages)) throw new Error("An already pinned tarball changed");
  return { wrangler: latest.version, workerd: target, hashes };
}

export function apply(candidate) {
  let source = read(SOURCE);
  const { wrangler: old, runtime, packages } = current(source);
  const { wrangler: version, workerd: target, hashes } = candidate;
  if (compare(version, old) <= 0 || compare(target, runtime) < 0) throw new Error("Stale candidate");
  const isPair = (pair) => Array.isArray(pair) && pair.length === 2 && pair.every((hash) => typeof hash === "string" && /^[a-f0-9]{64}$/.test(hash));
  if (!isDeepStrictEqual(Object.keys(hashes).sort(), Object.keys(packages).sort()) || !Object.values(hashes).every(isPair)) {
    throw new Error("Invalid platform checksums");
  }
  source = source.replaceAll(`workerd version shipped with Wrangler ${old}.`, `workerd version shipped with Wrangler ${version}.`);
  source = source.replaceAll(runtime, target).replaceAll(versionLine(runtime), versionLine(target));
  source = source.replace(PACKAGE, (_, platform, first, _archive, second) => `"${platform}"${first}"${hashes[platform][0]}"${second}"${hashes[platform][1]}"`);
  source = source.replace(/taken on \d{4}-\d\d-\d\d from/g, "taken from");
  const readme = read(README);
  const before = `(${runtime}, the one Wrangler ${old} ships)`;
  if (readme.split(before).length !== 2 || !isDeepStrictEqual(current(source), { wrangler: version, runtime: target, packages: hashes })) {
    throw new Error("Check pin locations before updating");
  }
  writeFileSync(SOURCE, source);
  writeFileSync(README, readme.replace(before, `(${target}, the one Wrangler ${version} ships)`));
}

if (import.meta.main) {
  const command = process.argv.slice(2).join(" ");
  if (command === "discover") {
    const pins = discover(read(SOURCE));
    if (pins) console.log("candidate=" + JSON.stringify(pins));
    else console.error("No newer Wrangler release");
  } else if (command === "apply") {
    apply(JSON.parse(process.env.CANDIDATE));
  } else {
    console.error("usage: update-workerd.mjs discover | apply");
    process.exitCode = 1;
  }
}
