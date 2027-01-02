// Writes the results of the checks into the pull request of crates.yml, until none of them is running.
//   node crates-results.mjs <branch>   (the test is crates-results.test.mjs)
//
// GitHub shows no check on that pull request: it holds the runs that a pull request opened by a workflow would start,
// and does not show the ones crates.yml starts by hand on the branch.
import { execFileSync } from "node:child_process";
import { setTimeout as sleep } from "node:timers/promises";

export const START = "<!-- crates-results -->";
export const END = "<!-- /crates-results -->";
const BRANCH = /^automation\/crates-[0-9]+-[0-9]+$/;
const REPO = process.env.GITHUB_REPOSITORY;

// A row takes the result of the workflow's run, or of the run's job whose name has this word
const ROWS = [
  { name: "Linux CI", workflow: "ci.yml", expected: true },
  { name: "Website", workflow: "website.yml", expected: true },
  { name: "Dependency audit", workflow: "audit.yml", expected: true },
  { name: "macOS", workflow: "cli-os.yml", job: "macos" },
  { name: "Windows", workflow: "cli-os.yml", job: "windows" },
];

// What reaches the network. The test puts its own functions here
export const outside = {
  get: (path) => JSON.parse(execFileSync("gh", ["api", `repos/${REPO}/${path}`], { encoding: "utf8", maxBuffer: Infinity, stdio: ["ignore", "pipe", "inherit"] })),
  write: (number, body) => execFileSync("gh", ["api", "-X", "PATCH", `repos/${REPO}/pulls/${number}`, "--input", "-", "--silent"], { input: JSON.stringify({ body }), stdio: ["pipe", "inherit", "inherit"] }),
  wait: () => sleep(60_000),
};

export function result(run) {
  if (!run) return "⚪ Not run";
  const known = { success: "✅ Passed", failure: "❌ Failed", timed_out: "❌ Timed out", cancelled: "⚠️ Cancelled" };
  const text = run.status === "completed" ? (known[run.conclusion] ?? `⚠️ ${run.conclusion}`) : run.status === "in_progress" ? "⏳ Running" : "⏳ Waiting";
  return `[${text}](${run.html_url})`;
}

// The run of a workflow on this commit that started last. Runs held for an approval did not run
function lastRun(workflow, sha) {
  return outside.get(`actions/workflows/${workflow}/runs?head_sha=${sha}&per_page=100`).workflow_runs
    .filter((run) => run.conclusion !== "action_required")
    .sort((a, b) => Date.parse(b.run_started_at) - Date.parse(a.run_started_at))[0];
}

export function table(sha) {
  const runs = new Map();
  let running = false;
  let missing = false;
  const lines = ROWS.map(({ name, workflow, job, expected }) => {
    if (!runs.has(workflow)) runs.set(workflow, lastRun(workflow, sha));
    let run = runs.get(workflow);
    if (run && job) {
      const found = outside.get(`actions/runs/${run.id}/jobs?per_page=100`).jobs.find((one) => one.name.includes(job));
      // Without the job, the result of the run says nothing about this system
      run = found ?? (run.status === "completed" ? undefined : { ...run, status: "queued" });
    }
    if (run && run.status !== "completed") running = true;
    if (!run && expected) missing = true;
    return `| ${name} | ${result(run)} |`;
  });
  return { text: [`### Verification — ${sha.slice(0, 8)}`, "", "| Check | Result |", "|---|---|", ...lines].join("\n"), running, missing };
}

export function put(body, text) {
  const start = body.indexOf(START);
  const end = body.indexOf(END);
  if (start < 0 || end < start) throw new Error("the pull request has no place for the results");
  return `${body.slice(0, start + START.length)}\n${text}\n${body.slice(end)}`;
}

export async function main(branch) {
  if (!BRANCH.test(branch)) throw new Error(`not a branch of crates.yml: ${branch}`);
  const query = `pulls?state=open&base=main&head=${REPO.split("/")[0]}:${branch}`;
  const read = () => outside.get(query).find((one) => one.head.repo?.full_name === REPO && one.head.ref === branch);
  for (let minute = 0; ; minute++) {
    // Read again each time: a new commit starts the table anew, and a closed pull request ends the wait
    let pull = read();
    let results;
    for (let sha; pull && pull.head.sha !== sha; ) {
      sha = pull.head.sha;
      results = table(sha);
      // Reading the results takes a moment. The text and the commit are read again right before the text is written, so
      // that an edit made meanwhile stays. GitHub has no way to write only if nothing changed since
      pull = read();
    }
    if (!pull) return console.log(`No open pull request from ${branch}.`);
    const { text, running, missing } = results;
    const body = put(pull.body ?? "", text);
    if (body !== pull.body) outside.write(pull.number, body);
    // A run that was just started can take a moment to be listed
    if (!running && !(missing && minute < 5)) return console.log(text);
    await outside.wait();
  }
}

if (import.meta.main) await main(process.argv[2]);
