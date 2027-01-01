// The Cloudflare versions a Hermet release was tested against (.github/cloudflare-baseline.json, Issue #486).
//
//   cloudflare-baseline.mjs capture [--previous-config X.Y.Z] [--refresh REASON] [--config-diff FILE]
//       In a release pull request, after the version is set in the crates: resolve Wrangler, the workerd it ships and
//       @cloudflare/config, write the snapshot, and update the workerd pin and the places that name the comparison version.
//       A snapshot of this release is kept: --refresh takes new versions, and records why.
//   cloudflare-baseline.mjs compared --run URL
//       After the answers were recorded with that Wrangler (WRANGLER, HERMET_WORKERD_BIN): write down which, and where the
//       results are.
//   cloudflare-baseline.mjs check X.Y.Z     the snapshot is of this release, complete, and agrees with the repository.
//                                           Asks no server
//   cloudflare-baseline.mjs verify          the versions were the latest stable ones at the time of the snapshot, and that
//                                           Wrangler ships that workerd. A later release upstream changes nothing
//   cloudflare-baseline.mjs summary         the versions and the results, in Markdown, for the pull request
//
// Run from the root of the repository. How a release uses it: .github/scripts/cloudflare-baseline.md.
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { parseArgs } from "node:util";
import * as pins from "./update-workerd.mjs";

export const BASELINE = ".github/cloudflare-baseline.json";
export const CONFIG = "@cloudflare/config";
export const SUITES = ["front", "d1", "r2", "kv"];
const GUIDE = ".github/scripts/cloudflare-baseline.md";
const STABLE = "[0-9]+\\.[0-9]+\\.[0-9]+";
const ISSUE = /^https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/issues\/[0-9]+$/;
const RESULTS = /^https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/(actions\/runs|pull|issues)\/[0-9]+\S*$/;
const { read } = pins;

// The places that name the Wrangler of the comparison: {} is its version. Other mentions of a Wrangler version say what
// was read or tried with that one, and are not changed here (capture lists them)
export const PLACES = [
  ["front", "answers, all as Wrangler {} gave them"],
  ["d1", "against what Wrangler {}'s local D1 gave"], ["d1", "answers, all as Wrangler {}'s local D1 gave them"],
  ["r2", "against what Wrangler {}'s local R2 gave"], ["r2", "answers, all as Wrangler {}'s local R2 gave them"],
  ["kv", "against what Wrangler {}'s local KV gave"], ["kv", "answers, all as Wrangler {}'s local KV gave them"],
].map(([suite, text]) => [`crates/hermet-cli/tests/${suite}/run.sh`, text]).concat([
  ["crates/hermet-cli/tests/front/run.sh", "# {} gave for the same public files"],
  [".github/workflows/ci.yml", "against the answers Wrangler {} gave for the same files"],
  [".github/workflows/ci.yml", "against what Wrangler {}'s local R2 gave"],
  [".github/workflows/ci.yml", "against what Wrangler {}'s local D1 and KV gave"],
  ["README.md", "(required by Wrangler {}; tested"],
  ["README.md", "and Wrangler {} (run it with `npx wrangler@{}`"],
  ["README.md", "use responses recorded with Wrangler {}."],
  ["README.md", "npx wrangler@{} dev --config"],
  ["website/src/components/guide/chapters/first.html", "npx wrangler@{} dev --config"],
  ["website/src/components/guide/chapters/setup.html", "or later and Wrangler {}<"],
]);

/** What is wrong, and what to do about it. */
export class Problem extends Error {}
/** The snapshot does not have a value that capture writes. */
class Malformed extends Error {}

// Without the milliseconds: that is how the snapshot has it
export const now = () => new Date(Math.floor(Date.now() / 1000) * 1000);
export const iso = (date) => date.toISOString().replace(".000Z", "Z");

function moment(text) {
  const date = new Date(text);
  if (typeof text !== "string" || Number.isNaN(date.getTime())) throw new Problem(`Not a time: ${JSON.stringify(text)}`);
  return date;
}

/** A value of the snapshot. One that is not there is an error, not `undefined`. */
function field(object, ...names) {
  let value = object;
  for (const name of names) {
    if (value === null || typeof value !== "object" || !Object.hasOwn(value, name)) throw new Malformed(`no ${names.join(".")}`);
    value = value[name];
  }
  return value;
}

export function hermetVersion() {
  return read("crates/hermet-cli/Cargo.toml").match(new RegExp(`^version = "(${STABLE})"$`, "m"))[1];
}

/** The registry's metadata of a package: every version, and when each was published. */
function packageOf(name) {
  try {
    return JSON.parse(pins.outside.get(`${pins.REGISTRY}/${name.replace("/", "%2F")}`));
  } catch (error) {
    throw new Problem(`Could not read ${name} from ${pins.REGISTRY}: ${error.message}. Nothing was decided; run it again.`, { cause: error });
  }
}

/** `version` was the latest stable one at `at`. Later releases are not looked at. */
function latestAt(name, data, version, at) {
  if (!Object.hasOwn(data.versions, version) || !Object.hasOwn(data.time, version)) throw new Problem(`${name} ${version} is not in the registry.`);
  if (moment(data.time[version]) > at) {
    throw new Problem(`${name} ${version} was published at ${data.time[version]}, after the snapshot was taken (${iso(at)}).`);
  }
  const higher = Object.entries(data.versions)
    .filter(([v, entry]) => new RegExp(`^${STABLE}$`).test(v) && pins.compare(v, version) > 0 && moment(data.time[v]) <= at && !entry.deprecated)
    .map(([v]) => v);
  if (higher.length > 0) {
    const newest = higher.sort(pins.compare).at(-1);
    throw new Problem(`${name} ${version} was not the latest stable release at ${iso(at)}: ${newest} was already published. Take the snapshot again: capture --refresh.`);
  }
}

/** The exact workerd that this Wrangler depends on. */
function ships(wrangler, version) {
  const runtime = wrangler.versions[version].dependencies.workerd ?? "";
  if (!new RegExp(`^${STABLE}$`).test(runtime)) {
    throw new Problem(`Wrangler ${version} does not name one exact stable workerd (it names ${JSON.stringify(runtime)}).`);
  }
  return runtime;
}

/** The type declarations of @cloudflare/config: the settings of cloudflare.config.ts. */
function configTypes(version) {
  const data = JSON.parse(pins.outside.get(`${pins.REGISTRY}/${CONFIG}/${version}`));
  const archive = pins.outside.get(data.dist.tarball);
  if (pins.integrity(archive) !== data.dist.integrity) throw new Problem(`Bad registry integrity for ${CONFIG} ${version}.`);
  return pins.fileInArchive(archive, "package/dist/index.d.mts").toString();
}

/** A unified diff of the two versions' types; empty when they are the same. */
function typesDiff(types, previous, chosen) {
  if (types[previous] === types[chosen]) return "";
  const folder = mkdtempSync(path.join(tmpdir(), "cloudflare-config-"));
  try {
    const [before, after] = ["before", "after"].map((name) => path.join(folder, name));
    writeFileSync(before, types[previous]);
    writeFileSync(after, types[chosen]);
    const result = spawnSync("diff", ["-u", "--label", `${CONFIG} ${previous}`, "--label", `${CONFIG} ${chosen}`, before, after], { encoding: "utf8", maxBuffer: Infinity });
    // 1 is "they differ"
    if (result.status !== 1) throw new Problem(`diff failed: ${result.error?.message ?? result.stderr}`);
    return result.stdout;
  } finally {
    rmSync(folder, { recursive: true });
  }
}

/** The Wrangler version the places name now: the README's sentence on the recorded answers. */
export function comparisonVersion() {
  return read("README.md").match(new RegExp(`use responses recorded with Wrangler (${STABLE})\\.`))[1];
}

export const filled = (text, version) => text.replaceAll("{}", version);

function movePlaces(old, next) {
  for (const [file, text] of PLACES) {
    const source = read(file);
    if (!source.includes(filled(text, old))) {
      throw new Problem(`${file} does not say ${JSON.stringify(filled(text, old))}: correct it, or change PLACES in cloudflare-baseline.mjs.`);
    }
    writeFileSync(file, source.replaceAll(filled(text, old), filled(text, next)));
  }
}

export function load() {
  if (!existsSync(BASELINE)) return null;
  const text = read(BASELINE);
  try {
    return JSON.parse(text);
  } catch (error) {
    throw new Problem(`${BASELINE} is not JSON: ${error.message}`, { cause: error });
  }
}

export const save = (snapshot) => writeFileSync(BASELINE, JSON.stringify(snapshot, null, 2) + "\n");

function required() {
  const snapshot = load();
  if (snapshot === null) throw new Problem(`${BASELINE} is missing. In the release pull request, run capture (${GUIDE}).`);
  return snapshot;
}

function capture({ "previous-config": previousConfig, refresh, "config-diff": configDiff }) {
  const [release, before] = [hermetVersion(), load()];
  const same = before !== null && before.hermet === release;
  if (same && !refresh) {
    throw new Problem(`${BASELINE} already has the versions of Hermet ${release}, and they are kept. To take new ones, give the reason: --refresh REASON.`);
  }
  if (refresh && !same) throw new Problem(`There is no snapshot of Hermet ${release} to refresh: run capture without --refresh.`);
  // What the configuration is compared with: the version of the last release, and the same one after a refresh.
  // --previous-config is for the first snapshot only: another version would hide changes from the review
  const known = before && (same ? field(before, "configuration_review", "previous") : field(before, "config", "version"));
  if (known && previousConfig && previousConfig !== known) {
    throw new Problem(`The configuration is compared with ${CONFIG} ${known}, which ${BASELINE} has, and --previous-config says ${previousConfig}. Run capture without --previous-config.`);
  }
  const previous = known || previousConfig;
  if (!previous) {
    throw new Problem(`No earlier release has a snapshot, so the ${CONFIG} version to compare with is not known: give it with --previous-config X.Y.Z.`);
  }
  const at = now();
  const [wrangler, config] = [packageOf("wrangler"), packageOf(CONFIG)];
  const [chosen, chosenConfig] = [wrangler["dist-tags"].latest, config["dist-tags"].latest];
  for (const [name, data, version] of [["Wrangler", wrangler, chosen], [CONFIG, config, chosenConfig]]) {
    pins.stable(version);
    latestAt(name, data, version, at);
  }
  const runtime = ships(wrangler, chosen);
  const types = Object.fromEntries([...new Set([previous, chosenConfig])].map((version) => [version, configTypes(version)]));
  const diff = typesDiff(types, previous, chosenConfig);

  // Everything is known: from here on, files are written
  const pinned = pins.current(read(pins.SOURCE));
  if (pinned.wrangler !== chosen || pinned.runtime !== runtime) {
    if (pinned.wrangler === chosen) {
      throw new Problem(`The pin says Wrangler ${chosen} ships workerd ${pinned.runtime}, and it ships ${runtime}: correct ${pins.SOURCE} first.`);
    }
    const hashes = Object.fromEntries(Object.keys(pinned.packages).map((platform) => [platform, pins.outside.checksum(platform, runtime)]));
    pins.apply({ wrangler: chosen, workerd: runtime, hashes });
  }
  const recordedWith = comparisonVersion();
  if (recordedWith !== chosen) movePlaces(recordedWith, chosen);

  const snapshot = {
    hermet: release,
    captured_at: iso(at),
    wrangler: { version: chosen, source: `${pins.REGISTRY}/wrangler/${chosen}` },
    workerd: { version: runtime, source: `${pins.REGISTRY}/workerd/${runtime}` },
    config: { package: CONFIG, version: chosenConfig, source: `${pins.REGISTRY}/${CONFIG}/${chosenConfig}` },
    comparison: null,
    configuration_review: { previous, types_differ: diff !== "", changes: diff ? null : [] },
  };
  if (same) {
    // What still holds is kept: results of the same pair, decisions on the same two versions
    if (before.wrangler.version === chosen && before.workerd.version === runtime) snapshot.comparison = field(before, "comparison");
    if (before.config.version === chosenConfig && before.configuration_review.previous === previous) snapshot.configuration_review = before.configuration_review;
    snapshot.refreshed = [...(before.refreshed ?? []), {
      reason: refresh,
      replaced: Object.fromEntries(["wrangler", "workerd", "config"].map((name) => [name, field(before, name, "version")])),
      captured_at: field(before, "captured_at"),
    }];
  }
  save(snapshot);

  const diffFile = configDiff || path.join(tmpdir(), "cloudflare-config.diff");
  writeFileSync(diffFile, diff);
  console.log(`Hermet ${release}: Wrangler ${chosen}, workerd ${runtime}, ${CONFIG} ${chosenConfig}, in ${BASELINE}.`);
  if (snapshot.comparison === null) console.log(`Next: record the answers of Wrangler ${chosen}, then run compared (${GUIDE}).`);
  if (snapshot.configuration_review.changes === null) {
    console.log(`Next: read what changed in the configuration since ${previous}, ${diffFile}, and write a decision for each relevant change in configuration_review.changes.`);
  }
  console.log(`Node.js that Wrangler ${chosen} asks for: ${wrangler.versions[chosen].engines?.node ?? "not stated"} (the README and the guide name the version).`);
  if (recordedWith !== chosen) {
    // Nothing is found (or this is no repository): there is nothing to say
    const rest = spawnSync("git", ["grep", "-n", "-F", recordedWith, "--", ":!*.json", ":!*.lock"], { encoding: "utf8", maxBuffer: Infinity }).stdout.split("\n").filter(Boolean);
    if (rest.length > 0) {
      console.log(`These lines still name Wrangler ${recordedWith}. They say what was read or tried with it: change one only after looking again.`);
      console.log(rest.map((line) => "  " + line.slice(0, 160)).join("\n"));
    }
  }
}

function toolVersion(variable, pattern) {
  const program = process.env[variable];
  if (!program) throw new Problem(`${variable} is not set: the path of the program the answers were recorded with.`);
  const printed = execFileSync(program, ["--version"], { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] });
  const found = printed.match(pattern);
  if (!found) throw new Problem(`${program} --version printed ${JSON.stringify(printed.trim())}, which names no version.`);
  return found[0];
}

function recordedAnswers() {
  return Object.fromEntries(SUITES.map((suite) => {
    const data = readFileSync(`crates/hermet-cli/tests/${suite}/expected.txt`);
    return [suite, { lines: data.toString("latin1").split("\n").length - 1, sha256: pins.sha256(data) }];
  }));
}

function compared({ run }) {
  const snapshot = required();
  if (!RESULTS.test(run)) throw new Problem(`--run is the page with the results: a workflow run, a pull request or an Issue on GitHub (got ${JSON.stringify(run)}).`);
  const [wrangler, runtime] = [field(snapshot, "wrangler", "version"), field(snapshot, "workerd", "version")];
  const used = toolVersion("WRANGLER", new RegExp(STABLE));
  if (used !== wrangler) throw new Problem(`WRANGLER is version ${used}, and the snapshot has ${wrangler}.`);
  const line = toolVersion("HERMET_WORKERD_BIN", /workerd \d{4}-\d\d-\d\d/);
  if (line !== pins.versionLine(runtime)) {
    throw new Problem(`HERMET_WORKERD_BIN is ${line}, and the snapshot has ${pins.versionLine(runtime)} (${runtime}).`);
  }
  snapshot.comparison = { wrangler, workerd: runtime, results: run, answers: recordedAnswers() };
  save(snapshot);
  console.log(`The comparison with Wrangler ${wrangler} is in ${BASELINE}.`);
}

function reviewProblems(snapshot) {
  const review = field(snapshot, "configuration_review");
  const [changes, previous, version] = [field(review, "changes"), field(review, "previous"), field(snapshot, "config", "version")];
  if (changes === null) {
    return [`The changes of ${CONFIG} from ${previous} to ${version} are not reviewed: write them in configuration_review.changes (${GUIDE}).`];
  }
  if (!Array.isArray(changes)) throw new Malformed("configuration_review.changes is not a list");
  if (changes.length === 0 && field(review, "types_differ")) {
    return [`${CONFIG} changed between ${previous} and ${version}, and configuration_review.changes is empty: write at least one entry, also when no change matters to Hermet.`];
  }
  const problems = [];
  for (const [index, entry] of changes.entries()) {
    if (entry === null || typeof entry !== "object") throw new Malformed(`configuration_review.changes, entry ${index + 1}`);
    const { change: name, decision } = entry;
    if (!name) {
      problems.push(`configuration_review.changes, entry ${index + 1}: "change" is missing.`);
    } else if (!["supported", "omitted", "deferred"].includes(decision)) {
      problems.push(`configuration_review.changes, ${name}: "decision" is supported, omitted or deferred (got ${JSON.stringify(decision)}).`);
    } else if (decision === "omitted" && !entry.reason) {
      problems.push(`configuration_review.changes, ${name}: a change that is omitted needs a "reason".`);
    } else if (decision === "deferred" && !ISSUE.test(entry.issue ?? "")) {
      problems.push(`configuration_review.changes, ${name}: a change that is deferred needs the "issue" it is deferred to (a GitHub Issue's URL).`);
    }
  }
  return problems;
}

function check(release) {
  const snapshot = required();
  if (snapshot?.hermet !== release) {
    throw new Problem(`${BASELINE} is of Hermet ${snapshot?.hermet}, not ${release}: run capture in the release pull request (${GUIDE}).`);
  }
  let problems;
  try {
    problems = disagreements(snapshot);
  } catch (error) {
    if (!(error instanceof Malformed)) throw error;
    throw new Problem(`${BASELINE} does not have the form capture writes (${error.message}).`, { cause: error });
  }
  if (problems.length > 0) throw new Problem(problems.join("\n"));
  console.log(`The Cloudflare versions of Hermet ${release} are recorded, compared and reviewed: Wrangler ${snapshot.wrangler.version}, workerd ${snapshot.workerd.version}, ${CONFIG} ${snapshot.config.version}.`);
}

function disagreements(snapshot) {
  const problems = [];
  const [wrangler, runtime] = [field(snapshot, "wrangler", "version"), field(snapshot, "workerd", "version")];
  moment(field(snapshot, "captured_at"));
  const pinned = pins.current(read(pins.SOURCE));
  if (pinned.wrangler !== wrangler || pinned.runtime !== runtime) {
    problems.push(`${pins.SOURCE} pins workerd ${pinned.runtime} (Wrangler ${pinned.wrangler}), and the snapshot has workerd ${runtime} (Wrangler ${wrangler}). If the pin moved after the snapshot, run capture --refresh.`);
  }
  const comparison = field(snapshot, "comparison");
  if (comparison === null) {
    problems.push(`The comparison with Wrangler ${wrangler} is not recorded: record the answers, then run compared (${GUIDE}).`);
  } else {
    const [withWrangler, withRuntime, answers] = ["wrangler", "workerd", "answers"].map((name) => field(comparison, name));
    if (withWrangler !== wrangler || withRuntime !== runtime) {
      problems.push(`The comparison was made with Wrangler ${withWrangler} and workerd ${withRuntime}, and the snapshot has ${wrangler} and ${runtime}: record the answers again.`);
    }
    if (!RESULTS.test(field(comparison, "results"))) problems.push("comparison.results is not a link to the results on GitHub.");
    for (const [suite, found] of Object.entries(recordedAnswers())) {
      const recorded = field({ answers }, "answers")?.[suite];
      if (recorded?.lines !== found.lines || recorded.sha256 !== found.sha256) {
        problems.push(`crates/hermet-cli/tests/${suite}/expected.txt is not the file the comparison recorded: record the answers again.`);
      }
    }
  }
  for (const [file, text] of PLACES) {
    if (!read(file).includes(filled(text, wrangler))) {
      problems.push(`${file} does not say ${JSON.stringify(filled(text, wrangler))}: it names another Wrangler for the comparison.`);
    }
  }
  return problems.concat(reviewProblems(snapshot));
}

function verify() {
  const snapshot = required();
  const captured = field(snapshot, "captured_at");
  const at = moment(captured);
  if (at - now() > 5 * 60 * 1000) throw new Problem(`captured_at (${captured}) is in the future.`);
  const [wrangler, config] = [packageOf("wrangler"), packageOf(CONFIG)];
  const [version, runtime, configVersion] = ["wrangler", "workerd", "config"].map((name) => field(snapshot, name, "version"));
  latestAt("Wrangler", wrangler, version, at);
  latestAt(CONFIG, config, configVersion, at);
  const shipped = ships(wrangler, version);
  if (shipped !== runtime) throw new Problem(`Wrangler ${version} ships workerd ${shipped}, and the snapshot has ${runtime}.`);
  console.log(`At ${captured}, Wrangler ${version} (with workerd ${runtime}) and ${CONFIG} ${configVersion} were the latest stable releases.`);
}

function summary() {
  const snapshot = required();
  const [comparison, review] = [field(snapshot, "comparison"), field(snapshot, "configuration_review")];
  const [changes, previous] = [field(review, "changes"), field(review, "previous")];
  console.log("| Component | Version |\n| --- | --- |");
  for (const [name, key] of [["Wrangler", "wrangler"], ["workerd", "workerd"], [`\`${CONFIG}\``, "config"]]) {
    console.log(`| ${name} | [${field(snapshot, key, "version")}](${field(snapshot, key, "source")}) |`);
  }
  console.log(`\nVersions taken at ${field(snapshot, "captured_at")}. ` + (comparison ? `[Comparison results](${field(comparison, "results")}).` : "The comparison is not recorded yet."));
  console.log(`\nConfiguration, compared with ${previous}: ` + (changes === null ? "not reviewed yet." : changes.length === 0 ? "no change." : ""));
  for (const entry of changes ?? []) {
    console.log(`- ${entry.change}: ${entry.decision}` + ["reason", "issue"].filter((key) => entry[key]).map((key) => ` (${entry[key]})`).join(""));
  }
}

// Each command: what it runs, its options, and how many other arguments it takes
const string = { type: "string" };
const COMMANDS = {
  capture: { run: capture, options: { "previous-config": string, refresh: string, "config-diff": string } },
  compared: { run: compared, options: { run: string }, needs: ["run"] },
  check: { run: (_, release) => check(release), takes: 1 },
  verify: { run: verify },
  summary: { run: summary },
};
const USAGE = `usage: cloudflare-baseline.mjs capture [--previous-config X.Y.Z] [--refresh REASON] [--config-diff FILE]
       | compared --run URL | check X.Y.Z | verify | summary`;

export function main([name, ...args]) {
  const command = Object.hasOwn(COMMANDS, name ?? "") ? COMMANDS[name] : undefined;
  if (!command) throw new Problem(USAGE);
  let given;
  try {
    given = parseArgs({ args, options: command.options ?? {}, allowPositionals: true });
  } catch (error) {
    throw new Problem(`${error.message}\n${USAGE}`, { cause: error });
  }
  const { values, positionals } = given;
  if (positionals.length !== (command.takes ?? 0) || (command.needs ?? []).some((option) => values[option] === undefined)) throw new Problem(USAGE);
  command.run(values, ...positionals);
}

if (import.meta.main) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    // Of an error in this script itself, the place it came from is needed too
    console.error(error instanceof TypeError || error instanceof ReferenceError ? error : error.message);
    process.exitCode = 1;
  }
}
