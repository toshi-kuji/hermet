# 3-7. `#[durable_object]` — the handler entry points of a Durable Object (overview)

> **Stability:** `stable` | **Since:** the current "attach to a struct" form since 0.6.0 (PR #675). The `connect` handler since 0.8.7 | **Related features:** none

This section is only a **quick introduction** to Durable Objects as a handler entry point. Storage, SQLite, alarms, WebSockets, `blockConcurrencyWhile`, and the other real-world topics are covered in depth in [5-6 Durable Objects](../part5-bindings/5-06-durable-objects.md).

## In three lines
- A Durable Object (DO) is "a small, stateful Worker of which exactly one exists per name." In Rust you put **`#[durable_object]` on a struct** and implement the **`DurableObject` trait**.
- Each trait method (`fetch`, `alarm`, the `websocket_*` methods, `connect`) becomes one of the DO's handlers.
- It is a separate mechanism from `#[event(...)]`. The macro exports the struct as a JS class, and `worker-build` picks it up.

## An analogy
Think of a photo booth that keeps its own data (the photos taken, its settings). If you ask for "the machine at the back of the second floor," you reach **the same machine** every time. A DO is like that: call it by name and you meet the same single instance from anywhere in the world, and it keeps its own memory (storage).

If an ordinary Worker (a fetch handler) is a receptionist who appears on the spot and disappears afterwards, a DO is the clerk who always sits at the same desk.

## How it works

### The `DurableObject` trait (`worker/src/durable.rs`)

| Method | Required? | In JS | Called when |
|---|---|---|---|
| `fn new(state: State, env: Env) -> Self` | Required | `constructor(ctx, env)` | The DO is created. **Synchronous** (there is no async constructor) |
| `async fn fetch(&self, req: Request) -> Result<Response>` | Required | `fetch(request)` | A stub fetches it |
| `async fn alarm(&self) -> Result<Response>` | Optional | `alarm()` | The alarm time arrives |
| `async fn websocket_message(&self, ws, message) -> Result<()>` | Optional | `webSocketMessage(ws, message)` | A WebSocket message arrives |
| `async fn websocket_close(&self, ws, code, reason, was_clean) -> Result<()>` | Optional | `webSocketClose(...)` | A WebSocket closes |
| `async fn websocket_error(&self, ws, error) -> Result<()>` | Optional | `webSocketError(ws, error)` | A WebSocket error occurs |
| `async fn connect(&self, socket: Socket) -> Result<()>` | Optional (0.8.7+) | `connect(socket)` | TCP is connected with `Stub::connect` |

The optional methods have a default implementation that logs `console_error!("… not implemented")` and then **panics** with `unimplemented!()` if they are called without being implemented.

Every method takes `&self`, so to change internal values use interior-mutability types such as `Cell` / `RefCell`.

### Macro arguments (`worker-macros/src/durable_object.rs`)

| Form | Methods exported |
|---|---|
| `#[durable_object]` (no argument) | All (constructor, fetch, alarm, the three WebSocket methods, connect) |
| `#[durable_object(fetch)]` | constructor and fetch only |
| `#[durable_object(alarm)]` | constructor, fetch, alarm |
| `#[durable_object(websocket)]` | constructor, fetch, `webSocketMessage` / `webSocketClose` / `webSocketError` |
| `#[durable_object(connect)]` | constructor, fetch, connect |

Narrowing with an argument reduces the generated JS and Wasm, so the size gets smaller (the macro's docs say so too). **Only one argument is allowed**, so if you need both alarm and WebSocket, use no argument. Any other name fails with `must have either 'fetch', 'alarm', 'websocket' or 'connect' attribute`.

Roughly, the macro does this:

1. Keeps the struct as is and implements a marker trait, `has_durable_object_attribute` (the `DurableObject` trait requires it, so **without the macro you cannot implement the trait**).
2. Exports the struct as a JS class with `#[wasm_bindgen]`.
3. Generates glue from the JS-named methods to the trait methods, such as `constructor` → `DurableObject::new` and `fetch` → `DurableObject::fetch`.

`worker-build` finds `export class …` in the build output and re-exports it at the end of the shim, as in `export const Counter = new Proxy(exports.Counter, classProxyHooks);`. This Proxy recreates the DO instance when a panic causes the Wasm to be recreated ([2-5](../part2-runtime/2-5-panic-and-errors.md)).

## In JS / in Rust

```js
// JS
import { DurableObject } from "cloudflare:workers";

export class Counter extends DurableObject {
  async fetch(request) {
    let n = (await this.ctx.storage.get("count")) ?? 0;
    await this.ctx.storage.put("count", ++n);
    return new Response(`${n}`);
  }
}
```

```rust
// Rust (just the DO part of "Try it" below)
#[durable_object(fetch)]
pub struct Counter {
    state: State,
}

impl DurableObject for Counter {
    fn new(state: State, _env: Env) -> Self {
        Self { state }
    }

    async fn fetch(&self, _req: Request) -> Result<Response> {
        let n = self.state.storage().get::<u64>("count").await?.unwrap_or(0) + 1;
        self.state.storage().put("count", n).await?;
        Response::ok(n.to_string())
    }
}
```

## Try it (code)

An example that keeps a separate counter per path. `wrangler.toml`:

```toml
[durable_objects]
bindings = [{ name = "COUNTER", class_name = "Counter" }]

[[migrations]]
tag = "v1"
new_sqlite_classes = ["Counter"]
```

```rust
use std::cell::Cell;
use worker::*;

#[durable_object(fetch)]
pub struct Counter {
    state: State,
    cached: Cell<Option<u64>>,
}

impl DurableObject for Counter {
    fn new(state: State, _env: Env) -> Self {
        Self { state, cached: Cell::new(None) }
    }

    async fn fetch(&self, _req: Request) -> Result<Response> {
        let current = match self.cached.get() {
            Some(n) => n,
            None => self.state.storage().get::<u64>("count").await?.unwrap_or(0),
        };
        let next = current + 1;
        self.state.storage().put("count", next).await?;
        self.cached.set(Some(next));
        Response::ok(format!("visit number {next}"))
    }
}

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let name = req.path();
    let stub = env.durable_object("COUNTER")?.id_from_name(&name)?.get_stub()?;
    // A fetch to a DO needs a URL. Any URL works
    stub.fetch_with_str("https://counter.local/").await
}
```

`/a` and `/b` are counted separately. Passing the same name to `id_from_name` reaches the same DO every time.

## What Rust cannot do, and pitfalls

- **`#[durable_object]` goes on the struct.** Before 0.6.0 it was also placed on the `impl` block; doing that now is an error saying it is no longer needed on the `impl` block.
- **`new` is synchronous.** For async initialization, call `State::block_concurrency_while` (0.8.6+) inside `new` (without awaiting it). See [5-6](../part5-bindings/5-06-durable-objects.md).
- **Calling a handler you did not implement panics.** Watch out for cases such as setting an alarm without implementing `alarm`.
- **When building with `--panic-unwind`.** The test Worker (`test/src/counter.rs`) wraps `Cell` in `AssertUnwindSafe`. An unwind build can demand unwind safety in places, so see [2-5](../part2-runtime/2-5-panic-and-errors.md) and [5-6](../part5-bindings/5-06-durable-objects.md).
- **Connecting to a DO over TCP (0.8.7+).** `Stub::connect("host:port")` returns a `Socket`, and the DO's `connect` handler receives it. Inbound TCP is covered in [3-6](3-6-connect-tcp.md).
- **RPC methods on a DO.** There is a way to treat it as a JS RPC stub with `Stub::into_rpc::<T>()`, but you have to write the types yourself with wasm-bindgen. See [5-9 Workers RPC](../part5-bindings/5-09-workers-rpc.md).

## Summary
- A DO = `#[durable_object]` on a struct + the `DurableObject` trait. `new` and `fetch` are required; the rest are optional.
- Macro arguments (`fetch` / `alarm` / `websocket` / `connect`) narrow what is exported. No argument exports everything.
- `worker-build` wraps it in a Proxy and takes care of recreating it after a panic.
- More in 5-6. This was just a preview.

---
[← Previous: 3-6. Inbound `connect()` TCP handler](3-6-connect-tcp.md) | [Contents](../../README.md) | [Next: 3-8. RPC entrypoints →](3-8-rpc-entrypoint.md)

<sub>The samples were written against the source of worker 0.8.7, and the changes relevant to this section were checked in the 0.9.0 diff (`v0.8.7..v0.9.0`); they were not built in this environment.</sub>
