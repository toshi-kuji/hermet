# 3-8. RPC entrypoints — functions exported with `#[wasm_bindgen]` become RPC methods

> **Stability:** `experimental` | **Since:** as of 0.8.7 the README explicitly calls it "experimental support" | **Related features:** none

This section explains how the RPC entry point is put together. How to write clients, code generation from WIT, and the details of passing types are covered in [5-9 Workers RPC](../part5-bindings/5-09-workers-rpc.md).

## In three lines
- When you export a function in Rust, as in `#[wasm_bindgen] pub async fn add(...)`, `worker-build` finds it and makes it **an RPC method of the default entrypoint**.
- Other Workers can call it through a Service binding, as in `env.SERVER.add(1, 2)`.
- It is experimental, though. The README lists argument and return types, class instances, and passing stubs as "unsupported or untested."

## An analogy
If fetch is the shop's front door, RPC is **the internal phone line at the back**. Staff from the same company (other Workers) can ask directly, "give me `add` with 1 and 2," without writing an HTTP letter (a request) each time.

An internal phone call (RPC) is simply quicker than passing notes around (fetch).

## How it works

### `worker-build` picks up the exports
Recall the shim from 3-1. `worker-build` (`generate_handlers` in `worker-build/src/main.rs`) reads every `export function …` / `export async function …` in the `index.js` that wasm-bindgen produced and sorts them by name:

| Export name | What the shim does |
|---|---|
| `fetch` / `queue` / `scheduled` / `email` / `connect` | Wires it as a handler, adding `this.env` and `this.ctx` |
| `__wbg_reset_state` / `__worker_init_state` | Ignored (internal) |
| **Anything else** | `Entrypoint.prototype.<name> = exports.<name>;` |

So an ordinary function exported with `#[wasm_bindgen]` is attached as is, **as a method of the default `WorkerEntrypoint` class**. Workers RPC lets other Workers call methods of a `WorkerEntrypoint`, so this is all it takes to have an RPC server.

```js
// Roughly the shim worker-build generates (excerpt)
class Entrypoint extends WorkerEntrypoint {}

Entrypoint.prototype.fetch = function fetch (arg) {
  return exports.fetch.call(this, arg, this.env, this.ctx);
};
Entrypoint.prototype.add = exports.add;   // ← becomes an RPC method
```

### Configuration on the calling side
Declare a Service binding in the calling Worker's `wrangler.toml` (from `examples/rpc-client/wrangler.toml`):

```toml
services = [
  { binding = "SERVER", service = "rust-rpc-server" }
]
```

## In JS / in Rust

```js
// JS server
import { WorkerEntrypoint } from "cloudflare:workers";

export default class extends WorkerEntrypoint {
  async fetch(request) {
    return new Response("Hello World");
  }
  async add(a, b) {
    return a + b;
  }
}
```

```rust
// Rust server (examples/rpc-server/src/lib.rs as is)
use wasm_bindgen::prelude::wasm_bindgen;
use worker::*;

#[event(fetch)]
async fn main(_req: Request, _env: Env, _ctx: Context) -> Result<Response> {
    Response::ok("Hello World")
}

#[wasm_bindgen]
pub async fn add(a: u32, b: u32) -> u32 {
    a + b
}
```

The official example's `Cargo.toml` depends only on `worker`. `use worker::*;` brings in `worker::wasm_bindgen` (a re-export), so it works without a direct `wasm_bindgen` dependency.

## Try it (code)

The simplest pairing: a JS Worker calling Rust RPC.

**Server (Rust, `rust-rpc-server`)**: add one method that returns a string to the `add` above.

```rust
use wasm_bindgen::prelude::wasm_bindgen;
use worker::*;

#[event(fetch)]
async fn main(_req: Request, _env: Env, _ctx: Context) -> Result<Response> {
    Response::ok("This is the RPC server")
}

#[wasm_bindgen]
pub async fn add(a: u32, b: u32) -> u32 {
    a + b
}

#[wasm_bindgen]
pub fn greet(name: String) -> String {
    format!("Hello, {name}!")
}
```

**Client (JS)**:

```js
export default {
  async fetch(request, env) {
    const sum = await env.SERVER.add(1, 2);
    const msg = await env.SERVER.greet("you");
    return new Response(`${sum} / ${msg}`);
  },
};
```

Writing the calling side in Rust takes more work: you either write wasm-bindgen bindings by hand or generate them with `worker-codegen` from WIT (a small interface-description language). `examples/rpc-client` shows how: it converts with `env.service("SERVER")?.into()` into the generated type and calls `service.add(1, 2).await?`. The README says this code generation is **pre-alpha and primitive types only**; see [5-9](../part5-bindings/5-09-workers-rpc.md) for details.

## What Rust cannot do, and pitfalls

- **A Rust RPC function receives neither `env` nor `ctx`.** The shim attaches non-handler exports as is, with `Entrypoint.prototype.add = exports.add;`, so the Rust function receives only the arguments the caller passed. No way to use bindings such as KV inside an RPC method could be found in the 0.8.7 mechanism.
- **Clashing names are treated as handlers.** If you export a function named `fetch` / `queue` / `scheduled` / `email` / `connect` with `#[wasm_bindgen]`, `worker-build` wires it as a handler. Give RPC methods other names.
- **Usable types depend on wasm-bindgen.** Arguments and return values must be types that wasm-bindgen can exchange with JS (numbers, `String`, `bool`, `JsValue`, and so on). To pass a struct you have to do it by hand, for example receive a `JsValue` and convert it with `serde-wasm-bindgen`. The README also says "function arguments and return values, class instances, and passing stubs are unsupported or untested."
- **Methods only appear on the default entrypoint.** Defining several named classes such as `export class Admin extends WorkerEntrypoint`, as in JS, is not available even in 0.9.0. `#[event(fetch, entrypoint = "Name")]` is in progress in PR #1079 (Draft) and **is not in 0.9.0 yet** ([10-3](../part10-ecosystem/10-3-in-flight-features.md)).
- **Every `#[wasm_bindgen]` export is public.** A function you exported for internal use also becomes a method that any Worker with a Service binding can call. Choose what you export.
- **The old shim behaves differently.** The old shim used with `--no-panic-recovery` / `CUSTOM_SHIM` (`shim-legacy.js`) attaches exports to `Entrypoint.prototype` in bulk, excluding some type names. If you use RPC, the default shim is recommended.
- **RPC on Durable Objects is a separate route.** A DO stub can be turned into an RPC type with `Stub::into_rpc::<T>()` ([3-7](3-7-durable-object.md) / [5-6](../part5-bindings/5-06-durable-objects.md)).

## Summary
- `worker-build` turns functions exported with `#[wasm_bindgen]` into methods of the default `WorkerEntrypoint`. That is a Rust RPC server.
- Callers use a Service binding: `env.SERVER.add(...)`. Calling from Rust means hand-written bindings or WIT codegen (pre-alpha).
- It is experimental, with quirks: no `env` / `ctx`, limited types, no named entrypoints.
- More in 5-9. That wraps up Part 3; next up is HTTP in depth.

---
[← Previous: 3-7. `#[durable_object]`](3-7-durable-object.md) | [Contents](../../README.md) | [Next: 4-1. Request and Response →](../part4-http/4-1-request-response.md)

<sub>The samples were written against the sources of worker 0.8.7 and 0.9.0; they were not built in this environment.</sub>
