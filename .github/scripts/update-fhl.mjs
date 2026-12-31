// Suggests a stable fhl release. Only the read-only job downloads release assets.
//   node update-fhl.mjs discover | apply   (from the root of the repository; the test is update-fhl.test.mjs)
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";

export const ACTION = ".github/actions/hermet-tools/action.yml";
export const README = "README.md";
const UPSTREAM = "toshi-kuji/fasthighlight";
const STABLE = /^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$/;
const SHA256 = /^[0-9a-f]{64}$/;
const LIMIT = 32 * 1024 * 1024;

const read = (file) => readFileSync(file, "utf8");
const count = (text, part) => text.split(part).length - 1;

// What reaches the network. The test puts its own functions here
export const outside = {
  // Every page. Releases may be published out of version order.
  releases: () => execFileSync("gh", ["api", "--paginate", `repos/${UPSTREAM}/releases`, "--jq", ".[] | @json"], { encoding: "utf8", maxBuffer: Infinity, stdio: ["ignore", "pipe", "inherit"] }),
  async download(version, filename) {
    const response = await fetch(`https://github.com/${UPSTREAM}/releases/download/${version}/${filename}`, { signal: AbortSignal.timeout(120_000) });
    if (!response.ok) throw new Error(`${filename}: HTTP ${response.status}`);
    const chunks = [];
    let size = 0;
    for await (const chunk of response.body) {
      size += chunk.length;
      if (size > LIMIT) break;
      chunks.push(chunk);
    }
    if (size === 0 || size > LIMIT) throw new Error(`unexpected size for ${filename}`);
    return Buffer.concat(chunks);
  },
};

export function pin() {
  const versions = [...read(ACTION).matchAll(/^ +FHL_VERSION: (v\S+)$/gm)].map((match) => match[1]);
  if (versions.length !== 1 || !STABLE.test(versions[0])) throw new Error("expected one stable FHL_VERSION in hermet-tools");
  return versions[0];
}

export const number = (tag) => STABLE.exec(tag).slice(1).map(Number);

// Above 0 when `a` is the newer of two tags
function compare(a, b) {
  const [left, right] = [number(a), number(b)];
  return left[0] - right[0] || left[1] - right[1] || left[2] - right[2];
}

export function latest() {
  const versions = outside.releases().split("\n").filter(Boolean).map((line) => JSON.parse(line))
    .filter((release) => !release.draft && !release.prerelease && STABLE.test(release.tag_name))
    .map((release) => release.tag_name);
  if (versions.length === 0) throw new Error("no stable fhl releases returned");
  return versions.sort(compare).at(-1);
}

export async function verify(version) {
  const filename = `fhl_${version}_linux_amd64.tar.gz`;
  const sums = (await outside.download(version, "SHA256SUMS")).toString().split(/\r?\n/);
  const entries = sums.filter((line) => line.endsWith(filename)).map((line) => line.trim().split(/\s+/));
  if (entries.length !== 1 || entries[0].length !== 2 || entries[0][1] !== filename) throw new Error(`expected one checksum for ${filename}`);
  const digest = entries[0][0];
  if (createHash("sha256").update(await outside.download(version, filename)).digest("hex") !== digest) {
    throw new Error(`checksum mismatch for ${filename}`);
  }
  return digest;
}

export function apply(version, digest) {
  const current = pin();
  if (!STABLE.test(version) || compare(version, current) <= 0 || !SHA256.test(digest)) {
    throw new Error("expected a newer stable fhl release and SHA-256");
  }
  let action = read(ACTION);
  const readme = read(README);
  const oldHashes = [...action.matchAll(/^ +FHL_SHA256: ([0-9a-f]{64})$/gm)].map((match) => match[1]);
  if (oldHashes.length !== 1) throw new Error("expected one pinned fhl digest");
  for (const [before, after] of [
    [`FHL_VERSION: ${current}`, `FHL_VERSION: ${version}`],
    [`FHL_SHA256: ${oldHashes[0]}`, `FHL_SHA256: ${digest}`],
    [`fhl_${current}_linux_amd64.tar.gz`, `fhl_${version}_linux_amd64.tar.gz`],
  ]) {
    if (count(action, before) !== 1) throw new Error(`expected one occurrence of ${before} in hermet-tools`);
    action = action.replace(before, after);
  }
  if (count(readme, `fhl (${current})`) !== 1) throw new Error("README fhl version differs from hermet-tools");
  writeFileSync(ACTION, action);
  writeFileSync(README, readme.replace(`fhl (${current})`, `fhl (${version})`));
}

if (import.meta.main) {
  const command = process.argv.slice(2).join(" ");
  if (command === "discover") {
    const [current, version] = [pin(), latest()];
    if (compare(version, current) > 0) {
      const digest = await verify(version);
      console.log(`version=${version}`);
      console.log(`sha256=${digest}`);
    } else {
      console.error(`fhl ${current} is current (latest stable release ${version}).`);
    }
  } else if (command === "apply") {
    apply(process.env.VERSION ?? "", process.env.SHA256 ?? "");
  } else {
    console.error("usage: update-fhl.mjs discover | apply");
    process.exitCode = 1;
  }
}
