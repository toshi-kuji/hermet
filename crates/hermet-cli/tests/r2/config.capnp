# For run.sh: worker.js with its R2 binding served by src/dev/r2.js (copied next to this file), as hermet dev wires it.
using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [
    (name = "site", worker = (modules = [(name = "worker.js", esModule = embed "worker.js")], compatibilityDate = "2026-11-13",
      bindings = [(name = "BUCKET", r2Bucket = "r2-BUCKET"), (name = "ADMIN", service = "r2-BUCKET")])),
    (name = "r2-BUCKET", worker = (modules = [(name = "r2.js", esModule = embed "r2.js")], compatibilityDate = "2026-11-01",
      durableObjectNamespaces = [(className = "Bucket", uniqueKey = "r2-BUCKET", enableSql = true)], durableObjectStorage = (localDisk = "state"),
      bindings = [(name = "BUCKET", durableObjectNamespace = "Bucket")])),
    (name = "state", disk = (path = "state", writable = true)),
  ],
  sockets = [(name = "http", address = "127.0.0.1:8794", http = (), service = "site")],
);
