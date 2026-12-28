// The deploy checks use synchronous commands. Run them on a thread so the main
// thread can request a stop, wait for the current command, then clean up.
const { randomBytes } = require("node:crypto");
const { once } = require("node:events");
const { Worker } = require("node:worker_threads");

async function withWorker(env, checks, send = fetch) {
  const { CLOUDFLARE_ACCOUNT_ID: account, CLOUDFLARE_API_TOKEN: token } = env;
  if (!/^[a-f0-9]{32}$/i.test(account || "") || !token) {
    throw new Error("Set CLOUDFLARE_ACCOUNT_ID and CLOUDFLARE_API_TOKEN for the test account");
  }
  const id = randomBytes(12).toString("hex");
  const marker = randomBytes(16).toString("hex");
  const name = `hermet-keep-checks-${id}`;
  const script = `https://api.cloudflare.com/client/v4/accounts/${account}/workers/scripts/${name}`;

  async function api(method, path) {
    const response = await send(script + path, {
      method, headers: { authorization: `Bearer ${token}` }, redirect: "error", signal: AbortSignal.timeout(30000),
    });
    const data = await response.json();
    // Only Cloudflare's "Worker not found" counts as absence.
    if (method === "GET" && response.status === 404 && data.success === false &&
        data.errors?.length === 1 && data.errors[0].code === 10007) return null;
    if (!response.ok || data.success !== true) throw new Error(`${method} ${name}${path}: HTTP ${response.status}`);
    if (method === "GET" && !Array.isArray(data.result?.bindings)) throw new Error("Missing Worker bindings");
    return data.result;
  }

  if (await api("GET", "/settings")) throw new Error(`Worker ${name} already exists. Stopping before deployment`);
  console.log(`Temporary Worker: ${name}, KEEP_CHECK_RUN=${marker}. See README.md if interrupted.`);
  let failed;
  try {
    await checks({ ...env, KEEP_CHECK_ID: id, KEEP_CHECK_RUN: marker });
  } catch (error) {
    failed = error;
    throw error;
  } finally {
    try {
      const settings = await api("GET", "/settings");
      if (settings) {
        const own = settings.bindings.some(b => b.type === "plain_text" && b.name === "KEEP_CHECK_RUN" && b.text === marker);
        if (!own) throw new Error("Worker marker does not match this run. Refusing deletion");
        await api("DELETE", "");
        if (await api("GET", "/settings")) throw new Error("Worker still exists after deletion");
      }
      console.log(`Verified absent: ${name}`);
    } catch (error) {
      if (failed) console.error(`Checks failed: ${failed.message}`);
      console.error(`Cleanup unconfirmed for ${name}. Follow the manual checks in README.md.`);
      throw error;
    }
  }
}

async function run(file, environment = process.env, send = fetch) {
  const stop = new Int32Array(new SharedArrayBuffer(4));
  const interrupt = () => {
    Atomics.store(stop, 0, 1);
    Atomics.notify(stop, 0);
    console.error("Stopping after the current command. Wait for cleanup.");
  };
  const signals = ["SIGINT", "SIGTERM", "SIGHUP"];
  for (const signal of signals) process.on(signal, interrupt);
  try {
    await withWorker(environment, async env => {
      if (Atomics.load(stop, 0)) throw new Error("Interrupted before deployment");
      const thread = new Worker(file, { env, workerData: { stop } });
      const [status] = await once(thread, "exit");
      if (status) throw new Error(`Deploy checks failed (exit ${status})`);
    }, send);
    if (Atomics.load(stop, 0)) throw new Error("Interrupted");
    console.log("All checks passed");
  } finally {
    for (const signal of signals) process.off(signal, interrupt);
  }
}

module.exports = { run, withWorker };
