# For run.sh: worker.js with a Workers AI binding answered by src/dev/ai.js (copied next to this file), as hermet dev wires it.
using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [
    (name = "site", worker = (modules = [(name = "worker.js", esModule = embed "worker.js")], compatibilityDate = "2026-11-13",
      bindings = [(name = "AI", wrapped = (moduleName = "cloudflare-internal:ai-api", innerBindings = [(name = "fetcher", service = "ai")]))])),
    (name = "ai", worker = (modules = [(name = "ai.js", esModule = embed "ai.js")], compatibilityDate = "2026-11-13",
      bindings = [(name = "ANSWERS", json = embed "ai.json"), (name = "FILE img/cat.bin", data = embed "cat.bin")])),
  ],
  sockets = [(name = "http", address = "127.0.0.1:8786", http = (), service = "site")],
);
