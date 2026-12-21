import { initSync, inspect_person } from "../out/access_probe.js";
import module from "./access_probe_bg.wasm";
import { verifier } from "./verify.js";

initSync({ module });
let current;
export default {
  async fetch(request, env) {
    const { ISSUER, AUDIENCE } = env;
    let result = "denied";
    try {
      if (current?.issuer !== ISSUER || current?.audience !== AUDIENCE) {
        current = { issuer: ISSUER, audience: AUDIENCE, check: verifier(ISSUER, AUDIENCE) };
      }
      result = await current.check(request.headers, inspect_person);
    } catch {
      // Configuration errors also deny access.
    }
    return Response.json({ result }, {
      status: result === "person" ? 200 : 403,
      headers: { "Cache-Control": "private, no-store" },
    });
  },
};
