// Calls on hermet dev's Rate Limiting stand-in (src/dev/ratelimit.js) and what each gives, as text. GET /run answers
// one line per call, and run.sh compares them with expected.txt. Four bindings with a limit of 2: MINUTE and MINUTE_TOO
// (namespace 1001, 60 seconds), TEN (namespace 1001, 10 seconds), OTHER (namespace 1002, 60 seconds).
export default {
  async fetch(request, env) {
    // The counts start again with each period of the clock. Start well inside one, so that none ends during the run
    const into = Date.now() % 10000;
    if (into > 7000) await scheduler.wait(10000 - into + 50);

    const lines = [];
    const step = async (name, run) => { try { lines.push(`${name} -> ${await run()}`); } catch (e) { lines.push(`${name} -> ${e.name}: ${String(e.message).split("\n")[0]}`); } };
    const call = (binding, key, options) => step(`${binding} ${JSON.stringify(key)}${options ? " " + JSON.stringify(options) : ""}`, async () => JSON.stringify(await env[binding].limit({ key, ...options })));

    await step("the binding's type", async () => env.MINUTE.constructor.name);
    // One key through two bindings of one namespace with different periods, in turn: each counts by itself, and
    // neither ends the other's count
    for (let i = 0; i < 3; i++) {
      await call("MINUTE", "k");
      await call("TEN", "k");
    }
    // The same namespace and period: one count
    await call("MINUTE_TOO", "k");
    // Another namespace, another key: their own counts
    await call("OTHER", "k");
    await call("MINUTE", "another key");
    await call("MINUTE", "");
    // delta counts for more than one
    await call("OTHER", "weighted", { delta: 2 });
    await call("OTHER", "weighted");
    await call("OTHER", "too heavy", { delta: 3 });
    // The argument
    await step("no key", async () => JSON.stringify(await env.MINUTE.limit({})));
    await step("no argument", async () => JSON.stringify(await env.MINUTE.limit()));
    await step("a key that is not text", async () => JSON.stringify(await env.MINUTE.limit({ key: 1 })));
    await call("MINUTE", "k2", { delta: 0 });
    return new Response(lines.join("\n") + "\n");
  },
};
