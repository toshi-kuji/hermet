import {WorkerEntrypoint} from "cloudflare:workers";
import {initSync, fetch as gate, __worker_entrypoint__fetch__Operations as op} from "./out/access_probe.js";
import module from "./out/access_probe_bg.wasm";
initSync({module});
export default {fetch: gate};
export class Operations extends WorkerEntrypoint {
  async fetch(request) { return await op(request, this.env, this.ctx); }
}
