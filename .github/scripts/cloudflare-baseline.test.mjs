// Tests cloudflare-baseline.mjs on a copy of the files it reads and writes, with a registry made here (no network).
//   node --test .github/scripts/cloudflare-baseline.test.mjs   (from the root of the repository)
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { appendFileSync, chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, beforeEach, mock, test } from "node:test";
import * as baseline from "./cloudflare-baseline.mjs";
import * as pins from "./update-workerd.mjs";

const { BASELINE, CONFIG } = baseline;
const RUN = "https://github.com/example/hermet/actions/runs/1";
const [MINUTE, HOUR, DAY] = [60_000, 3_600_000, 86_400_000];
const root = process.cwd();
const read = (file) => readFileSync(file, "utf8");
const ago = (time) => baseline.iso(new Date(baseline.now() - time));

let temp, release, runtime, wrangler, nextWrangler, nextRuntime, registry;

function typesArchive(text) {
  const folder = mkdtempSync(path.join(temp, "types-"));
  mkdirSync(path.join(folder, "package/dist"), { recursive: true });
  writeFileSync(path.join(folder, "package/dist/index.d.mts"), text);
  return execFileSync("tar", ["-czf", "-", "-C", folder, "package"]);
}

/** The packages' metadata and archives, by URL. */
class Registry {
  packages = { wrangler: { "dist-tags": {}, versions: {}, time: {} }, [CONFIG]: { "dist-tags": {}, versions: {}, time: {} } };
  types = {};
  archives = {};
  down = false;

  publish(name, version, age, { latest = true, ...entry } = {}) {
    const data = this.packages[name];
    data.versions[version] = entry;
    data.time[version] = ago(age);
    if (latest) data["dist-tags"].latest = version;
  }

  get(url) {
    if (this.down) throw new Error("curl: (22)");
    if (url.startsWith("archive:")) return this.archives[url.slice(8)];
    const name = url.replace(`${pins.REGISTRY}/`, "").replace("%2F", "/");
    if (this.packages[name]) return Buffer.from(JSON.stringify(this.packages[name]));
    const version = name.startsWith(`${CONFIG}/`) ? name.slice(CONFIG.length + 1) : "";
    assert.ok(/^[0-9.]+$/.test(version), "not asked for in these tests: " + url);
    this.archives[version] = typesArchive(this.types[version]);
    return Buffer.from(JSON.stringify({ dist: { tarball: "archive:" + version, integrity: pins.integrity(this.archives[version]) } }));
  }
}

beforeEach(() => {
  temp = mkdtempSync(path.join(tmpdir(), "baseline-"));
  process.chdir(temp);
  const files = new Set([pins.SOURCE, "crates/hermet-cli/Cargo.toml", ...baseline.PLACES.map(([file]) => file),
    ...baseline.SUITES.map((suite) => `crates/hermet-cli/tests/${suite}/expected.txt`)]);
  for (const file of files) cpSync(path.join(root, file), file);
  mkdirSync(".github", { recursive: true });
  release = baseline.hermetVersion();
  const pinned = pins.current(read(pins.SOURCE));
  runtime = pinned.runtime;
  const major = Math.max(...[pinned.wrangler, baseline.comparisonVersion()].map((version) => pins.stable(version)[0]));
  [wrangler, nextWrangler, nextRuntime] = [`${major + 1}.0.0`, `${major + 1}.1.0`, "1.20990101.1"];
  registry = new Registry();
  registry.publish("wrangler", pinned.wrangler, 9 * DAY, { dependencies: { workerd: runtime } });
  registry.publish("wrangler", wrangler, 2 * DAY, { dependencies: { workerd: nextRuntime }, engines: { node: ">=22" } });
  registry.publish(CONFIG, "1.0.0", 9 * DAY);
  registry.publish(CONFIG, "1.1.0", 2 * DAY);
  registry.types = { "1.0.0": "type A = 1;\n", "1.1.0": "type A = 1;\ntype B = 2;\n" };
  mock.method(pins.outside, "get", (url) => registry.get(url));
  mock.method(pins.outside, "checksum", (platform, version) => ["archive", "exe"].map((part) => pins.sha256(platform + version + part)));
});
afterEach(() => {
  mock.restoreAll();
  process.chdir(root);
  rmSync(temp, { recursive: true });
});

/** What the command printed. A command that refuses throws. */
function run(...args) {
  const lines = [];
  const log = mock.method(console, "log", (line) => lines.push(line));
  try {
    baseline.main(args);
  } finally {
    log.mock.restore();
  }
  return lines.join("\n");
}

/** The command refuses, and its message has the text. */
function refused(text, ...args) {
  assert.throws(() => run(...args), (error) => {
    assert.ok(error instanceof baseline.Problem, error.stack);
    assert.ok(error.message.includes(text), `${JSON.stringify(text)} is not in: ${error.message}`);
    return true;
  });
}

/** `compared`, with two programs that print these versions. */
function compare({ usedWrangler = wrangler, usedRuntime = nextRuntime, refusal } = {}) {
  const programs = { WRANGLER: usedWrangler, HERMET_WORKERD_BIN: pins.versionLine(usedRuntime) };
  for (const [name, line] of Object.entries(programs)) {
    writeFileSync(name, `#!/bin/sh\n[ "$1" = --version ] && echo "${line}"\n`);
    chmodSync(name, 0o755);
    process.env[name] = path.resolve(name);
  }
  try {
    if (refusal) refused(refusal, "compared", "--run", RUN);
    else run("compared", "--run", RUN);
  } finally {
    for (const name of Object.keys(programs)) delete process.env[name];
  }
}

function edit(change) {
  const snapshot = baseline.load();
  change(snapshot);
  baseline.save(snapshot);
}
const review = (...changes) => edit((snapshot) => { snapshot.configuration_review.changes = changes; });

function complete() {
  run("capture", "--previous-config", "1.0.0");
  compare();
  review({ change: "B", decision: "supported" });
}

function setRelease(version) {
  const manifest = "crates/hermet-cli/Cargo.toml";
  writeFileSync(manifest, read(manifest).replace(`version = "${release}"`, `version = "${version}"`));
}

test("a release, from capture to check", () => {
  refused("is missing", "check", release);
  refused("--previous-config", "capture");
  assert.equal(existsSync(BASELINE), false);
  const printed = run("capture", "--previous-config", "1.0.0", "--config-diff", "config.diff");
  assert.match(printed, /asks for: >=22/);
  assert.match(read("config.diff"), /^\+type B = 2;$/m);
  // The pin and every place moved with it
  const pinned = pins.current(read(pins.SOURCE));
  assert.deepEqual([pinned.wrangler, pinned.runtime], [wrangler, nextRuntime]);
  assert.equal(baseline.comparisonVersion(), wrangler);
  // Both parts that a person or another run adds are asked for, in one message
  refused("comparison with Wrangler", "check", release);
  refused("not reviewed", "check", release);
  compare();
  review({ change: "B", decision: "supported" });
  assert.match(run("check", release), /recorded, compared and reviewed/);
  assert.match(run("verify"), /were the latest stable releases/);
  assert.ok(run("summary").includes(RUN));
});

test("a baseline of another release is stale", () => {
  complete();
  refused(`is of Hermet ${release}, not 99.0.0`, "check", "99.0.0");
});

test("the next release compares with the configuration of the last one", () => {
  complete();
  setRelease("99.0.0");
  run("capture");
  const snapshot = baseline.load();
  assert.equal(snapshot.hermet, "99.0.0");
  assert.deepEqual(snapshot.configuration_review, { previous: "1.1.0", types_differ: false, changes: [] });
  assert.equal(snapshot.comparison, null, "results of the last release are not taken over");
});

test("the configuration a release is compared with cannot be replaced", () => {
  complete();
  setRelease("99.0.0");
  registry.publish(CONFIG, "1.2.0", HOUR);
  registry.types["1.2.0"] = "type A = 1;\ntype B = 3;\n";
  // 1.2.0 with itself would show no change to review
  const before = read(BASELINE);
  for (const other of ["1.2.0", "1.0.0"]) {
    refused("is compared with @cloudflare/config 1.1.0", "capture", "--previous-config", other);
    assert.equal(read(BASELINE), before);
  }
  run("capture", "--previous-config", "1.1.0");
  compare();
  assert.deepEqual(baseline.load().configuration_review, { previous: "1.1.0", types_differ: true, changes: null });
  refused("from 1.1.0 to 1.2.0 are not reviewed", "check", "99.0.0");
  // A refresh compares with the same version, also when the configuration has moved again
  registry.publish(CONFIG, "1.3.0", 30 * MINUTE);
  registry.types["1.3.0"] = "type A = 1;\ntype B = 4;\n";
  refused("is compared with @cloudflare/config 1.1.0", "capture", "--refresh", "a fix", "--previous-config", "1.3.0");
  run("capture", "--refresh", "a fix");
  assert.deepEqual(baseline.load().configuration_review, { previous: "1.1.0", types_differ: true, changes: null });
  compare();
  refused("from 1.1.0 to 1.3.0 are not reviewed", "check", "99.0.0");
});

test("a workerd that the Wrangler does not ship", () => {
  complete();
  edit((snapshot) => { snapshot.workerd.version = runtime; });
  refused(`ships workerd ${nextRuntime}, and the snapshot has ${runtime}`, "verify");
  refused("pins workerd", "check", release);
  registry.packages.wrangler.versions[wrangler].dependencies.workerd = "^" + nextRuntime;
  refused("does not name one exact stable workerd", "verify");
});

test("unchanged answers are still recorded with their version", () => {
  run("capture", "--previous-config", "1.0.0");
  review({ change: "B", decision: "supported" });
  // expected.txt is as it was, and that alone is not a comparison
  refused("comparison with Wrangler", "check", release);
  compare({ usedWrangler: "1.2.3", refusal: "WRANGLER is version 1.2.3" });
  compare({ usedRuntime: runtime, refusal: "HERMET_WORKERD_BIN is" });
  compare();
  assert.equal(baseline.load().comparison.wrangler, wrangler);
  run("check", release);
  // Answers that change after the comparison were not the ones it recorded
  appendFileSync("crates/hermet-cli/tests/kv/expected.txt", "one more\n");
  refused("kv/expected.txt is not the file the comparison recorded", "check", release);
});

test("a new release upstream during the review changes nothing", () => {
  complete();
  edit((snapshot) => { snapshot.captured_at = ago(DAY); });
  registry.publish("wrangler", nextWrangler, HOUR, { dependencies: { workerd: "1.20990102.1" } });
  registry.publish(CONFIG, "1.2.0", HOUR);
  const before = read(BASELINE);
  run("verify");
  run("check", release);
  refused("they are kept", "capture");
  assert.equal(read(BASELINE), before);
});

test("an explicit refresh", () => {
  refused("no snapshot", "capture", "--refresh", "a security fix");
  complete();
  // Nothing new upstream: what was compared and reviewed still holds
  run("capture", "--refresh", "try again");
  run("check", release);
  registry.publish("wrangler", nextWrangler, HOUR, { dependencies: { workerd: "1.20990102.1" } });
  run("capture", "--refresh", "a security fix in workerd");
  const snapshot = baseline.load();
  assert.deepEqual([snapshot.wrangler.version, snapshot.workerd.version], [nextWrangler, "1.20990102.1"]);
  assert.deepEqual(snapshot.refreshed.map((entry) => entry.reason), ["try again", "a security fix in workerd"]);
  assert.equal(snapshot.refreshed[1].replaced.wrangler, wrangler);
  // The answers have to be recorded again; the configuration did not change, and its review stays
  refused("comparison with Wrangler", "check", release);
  assert.equal(snapshot.configuration_review.changes.length, 1);
});

test("a version that was not the latest", () => {
  complete();
  edit((snapshot) => { snapshot.config.version = "1.0.0"; });
  refused("1.0.0 was not the latest stable release", "verify");
  edit((snapshot) => { snapshot.config.version = "1.1.0"; });
  // A deprecated release and a beta are not candidates; a time in the future is refused
  registry.publish(CONFIG, "1.5.0", DAY, { latest: false, deprecated: "broken" });
  registry.publish(CONFIG, "2.0.0-beta.1", DAY, { latest: false });
  run("verify");
  edit((snapshot) => { snapshot.captured_at = "2999-01-01T00:00:00Z"; });
  refused("in the future", "verify");
});

test("a registry that does not answer writes nothing", () => {
  const before = read(pins.SOURCE);
  registry.down = true;
  refused("Could not read wrangler", "capture", "--previous-config", "1.0.0");
  assert.equal(existsSync(BASELINE), false);
  assert.equal(read(pins.SOURCE), before);
});

test("places and pins that disagree", () => {
  complete();
  for (const [file, text] of baseline.PLACES) {
    const source = read(file);
    writeFileSync(file, source.replaceAll(baseline.filled(text, wrangler), baseline.filled(text, "1.2.3")));
    refused(`${file} does not say`, "check", release);
    writeFileSync(file, source);
  }
  pins.apply({ wrangler: nextWrangler, workerd: nextRuntime, hashes: pins.current(read(pins.SOURCE)).packages });
  refused("If the pin moved after the snapshot", "check", release);
});

test("decisions on the configuration", () => {
  complete();
  for (const [entry, message] of [
    [{ decision: "supported" }, '"change" is missing'],
    [{ change: "B", decision: "later" }, "supported, omitted or deferred"],
    [{ change: "B", decision: "omitted" }, 'needs a "reason"'],
    [{ change: "B", decision: "deferred", issue: "#12" }, 'needs the "issue"'],
  ]) {
    review(entry);
    refused(message, "check", release);
  }
  review();
  refused("is empty", "check", release);
  review({ change: "B", decision: "omitted", reason: "Hermet has no such binding." },
    { change: "C", decision: "deferred", issue: "https://github.com/example/hermet/issues/12" });
  run("check", release);
});

test("a file that capture did not write", () => {
  complete();
  const whole = read(BASELINE);
  // Each value that check reads: without it, the check refuses, and does not compare with nothing
  for (const names of [["wrangler"], ["workerd", "version"], ["config", "version"], ["captured_at"], ["comparison"],
    ["comparison", "results"], ["comparison", "answers"], ["configuration_review", "changes"]]) {
    edit((snapshot) => {
      const last = names.at(-1);
      delete names.slice(0, -1).reduce((value, name) => value[name], snapshot)[last];
    });
    refused("does not have the form", "check", release);
    writeFileSync(BASELINE, whole);
  }
  writeFileSync(BASELINE, "{");
  refused("is not JSON", "check", release);
});

test("arguments that no command takes", () => {
  for (const args of [[], ["other"], ["check"], ["verify", "more"], ["compared"], ["capture", "--other", "1"]]) {
    refused("usage:", ...args);
  }
});
