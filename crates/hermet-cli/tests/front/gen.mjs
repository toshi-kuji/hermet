// Writes <folder>/config.capnp for run.sh: front.js in front of worker.js, with FILES, HEADERS and HOSTS as hermet dev would
// write them (types by extension; rules as parse_headers reads them). Usage: node gen.mjs <folder> <port>
import fs from "node:fs";
import path from "node:path";
const [out, port] = process.argv.slice(2);
const types = { ".html": "text/html; charset=utf-8", ".txt": "text/plain; charset=utf-8", ".js": "text/javascript; charset=utf-8" };
const files = {};
(function walk(dir, rel) { for (const e of fs.readdirSync(dir, { withFileTypes: true })) { const r = rel + "/" + e.name; if (e.isDirectory()) walk(path.join(dir, e.name), r); else if (!["/_headers", "/_redirects"].includes(r)) files[r] = { type: types[path.extname(e.name)] ?? null }; } })("pub", "");
const rules = [];
for (const raw of fs.readFileSync("pub/_headers", "utf8").split("\n")) { const line = raw.trim(); if (!line || line.startsWith("#")) continue; if (!/^[ \t]/.test(raw)) rules.push({ pattern: line, actions: [] }); else if (line.startsWith("!")) rules.at(-1).actions.push([line.slice(1).trim(), null]); else { const i = line.indexOf(":"); rules.at(-1).actions.push([line.slice(0, i).trim(), line.slice(i + 1).trim()]); } }
const q = (s) => JSON.stringify(s);
fs.writeFileSync(path.join(out, "config.capnp"), `using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [
    (name = "front", worker = (modules = [(name = "front.js", esModule = embed "front.js")], compatibilityDate = "2026-11-01",
      bindings = [(name = "SITE", service = "site"), (name = "SITE_ACCESS", service = "access-apps"), (name = "TOKEN", text = "t"), (name = "PUBLIC", service = "public"), (name = "FILES", json = ${q(JSON.stringify(files))}), (name = "HEADERS", json = ${q(JSON.stringify(rules))}), (name = "REDIRECTS", text = ${q(fs.readFileSync("pub/_redirects", "utf8"))}), (name = "HOSTS", json = ${q(JSON.stringify(["dev.example.test"]))})])),
    (name = "site", worker = (modules = [(name = "worker.js", esModule = embed "worker.js")], compatibilityDate = "2026-11-13")),
    (name = "access-apps", worker = (serviceWorkerScript = "addEventListener('fetch', (e) => e.respondWith(new Response('[]')))", compatibilityDate = "2026-11-13")),
    (name = "public", disk = (path = "pub", writable = false)),
  ],
  sockets = [(name = "http", address = "127.0.0.1:${port}", http = (), service = "front")],
);
`);
