# 3-6. Inbound `connect()` TCP / UDP handlers — accepting TCP connections and UDP with `#[event(connect)]`

> **Stability:** `stable` (the emscripten + Tokio path is `experimental`) | **Since:** 0.8.6 (PR #1041). `Socket::handle_as_node_connection` and `connect` on Durable Objects arrived in 0.8.7. UDP (`#[event(connect(udp))]`) arrived in 0.9.0 (PR #1073; the runtime needs the `experimental` compatibility flag) | **Related features:** none (the emscripten path uses `experimental_tokio`)

## In four lines
- An `async fn` marked `#[event(connect)]` receives **TCP connections opened to the Worker from outside**, one at a time. This is raw TCP, not HTTP.
- It takes three arguments: `Socket`, `Env`, and `Context`. `Socket` implements tokio's `AsyncRead` / `AsyncWrite`, so you read and write with the usual `read` / `write_all`.
- **When the handler returns, the connection closes.** Returning `Err` closes only that connection (the Promise rejects; since 0.9.0 queue and email handlers behave the same way).
- Since 0.9.0 you can **receive UDP** too. With `#[event(connect(udp))]` you get a `UdpSocket` and exchange datagrams one at a time with `recv()` / `send()`.

## An analogy
Think of a phone call. HTTP (fetch) is like leaving a voicemail and getting one reply back. TCP is **a call that stays connected**: the other side talks, you listen, you talk back, and this goes on until someone hangs up.

The `#[event(connect)]` handler is the person who picked up the phone. Returning from the handler is the same as hanging up, so you must not return until the conversation is over.

## How it works

### How it differs from outbound TCP
Opening a TCP connection from a Worker to an outside server (**outbound**) is covered in [4-7 TCP sockets](../part4-http/4-7-tcp-sockets.md). This section is the reverse: a handler that accepts connections made **to the Worker from outside** (**inbound**). Both use the same `worker::Socket` type.

### wrangler configuration
Declare the port to listen on with `[[connect]]` in `wrangler.toml` (from the official example `examples/tcp-socket/wrangler.toml`):

```toml
name = "tcp-socket-on-workers"
main = "build/index.js"
compatibility_date = "2025-01-01"

[build]
command = "cargo install \"worker-build@^0.9\" && worker-build --release"

[[connect]]
protocol = "tcp"
port = 5432
```

An **ordinary `worker-build --release`** (`wasm32-unknown-unknown`) is enough. The test Worker (`test/`) runs `#[event(connect)]` with the same ordinary build. Which Cloudflare plans support this feature, and to what extent, could not be confirmed from the official docs in this environment; check the [TCP Sockets page](https://developers.cloudflare.com/workers/runtime-apis/tcp-sockets/).

### What the macro does (`worker-macros/src/event.rs`)
1. **Validation**: the function must be `async` with three arguments. Otherwise compilation stops with messages such as ``the `connect` handler must be an async function``.
2. Your function is renamed to `<name>_connect_glue`.
3. `mod _worker_connect` exports `connect(socket: worker_sys::Socket, env: Env, ctx: worker_sys::Context)` for JS.
4. The body looks roughly like this:

```rust
// Roughly what the macro expands to (excerpt)
let ctx = worker::Context::new(ctx);
// A failed connection rejects, closing only that socket.
match ::worker::FromSocket::from_raw(socket) {
    Ok(socket) => match my_connect_glue(socket, env, ctx).await {
        Ok(()) => Ok(JsValue::UNDEFINED),
        Err(e) => Err(JsValue::from(e)),
    },
    Err(err) => Err(js_sys::Error::new(&format!("Error converting socket: {err}")).into()),
}
```

As the source comment says, **a failure rejects that connection's Promise and closes only that one connection**.

### Types you can use
- The first argument is a type that implements `FromSocket`: `worker::Socket` (the usual choice) or `worker_sys::Socket` (the raw JS object).
- The return type is `Result<(), E>`, where `E` converts with `JsValue::from(e)`. `worker::Error` works because `From<Error> for JsValue` exists.

### What `Socket` can do (`worker/src/socket.rs`)
- It implements `tokio::io::AsyncRead` / `AsyncWrite`, so `read`, `read_exact`, `write_all`, and `flush` from `tokio::io::AsyncReadExt` / `AsyncWriteExt` work.
- `close().await`: forcibly closes both directions.
- `closed().await`: resolves when the socket closes, `Err` on error.
- `opened().await`: returns `SocketInfo { remote_address, local_address }`. What these contain for an inbound connection could not be confirmed from the source.

To use `AsyncReadExt` and friends, add `tokio` as a dependency (`io-util` feature). `worker` itself only uses tokio without a runtime (`default-features = false`), so, as 2-2 explains, **no Tokio runtime is running** ([the async model](../part2-runtime/2-2-async.md)).

## In JS / in Rust

The `worker-build` shim wires it up as `Entrypoint.prototype.connect = function connect(arg) { return exports.connect.call(this, arg, this.env, this.ctx); }`, which shows that the runtime calls `connect(socket)` on the `WorkerEntrypoint`. In JS it looks roughly like this (the official JS docs could not be checked from this environment, so treat the shape as a reference only):

```js
// JS (reference)
import { WorkerEntrypoint } from "cloudflare:workers";

export default class extends WorkerEntrypoint {
  async connect(socket) {
    const reader = socket.readable.getReader();
    const writer = socket.writable.getWriter();
    const { value } = await reader.read();
    if (value) await writer.write(value);
  }
}
```

```rust
// Rust (a slightly shortened examples/tcp-socket)
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use worker::*;

#[event(connect)]
async fn connect(mut socket: Socket, _env: Env, _ctx: Context) -> Result<()> {
    let mut buf = vec![0u8; 512];
    let n = socket.read(&mut buf).await?;
    socket.write_all(&buf[..n]).await?;
    socket.flush().await?;
    Ok(())
}
```

`?` turns a `std::io::Error` into a `worker::Error` thanks to `From<std::io::Error> for Error`.

## Try it (code)

An echo server that reads one line at a time and sends it back in upper case. `quit` disconnects. Add `tokio = { version = "1", default-features = false, features = ["io-util"] }` to `Cargo.toml`.

```rust
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use worker::*;

// Number of connections this Wasm instance has accepted (reset when it is reinitialized)
static CONNECTIONS: AtomicUsize = AtomicUsize::new(0);

#[event(connect)]
async fn connect(socket: Socket, _env: Env, _ctx: Context) -> Result<()> {
    let n = CONNECTIONS.fetch_add(1, Ordering::Relaxed) + 1;
    console_log!("connection #{n}");

    let (reader, mut writer) = tokio::io::split(socket);
    writer.write_all(b"hello! type lines, `quit` to leave\n").await?;

    let mut lines = BufReader::new(reader).lines();
    while let Some(line) = lines.next_line().await? {
        if line.trim() == "quit" {
            writer.write_all(b"bye\n").await?;
            break;
        }
        writer.write_all(line.to_uppercase().as_bytes()).await?;
        writer.write_all(b"\n").await?;
    }

    // Flush anything left before returning
    writer.flush().await?;
    Ok(())
}
```

Points to note:
- **The connection closes the moment the handler returns.** That is why the `while` loop waits until the conversation is over. If you hand the work to `spawn_local` and return early, the call is cut off.
- `flush()` before returning. 0.8.6 includes a fix for "closing with pending writes fails" (PR #1054), but flushing explicitly is the safe choice.
- `tokio::io::split` is a runtime-free splitting helper from tokio's `io-util`.

### Trying it locally
The tests (`test/tests/mf-socket.ts`) pass `triggers: [{ type: "connect", protocol: "tcp", port: 0 }]` to Miniflare and open connections with `mf.dispatchConnect()`. Using `nc` against `wrangler dev` is shown in the emscripten example (`nc 127.0.0.1 7000`).

## The other path: emscripten + Tokio (0.8.7, experimental)

With `worker-build --emscripten` (added in 0.8.7, see [2-1](../part2-runtime/2-1-worker-build.md)) you can accept inbound connections with **a real Tokio `TcpListener`**. The example `examples/emscripten-incoming-tcp` shows how, and its README says **"Experimental Preview"**. It needs quite a few things:

| Item | Details |
|---|---|
| Target | `wasm32-unknown-emscripten` (a **bin**, not a `cdylib`; an empty `fn main() {}` in `src/main.rs`) |
| Toolchain | The example's `rust-toolchain.toml` uses `beta` |
| Build | `worker-build --emscripten --release` |
| Feature | `worker = { features = ["experimental_tokio"] }` (has no effect without `--emscripten`) |
| Patched dependencies | The example replaces tokio / tokio-macros / mio / libc with patched versions via `[patch]` (waiting on unmerged upstream PRs) |
| wrangler | `compatibility_flags = ["new_module_registry"]` and `[[connect]]` |

How it works:

- When built for emscripten with `experimental_tokio`, a `#[event(connect)]` handler runs on **its own Tokio event loop for each call** (`Tokio::Isolated` in `worker-macros/src/async_export.rs`).
- Calling `Socket::handle_as_node_connection().await` hands the inbound socket to a Node-style server listening on that port (for example a Tokio `TcpListener`) and waits until the connection closes. Under the hood it is `handleAsNodeConnection` from `cloudflare:node`.
- Because the example wants a single listener, it exports `connect` with a raw `#[wasm_bindgen(experimental_tokio)]` instead of `#[event(connect)]` and keeps the listener and the accept loop on a shared event loop. Each connection is moved to its own loop with `wasm_bindgen_futures::tokio::schedule_isolated`.

This is advanced territory. The ordinary `#[event(connect)]` is enough to start with.

## What Rust cannot do, and pitfalls

- **Returning early from the handler closes the connection.** The same goes for `handle_as_node_connection`; the docs for `DurableObject::connect` also say "do not spawn or return early; await to the end."
- **`Err` rejects the Promise.** Up to 0.8.7 only queue and email panicked instead; 0.9.0 made them consistent. Error types other than `worker::Error` (such as `anyhow::Error`) can be returned (0.9.0+). However, the tests (`test/tests/socket.spec.ts`) skip a case with the note "some workerd versions treat a rejected connect handler as fatal (needs cloudflare/workerd#7518)". On an older runtime one failure may affect the whole instance, so it is safer to handle errors inside the handler and return `Ok(())`.
- **There is no Tokio runtime (in the ordinary build).** `tokio::spawn` and `tokio::net` are unavailable. Only runtime-free pieces such as `AsyncReadExt` work.
- **One connect handler for TCP and one for UDP.** The JS `connect` that worker-build generates looks at the socket's `protocol` and dispatches (`udp` goes to the UDP handler, everything else to the TCP handler; if only one is defined, the other gets a `TypeError`). How to dispatch several ports with the same protocol could not be confirmed from the source.
- **The old shim does not wire it.** The old shim used with `--no-panic-recovery` / `CUSTOM_SHIM` only wires fetch / queue / scheduled (see the sidebar in 3-4).
- **Durable Objects can accept TCP too (0.8.7+).** The `DurableObject` trait has `connect(&self, socket: Socket)`, and a Worker can open TCP to a DO with `Stub::connect("host:port")`. See [3-7](3-7-durable-object.md) and [5-6](../part5-bindings/5-06-durable-objects.md).

## Receiving UDP (0.9.0+)

0.9.0 added `#[event(connect(udp))]`. For TCP, the existing `#[event(connect)]` still works, and you can also write `#[event(connect(tcp))]` explicitly.

```toml
# wrangler.toml (from examples/udp-socket)
compatibility_date = "2026-09-23"
compatibility_flags = ["experimental"]   # receiving UDP is still experimental

[[connect]]
protocol = "udp"
port = 5432
```

```rust
use worker::*;

// Called for each UDP "flow" (exchanges with the same peer). An echo that sends each datagram back
#[event(connect(udp))]
async fn connect_udp(mut socket: UdpSocket, _env: Env, _ctx: Context) -> Result<()> {
    while let Some(datagram) = socket.recv().await? {
        socket.send(&datagram).await?;
    }
    Ok(())
}
```

| API | Details |
|---|---|
| `recv().await` → `Result<Option<Vec<u8>>>` | One datagram. `None` when the flow ends |
| `send(data).await` | Sends one datagram |
| `split()` → `(&mut UdpSocketReceiver, &mut UdpSocketSender)` | For waiting on receive and send at the same time (`recv` and `send` both take `&mut self`, so they cannot be called concurrently otherwise) |
| `close()` / `closed()` / `opened()` | Same as TCP's `Socket` |

Differences from TCP:

- **One datagram at a time, not a stream.** One `recv()` returns one whole datagram. `AsyncRead` / `AsyncWrite` are not implemented.
- **UDP arriving at the TCP handler (or the reverse) is an error.** The types catch the mix-up.
- The function name is up to you. The macro decides the JS-side name (`connect_udp`).

## Sidebar: no UDP yet (up to 0.8.7)

The 0.8.7 macro cannot parse forms like `connect(udp)`, so writing it is a compile error. Use 0.9.0 or later for UDP.

## Summary
- `#[event(connect)]` is available since 0.8.6. It works with the ordinary build, and `[[connect]]` sets the port.
- `Socket` is tokio's `AsyncRead` / `AsyncWrite`. Add tokio's `io-util` to read and write.
- The handler finishing means hanging up. Await to the end and flush before returning.
- The emscripten + Tokio path is experimental. UDP can be received with `#[event(connect(udp))]` since 0.9.0, but the runtime needs the `experimental` flag. These are very new features, so be careful.

---
[← Previous: 3-5. Email Workers](3-5-email.md) | [Contents](../../README.md) | [Next: 3-7. `#[durable_object]` →](3-7-durable-object.md)

<sub>The samples were written against the sources of worker 0.8.7 and 0.9.0 (the UDP section); they were not built in this environment.</sub>
