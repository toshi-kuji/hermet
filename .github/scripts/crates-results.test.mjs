// Tests the results in the pull request of crates.yml, without the network.
//   node --test .github/scripts/crates-results.test.mjs   (from the root of the repository)
import assert from "node:assert/strict";
import { test } from "node:test";

process.env.GITHUB_REPOSITORY = "owner/repo";
const results = await import("./crates-results.mjs");
const { START, END } = results;

const BRANCH = "automation/crates-12-1";
const run = (id, status, conclusion = null, started = "2027-01-04T05:00:00Z") => ({ id, status, conclusion, run_started_at: started, html_url: `https://example.com/${id}` });

// `steps` is what GitHub answers at each minute: the pull request's commit (null once it is closed) and the runs.
// `meanwhile` is what a person does while the results of that minute are read
function github(t, steps) {
  let minute = 0;
  let asked;
  let body = `Before\n\n${START}\nold\n${END}\n\nAfter`;
  const written = [];
  t.mock.method(console, "log", () => {});
  t.mock.method(results.outside, "wait", async () => { minute++; assert.ok(minute < steps.length, "waits longer than expected"); });
  t.mock.method(results.outside, "write", (number, text) => { assert.equal(number, 7); written.push(body = text); });
  t.mock.method(results.outside, "get", (path) => {
    const { sha, runs = {}, jobs = [] } = steps[minute];
    if (path.startsWith("pulls?")) {
      asked = sha;
      const pull = (number, full_name) => ({ number, body, head: { ref: BRANCH, sha, repo: { full_name } } });
      return sha ? [pull(6, "fork/repo"), pull(7, "owner/repo")] : [];
    }
    if (path.includes("/jobs?")) return { jobs };
    const { meanwhile } = steps[minute];
    if (meanwhile) {
      delete steps[minute].meanwhile;
      if (meanwhile.edit) body = meanwhile.edit(body);
      if ("sha" in meanwhile) steps[minute].sha = meanwhile.sha;
    }
    const [, workflow, commit] = path.match(/^actions\/workflows\/([^/]+)\/runs\?head_sha=(\w+)&/);
    assert.equal(commit, asked);
    return { workflow_runs: runs[workflow] ?? [] };
  });
  return written;
}

const A = "a".repeat(40);
const B = "b".repeat(40);
const passed = { "ci.yml": [run(1, "completed", "success")], "website.yml": [run(2, "completed", "success")], "audit.yml": [run(5, "completed", "success")] };

test("follows the checks to the end and keeps the rest of the text", async (t) => {
  const written = github(t, [
    { sha: A, runs: { "ci.yml": [run(1, "in_progress")] } },
    { sha: A, runs: { "ci.yml": [run(1, "in_progress")], "website.yml": [run(2, "queued")] } },
    { sha: A, runs: { ...passed, "website.yml": [run(2, "completed", "failure")] } },
  ]);
  await results.main(BRANCH);
  assert.equal(written.length, 3);
  assert.match(written[0], /Linux CI \| \[⏳ Running\].*\n\| Website \| ⚪ Not run/);
  assert.match(written[1], /Website \| \[⏳ Waiting\]/);
  assert.equal(written[2], `Before\n\n${START}
### Verification — aaaaaaaa

| Check | Result |
|---|---|
| Linux CI | [✅ Passed](https://example.com/1) |
| Website | [❌ Failed](https://example.com/2) |
| Dependency audit | [✅ Passed](https://example.com/5) |
| macOS | ⚪ Not run |
| Windows | ⚪ Not run |
${END}\n\nAfter`);
});

test("a new commit starts the table anew", async (t) => {
  const written = github(t, [
    { sha: A, runs: { ...passed, "ci.yml": [run(1, "in_progress")] } },
    { sha: B },
    { sha: B, runs: passed },
  ]);
  await results.main(BRANCH);
  assert.match(written[1], /bbbbbbbb[^]*Linux CI \| ⚪ Not run \|\n\| Website \| ⚪ Not run/);
  assert.doesNotMatch(written[1], /aaaaaaaa|✅/);
  assert.match(written[2], /bbbbbbbb[^]*✅ Passed/);
});

test("macOS and Windows are read from the jobs of one run", async (t) => {
  const jobs = (windows) => [
    { name: "hermet CLI on macos-latest", status: "completed", conclusion: "success", html_url: "https://example.com/mac" },
    { name: "hermet CLI on windows-latest", ...windows, html_url: "https://example.com/win" },
  ];
  const os = { ...passed, "cli-os.yml": [run(3, "in_progress")] };
  const written = github(t, [
    { sha: A, runs: os, jobs: jobs({ status: "in_progress", conclusion: null }) },
    { sha: A, runs: os, jobs: jobs({ status: "completed", conclusion: "success" }) },
  ]);
  await results.main(BRANCH);
  assert.match(written[0], /macOS \| \[✅ Passed\]\(https:\/\/example.com\/mac\) \|\n\| Windows \| \[⏳ Running\]/);
  assert.match(written[1], /Windows \| \[✅ Passed\]/);
});

test("a system whose job is missing never takes the result of the run", async (t) => {
  const windows = { name: "hermet CLI on windows-latest", status: "completed", conclusion: "success", html_url: "https://example.com/win" };
  const os = (...state) => ({ ...passed, "cli-os.yml": [run(3, ...state)] });
  const written = github(t, [
    { sha: A, runs: os("in_progress"), jobs: [windows] },
    { sha: A, runs: os("completed", "success"), jobs: [windows] },
  ]);
  await results.main(BRANCH);
  assert.match(written[0], /macOS \| \[⏳ Waiting\].*\n\| Windows \| \[✅ Passed\]/);
  assert.match(written[1], /macOS \| ⚪ Not run \|\n\| Windows \| \[✅ Passed\]/);
});

test("an edit made while the results are read stays", async (t) => {
  const written = github(t, [{ sha: A, runs: passed, meanwhile: { edit: (body) => body.replace("After", "After, edited") } }]);
  await results.main(BRANCH);
  assert.equal(written.length, 1);
  assert.match(written[0], /✅ Passed[^]*After, edited$/);
});

test("a commit or a close while the results are read", async (t) => {
  let written = github(t, [{ sha: A, runs: passed, meanwhile: { sha: B } }]);
  await results.main(BRANCH);
  assert.equal(written.length, 1);
  assert.match(written[0], /bbbbbbbb/);
  written = github(t, [{ sha: A, runs: passed, meanwhile: { sha: null } }]);
  await results.main(BRANCH);
  assert.equal(written.length, 0);
});

test("a run held for approval does not count, and the last started run does", async (t) => {
  const written = github(t, [{
    sha: A,
    runs: {
      ...passed,
      "ci.yml": [run(9, "completed", "action_required", "2027-01-04T09:00:00Z"), run(1, "completed", "cancelled", "2027-01-04T05:00:00Z"), run(4, "completed", "success", "2027-01-04T06:00:00Z")],
    },
  }]);
  await results.main(BRANCH);
  assert.match(written[0], /Linux CI \| \[✅ Passed\]\(https:\/\/example.com\/4\)/);
});

test("stops when the checks never start, and when the pull request is closed", async (t) => {
  assert.equal(github(t, Array(6).fill({ sha: A })).length, 0);
  await results.main(BRANCH);
  assert.equal(results.outside.wait.mock.callCount(), 5);
  const written = github(t, [{ sha: A, runs: { "ci.yml": [run(1, "in_progress")] } }, { sha: null }]);
  await results.main(BRANCH);
  assert.equal(written.length, 1);
});

test("refuses another branch and a text without a place for the results", async () => {
  await assert.rejects(results.main("main"), /not a branch/);
  assert.throws(() => results.put("no marks", "x"), /no place/);
});
