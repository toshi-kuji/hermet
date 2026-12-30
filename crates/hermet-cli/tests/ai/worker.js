// Calls on hermet dev's Workers AI stand-in (src/dev/ai.js) through workerd's own binding, and what each gives, as text.
// GET /run answers one line per call, and run.sh compares them with expected.txt.
export default {
  async fetch(request, env) {
    const lines = [];
    const step = async (name, run) => { try { lines.push(`${name} -> ${await run()}`); } catch (e) { lines.push(`${name} -> ${e.name}: ${String(e.message).split("\n")[0]}`); } };
    const run = (model, input) => step(`${model} ${JSON.stringify(input)}`, async () => {
      const answer = await env.AI.run(model, input);
      if (!(answer instanceof ReadableStream)) return JSON.stringify(answer);
      return "a stream of the bytes " + [...new Uint8Array(await new Response(answer).arrayBuffer())].join(" ");
    });

    // workers-rs takes the binding by this name
    await step("the binding's type", async () => env.AI.constructor.name);
    await run("@cf/text", { messages: [{ role: "user", content: "Hello" }] });
    // "when" is looked for in every string of the input, at any depth, and not in its keys. The first that fits answers
    await run("@cf/text", { messages: [{ role: "system", content: "x" }, { role: "user", content: "please FAIL now" }] });
    await run("@cf/text", { FAIL: "a key" });
    await run("@cf/text", { prompt: "null, please" });
    // The same answer each time
    await run("@cf/text", { prompt: "null, please" });
    // Bytes, as an image or audio
    await run("@cf/bytes", { prompt: "a cat" });
    // No entry fits, and no entry at all
    await run("@cf/bytes", { prompt: "a dog" });
    await run("@cf/other", { prompt: "a cat" });
    await run("constructor", { prompt: "a cat" });
    // Another way the binding has
    await step("run through AI Gateway", async () => JSON.stringify(await env.AI.run("@cf/text", {}, { gateway: { id: "default" } })));
    return new Response(lines.join("\n") + "\n");
  },
};
