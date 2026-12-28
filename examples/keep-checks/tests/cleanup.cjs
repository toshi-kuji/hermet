// Offline tests. No CLI, account or network.
const assert = require("node:assert/strict");
const test = require("node:test");
const { run, withWorker } = require("./worker.cjs");

if (!require("node:worker_threads").isMainThread) {
  const { sleep, checkStop } = require("./http.cjs");
  sleep(5000);
  checkStop();
  throw new Error("Missed the interruption");
}

const env = { CLOUDFLARE_ACCOUNT_ID: "a".repeat(32), CLOUDFLARE_API_TOKEN: "test" };
const absent = () => Response.json({ success: false, errors: [{ code: 10007 }] }, { status: 404 });
const present = marker => Response.json({
  success: true,
  result: { bindings: [{ name: "KEEP_CHECK_RUN", type: "plain_text", text: marker }] },
});

for (const scenario of ["success", "failed deploy", "no upload", "preexisting", "replaced", "failed deletion", "still present", "unknown 404"]) {
  test(scenario, async () => {
    let run;
    const calls = [];
    async function mock(url, { method }) {
      calls.push(method);
      if (!run) {
        if (scenario === "preexisting") return present("other");
        if (scenario === "unknown 404") return Response.json({}, { status: 404 });
        return absent();
      }
      const worker = `https://api.cloudflare.com/client/v4/accounts/${env.CLOUDFLARE_ACCOUNT_ID}/workers/scripts/hermet-keep-checks-${run.KEEP_CHECK_ID}`;
      assert.equal(url, method === "DELETE" ? worker : worker + "/settings");
      if (method === "DELETE") return Response.json({ success: scenario !== "failed deletion" });
      if (scenario === "no upload" || (calls.length === 4 && scenario !== "still present")) return absent();
      return present(scenario === "replaced" ? "other" : run.KEEP_CHECK_RUN);
    }
    const result = withWorker(env, async settings => {
      run = settings;
      if (scenario === "failed deploy" || scenario === "no upload") throw new Error("deploy failed");
    }, mock);
    if (scenario === "success") await result;
    else await assert.rejects(result);
    if (["preexisting", "unknown 404"].includes(scenario)) {
      assert.equal(run, undefined);
      assert.deepEqual(calls, ["GET"]);
    } else if (["no upload", "replaced"].includes(scenario)) {
      assert.deepEqual(calls, ["GET", "GET"]);
    } else if (scenario === "failed deletion") {
      assert.deepEqual(calls, ["GET", "GET", "DELETE"]);
    } else {
      assert.deepEqual(calls, ["GET", "GET", "DELETE", "GET"]);
    }
  });
}

test("SIGTERM wakes a sleeping check and cleanup still runs", async () => {
  const calls = [];
  await assert.rejects(run(__filename, env, async (url, { method }) => {
    calls.push(method);
    if (calls.length === 1) setImmediate(() => process.emit("SIGTERM"));
    return absent();
  }), /Interrupted/);
  assert.deepEqual(calls, ["GET", "GET"]);
});
