// Every action and reusable workflow from outside is named by a full commit SHA (40 hex digits), with its version in a
// comment beside it: `uses: actions/checkout@<sha> # v4.4.0`. A tag or a branch can be moved to other code by whoever
// owns that repository; a commit cannot. `./.github/…` (this repository's own) stays as it is.
//   npm ci --prefix .github/scripts --ignore-scripts   once, for the YAML parser (package.json beside this file)
//   node .github/scripts/check-action-pins.mjs [folder …]   exit 1 and one line for each `uses` that is not pinned
// Looks at .github/workflows, .github/actions and docs/ci-examples unless folders are given (the test gives its own).
//
// The examples of docs/ci-examples also name the same commit and version as the workflows of .github/workflows do for
// the same action, and the workflows name one commit for it. Dependabot moves the workflows and does not read the
// examples, so its pull request stays red here until the examples are moved too. (Not compared with the composite
// action: Dependabot may move that one in another pull request. An action only the examples use has nothing to be
// compared with.)
//   … --examples=<folder> --workflows=<folder>   the two folders of that comparison (the test gives its own)
//
// Each file is read as YAML, so the spelling does not matter (`"uses": …`, `{ uses: … }`, an anchor used again). The
// places looked at are the ones GitHub reads: a job's `uses` (a reusable workflow) and each step's `uses`, in a
// workflow (`jobs`) and in a composite action (`runs.steps`). A file that is not YAML, or has neither `jobs` nor
// `runs`, is reported too: nothing in these folders is left unread.
//
// The pins are moved by Dependabot (.github/dependabot.yml). By hand:
// `git ls-remote https://github.com/<owner>/<repo> 'refs/tags/v4*'`, take the commit of the release (the line that
// ends in ^{} for an annotated tag), and write it with the version in the comment.
import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { LineCounter, isAlias, isMap, isScalar, isSeq, parseAllDocuments } from "yaml";

process.chdir(path.join(import.meta.dirname, "../.."));
const options = process.argv.slice(2).filter((argument) => argument.startsWith("--"));
let folders = process.argv.slice(2).filter((argument) => !argument.startsWith("--"));
const option = (name) => options.find((one) => one.startsWith(`--${name}=`))?.slice(name.length + 3);
let [examples, workflows] = [option("examples"), option("workflows")];
if (!folders.length && !options.length) {
  folders = [".github/workflows", ".github/actions", "docs/ci-examples"];
  examples = "docs/ci-examples";
  workflows = ".github/workflows";
}
folders.push(...[examples, workflows].filter(Boolean));
const PINNED = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_./-]+@[0-9a-f]{40}$/;
const VERSION = /#\s*(v\d+(\.\d+)*)/;

/** What the check reads of one document of a file. */
class Reader {
  constructor(document) {
    this.document = document;
  }
  /** The node an alias points to (the node itself otherwise). */
  real(node) {
    return isAlias(node) ? node.resolve(this.document) : node;
  }
  /** The pairs of a mapping as [key text, value node]; a merge key (`<<`) brings in the pairs of what it names. */
  pairs(node) {
    const map = this.real(node);
    if (!isMap(map)) return [];
    return map.items.flatMap((pair) => {
      const key = this.real(pair.key);
      if (!isScalar(key)) return [];
      if (key.value !== "<<" || key.type !== "PLAIN") return [[key.value, pair.value]];
      const merged = this.real(pair.value);
      return (isSeq(merged) ? merged.items : [merged]).flatMap((source) => this.pairs(source));
    });
  }
  values(node, name) {
    return this.pairs(node).filter(([key]) => key === name).map(([, value]) => value);
  }
  steps(holder) {
    return this.values(holder, "steps").map((list) => this.real(list)).filter(isSeq)
      .flatMap((list) => list.items.flatMap((step) => this.values(step, "uses")));
  }
  /** Every `uses` value GitHub would read in this document. */
  uses() {
    const root = this.document.contents;
    return [
      ...this.values(root, "jobs").flatMap((jobs) => this.pairs(jobs)).flatMap(([, job]) => [...this.values(job, "uses"), ...this.steps(job)]),
      ...this.values(root, "runs").flatMap((runs) => this.steps(runs)),
    ];
  }
}

const bad = [];
const pins = [];
let count = 0;
const files = [...new Set(folders.flatMap((folder) =>
  readdirSync(folder, { recursive: true }).filter((name) => /\.ya?ml$/.test(name)).map((name) => path.join(folder, name))))].sort();
for (const file of files) {
  const text = readFileSync(file, "utf8");
  const lines = text.split("\n");
  // Other parsers end a line, and so a comment, at these characters, and this one does not: a `uses` after one would
  // not be seen
  const odd = text.search(/\r(?!\n)|[\u0085\u2028\u2029]/);
  if (odd >= 0) {
    bad.push(`${file}:${text.slice(0, odd).split("\n").length}: a line ends in a character that is not a line feed`);
    continue;
  }
  const counter = new LineCounter();
  // "failsafe": every value stays the text it is. A key written twice is read twice
  const documents = parseAllDocuments(text, { schema: "failsafe", uniqueKeys: false, prettyErrors: false, lineCounter: counter });
  const error = documents.flatMap((document) => document.errors)[0];
  if (error) {
    bad.push(`${file}:${counter.linePos(error.pos[0]).line}: not read as YAML (${error.message})`);
    continue;
  }
  for (const document of documents) {
    const reader = new Reader(document);
    const names = reader.pairs(document.contents).map(([key]) => key);
    if (!names.includes("jobs") && !names.includes("runs")) {
      bad.push(`${file}:1: neither a workflow (jobs) nor an action (runs), so its uses were not looked at`);
      continue;
    }
    for (const node of new Set(reader.uses().map((node) => reader.real(node)))) {
      const line = node?.range ? counter.linePos(node.range[0]).line : 1;
      const at = `${file}:${line}`;
      if (!isScalar(node)) {
        bad.push(`${at}: uses is not a single value`);
        continue;
      }
      const target = String(node.value ?? "").trim();
      if (target.startsWith("./")) continue;
      count++;
      const beside = lines[line - 1].split(target).slice(1).join(target);
      const version = beside.match(VERSION)?.[1];
      if (!PINNED.test(target)) bad.push(`${at}: ${target} is not pinned to a full commit SHA`);
      else if (!version) bad.push(`${at}: ${target} has no version in a comment beside it (# v4.4.0)`);
      else {
        const [action, commit] = target.split("@");
        pins.push({ file, at, action, pin: `${commit} # ${version}` });
      }
    }
  }
}

// The examples against the workflows
if (examples && workflows) {
  const inside = (folder) => pins.filter((pin) => pin.file.startsWith(path.join(folder, "/")));
  const used = inside(examples);
  const moved = Map.groupBy(inside(workflows), (pin) => pin.action);
  for (const { at, action, pin } of used) {
    const wanted = new Set((moved.get(action) ?? []).map((other) => other.pin));
    if (wanted.size !== 1 || wanted.has(pin)) continue;
    bad.push(`${at}: ${action} is at ${pin} here and at ${[...wanted][0]} in ${workflows}: write the same in the example`);
  }
  // An action the examples use is at one commit in the workflows: with two, an example left at the older one would
  // still be the same as one of them
  for (const action of new Set(used.map((pin) => pin.action))) {
    const kinds = Map.groupBy(moved.get(action) ?? [], (place) => place.pin);
    if (kinds.size < 2) continue;
    for (const [pin, [first]] of kinds) bad.push(`${first.at}: ${action} is at ${pin} here and at another commit or version elsewhere in ${workflows}: write one in all of them`);
  }
}

if (bad.length) {
  console.log(bad.join("\n"));
  process.exitCode = 1;
} else console.log(`action pins: ${count} uses of an action from outside in ${files.length} files, all pinned to a commit`);
