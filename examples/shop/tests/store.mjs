// The D1 and KV behind the Worker a test talks to, for the tests that read or write them directly.
//  - A local URL (http://127.0.0.1:…): the running hermet dev of that mode, through `hermet dev d1` and `hermet dev kv`
//    (run from the site folder, with hermet on PATH).
//  - Any other URL: production, through Wrangler (--remote), pinned so that npx fetches the same version every time.
import { execFileSync } from "node:child_process";

const WRANGLER = "wrangler@4.172.1";
const DATABASE = "hermet-shop-catalog";
const SESSIONS = "1420c334f0f44c22ab44ba903e30a55a";

export const openStore = (base, mode = "default") => {
  const local = base.startsWith("http://127.0.0.1");
  const run = (command, args) => execFileSync(command, args, { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
  const dev = (...args) => run("hermet", ["dev", ...args, "--mode", mode]);
  const wrangler = (...args) => run("npx", ["--yes", WRANGLER, ...args, "--remote", "--config", ".hermet/wrangler/default.json"]);
  return {
    local,
    // The column n of the first row of a query on the binding DB
    count: (sql) =>
      JSON.parse(local ? dev("d1", "DB", sql) : wrangler("d1", "execute", DATABASE, "--json", "--command", sql))[0].results[0].n,
    // The binding SESSIONS
    kv: {
      get: (key) => (local ? dev("kv", "SESSIONS", "get", key) : wrangler("kv", "key", "get", key, "--namespace-id", SESSIONS)),
      put: (key, value, ttl) =>
        local ? dev("kv", "SESSIONS", "put", key, value, "--ttl", String(ttl)) : wrangler("kv", "key", "put", key, value, "--ttl", String(ttl), "--namespace-id", SESSIONS),
      delete: (key) => (local ? dev("kv", "SESSIONS", "delete", key) : wrangler("kv", "key", "delete", key, "--namespace-id", SESSIONS)),
      // [{ name, expiration? }]
      list: (prefix) =>
        local ? JSON.parse(dev("kv", "SESSIONS", "list", "--prefix", prefix)).keys : JSON.parse(wrangler("kv", "key", "list", "--prefix", prefix, "--namespace-id", SESSIONS)),
    },
  };
};
