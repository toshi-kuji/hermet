# For run.sh: worker.js with its Rate Limiting bindings made by src/dev/ratelimit.js (copied next to this file), as hermet dev wires them.
using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [
    (name = "site", worker = (modules = [(name = "worker.js", esModule = embed "worker.js")], compatibilityDate = "2026-11-13",
      bindings = [
        (name = "MINUTE", wrapped = (moduleName = "hermet-dev:ratelimit", innerBindings = [(name = "NAME", text = "MINUTE"), (name = "RULES", json = "{\"name\":\"MINUTE\",\"namespace_id\":\"1001\",\"simple\":{\"limit\":2,\"period\":60}}")])),
        (name = "TEN", wrapped = (moduleName = "hermet-dev:ratelimit", innerBindings = [(name = "NAME", text = "TEN"), (name = "RULES", json = "{\"name\":\"TEN\",\"namespace_id\":\"1001\",\"simple\":{\"limit\":2,\"period\":10}}")])),
        (name = "MINUTE_TOO", wrapped = (moduleName = "hermet-dev:ratelimit", innerBindings = [(name = "NAME", text = "MINUTE_TOO"), (name = "RULES", json = "{\"name\":\"MINUTE_TOO\",\"namespace_id\":\"1001\",\"simple\":{\"limit\":2,\"period\":60}}")])),
        (name = "OTHER", wrapped = (moduleName = "hermet-dev:ratelimit", innerBindings = [(name = "NAME", text = "OTHER"), (name = "RULES", json = "{\"name\":\"OTHER\",\"namespace_id\":\"1002\",\"simple\":{\"limit\":2,\"period\":60}}")])),
      ])),
  ],
  sockets = [(name = "http", address = "127.0.0.1:8789", http = (), service = "site")],
  extensions = [(modules = [(name = "hermet-dev:ratelimit", internal = true, esModule = embed "ratelimit.js")])],
);
