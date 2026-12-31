# For run.sh: worker.js with its D1 binding served by src/dev/d1.js (copied next to this file), as hermet dev wires it.
# The socket "files" is for files.mjs: what the hermet CLI asks of the same Durable Object.
using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [
    (name = "site", worker = (modules = [(name = "worker.js", esModule = embed "worker.js")], compatibilityDate = "2026-11-13",
      bindings = [(name = "DB", wrapped = (moduleName = "cloudflare-internal:d1-api", innerBindings = [(name = "fetcher", service = "d1-DB")]))])),
    (name = "d1-DB", worker = (modules = [(name = "d1.js", esModule = embed "d1.js")], compatibilityDate = "2026-11-01",
      durableObjectNamespaces = [(className = "Database", uniqueKey = "d1-DB", enableSql = true)], durableObjectStorage = (localDisk = "state"),
      bindings = [(name = "DATABASE", durableObjectNamespace = "Database")])),
    (name = "state", disk = (path = "state", writable = true)),
  ],
  sockets = [
    (name = "http", address = "127.0.0.1:8792", http = (), service = "site"),
    (name = "files", address = "127.0.0.1:8791", http = (), service = "d1-DB"),
  ],
);
