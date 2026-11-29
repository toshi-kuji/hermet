# For run.sh: worker.js with its KV binding served by src/dev/kv.js (copied next to this file), as hermet dev wires it.
using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [
    (name = "site", worker = (modules = [(name = "worker.js", esModule = embed "worker.js")], compatibilityDate = "2026-11-13",
      bindings = [(name = "KV", kvNamespace = "kv-KV")])),
    (name = "kv-KV", worker = (modules = [(name = "kv.js", esModule = embed "kv.js")], compatibilityDate = "2026-11-01",
      durableObjectNamespaces = [(className = "Namespace", uniqueKey = "kv-KV", enableSql = true)], durableObjectStorage = (localDisk = "state"),
      bindings = [(name = "NAMESPACE", durableObjectNamespace = "Namespace")])),
    (name = "state", disk = (path = "state", writable = true)),
  ],
  sockets = [(name = "http", address = "127.0.0.1:8790", http = (), service = "site")],
);
