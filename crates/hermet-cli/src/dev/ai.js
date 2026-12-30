// hermet dev: the stand-in for Workers AI. No model is called and nothing reaches Cloudflare: each call is answered from
// the site's dev/ai.json, which the site writes for its own tests.
//
// The binding itself is workerd's own (cloudflare-internal:ai-api, the module Cloudflare runs in production): it makes a
// request of each call and reads the response, and this Worker answers that request. So what a handler gets back (a
// value, a stream of bytes, an error with Cloudflare's code in its text) comes about as on Cloudflare.
//
// ANSWERS is dev/ai.json, checked by the CLI (dev/ai.rs): { "<model>": [entry, …] }. The first entry that fits a call
// answers it, each time:
// - "when": a text. The entry fits when a string anywhere in the call's input contains it. Without "when", it fits
//   every call
// - one of "answer" (the JSON a model gives back), "file" (the bytes a model gives back; the file is the binding
//   "FILE <path>") and "error" ({ code, message }: the call fails)
// A call no entry fits fails, and the output names the model.
//
// What it does not have: a model. What a real one answers is checked on Cloudflare. The binding's other calls (models,
// toMarkdown, AI Gateway, AutoRAG) are refused.

const holds = (value, text) =>
  typeof value === "string" ? value.includes(text) : value !== null && typeof value === "object" && Object.values(value).some((inner) => holds(inner, text));

// The binding makes an error of any response that is not a success: with a JSON body of this shape, "<code>: <message>"
const refusal = (body) => new Response(typeof body === "string" ? body : JSON.stringify(body), { status: 500 });

export default {
  async fetch(request, env) {
    const { pathname } = new URL(request.url);
    if (request.method !== "POST" || pathname !== "/run") {
      const why = `hermet dev answers run and run_bytes of a Workers AI binding only (asked for ${request.method} ${pathname})`;
      console.error(why);
      return refusal(why);
    }
    const model = request.headers.get("cf-consn-model-id") ?? "";
    // An input that is a stream arrives as the body itself; no text of it is looked at
    const { inputs } = request.headers.get("content-type") === "application/json" ? await request.json() : {};
    const entries = Object.hasOwn(env.ANSWERS, model) ? env.ANSWERS[model] : [];
    const at = entries.findIndex((entry) => entry.when === undefined || holds(inputs, entry.when));
    if (at < 0) {
      const why = `hermet dev: no answer for the model ${JSON.stringify(model)} in dev/ai.json${entries.length ? " fits this call (no \"when\" is in its input)" : ""}`;
      console.error(why);
      return refusal(why);
    }
    const entry = entries[at];
    const said = `hermet dev: Workers AI: ${model} (not called): entry ${at + 1} of dev/ai.json`;
    if (entry.error) {
      console.log(`${said}, error ${entry.error.code}`);
      return refusal({ internalCode: entry.error.code, description: entry.error.message });
    }
    if (entry.file !== undefined) {
      console.log(`${said}, file ${entry.file}`);
      return new Response(env[`FILE ${entry.file}`], { headers: { "content-type": "application/octet-stream" } });
    }
    console.log(said);
    return Response.json(entry.answer);
  },
};
