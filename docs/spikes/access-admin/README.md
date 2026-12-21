# Cloudflare Access and a separate admin Worker

PR 0 for [#136](https://github.com/toshi-kuji/hermet/issues/136) and
[#389](https://github.com/toshi-kuji/hermet/issues/389), against Hermet `ea006d8`.
This standalone experiment adds no Hermet API. It separates two questions.
Can Rust read the identity for this request? Can another Worker call a named
Rust handler without giving it an HTTP route?

See the [follow-up edge measurements](edge.md) for the signed-in and
service token tests. **With Static Assets attached the tested Worker lost
Access context even on a dynamic path.**

## Initial results

| Environment | Request | Observed |
| --- | --- | --- |
| Local Wrangler, `access.dev` | Matching synthetic audience and email, Rust caller to named Rust handler | 200, `named-fetch` |
| Local workerd | Same fixture through the local identity service | 200, `named-fetch` |
| Local workerd | No context, wrong audience, audience alone, no email, failed identity lookup, or another user | 403 in all six cases, even with the expected email in a request header |
| Local workerd and deployed workers.dev | Public Worker at `/`, `/Operations`, `/admin` | 404, `public` on each |
| Deployed workers.dev | Caller at `/` without Access | 403, `denied` |
| Deployed workers.dev | Fixed binding self-test at `/check-binding` on the caller | 200, `binding-ok` |

The deployed test used two temporary Workers with previews disabled. The caller's
`OPERATIONS` service binding selected the public Worker's `Operations` entrypoint.
The self-test checked a constant response. It accepted no operation or destination
from the visitor. It exercised the transport independently of Access. Neither
Worker had real admin operations or application data. Both were deleted and
the scripts list was checked afterwards. No real sign-in took place.

## What this means for #136

The [pinned workers-rs revision](https://github.com/cloudflare/workers-rs/commit/123b3a7023db1cea8768c93561eb459d6f273bf0)
exposes the JS context through `Context::as_ref()`. The probe uses reflection
to read `ctx.access.aud` and calls `getIdentity()` with its receiver intact.
A small internal adapter suffices while there is no typed Access accessor.
The email comparison is a test sentinel. A real policy must check the expected
application audience and require the identity fields it uses. Keep this
request-scoped identity independent of Member and Session.

[Cloudflare's Access documentation](https://developers.cloudflare.com/workers/configuration/cloudflare-access/)
distinguishes Worker protection across hostnames from protection of a specific
host or path. Prefer Worker protection for a dedicated admin Worker. For a
mixed site, account for every alternate hostname and path. Browser identities
can expose email, name and groups. Non-browser WARP requests may supply only
the audience. Deny operations that require a person when the identity is missing.
Do not infer a person from a service token or trust an email header.

### Static files can bypass a Worker check

With no Access policy and no identity, local Wrangler gave these results.

| Static Assets setting | /private (private.html) | /probe.txt | /missing |
| --- | --- | --- | --- |
| `run_worker_first = false` | 200 | 200 | 403 |
| `run_worker_first = true` | 403 | 403 | 403 |

This measures the position of a check **inside** the Worker. It says nothing
about whether upstream Access covers those assets. Hermet currently rejects
`run_worker_first` in `check_wrangler_assets` because the Gate would return
404 for public files. Keep protected material out of public assets and
prerendered output until upstream coverage is established. Reject unsafe
configurations at build time. Do not just flip the flag.

### Local development

Wrangler's `access.dev` works. Hermet dev starts workerd directly. The pinned
workerd requires `--experimental` for `accessBlobHeader`. The test-only header
can be supplied by anyone who can reach this local socket. Never expose it in
Hermet dev or production. Investigate an explicit local fixture set inside
the development entrypoint and deny by default.

## What this means for #389

`Env::service().fetch()` and the named fetch export in
[workers-rs #1079](https://github.com/cloudflare/workers-rs/pull/1079) work
with an explicit service binding. This path does not require the typed RPC
proposal in [#1207](https://github.com/cloudflare/workers-rs/pull/1207).
The small JS bridge wraps wasm-bindgen output. This does not test Hermet's
packaging or arbitrary RPC methods.

A named entrypoint selects a handler independently of the URL. It does not
authenticate the original user or prove the caller is unique. Review all
bindings and same-Worker calls through `ctx.exports`. Enforce authorization
before sending a narrowly defined operation. Never proxy arbitrary public
requests to the binding.

## Decision after the edge checks

See the [JWT probe](jwt/README.md) for the alternative tested with Static Assets.

- Keep #136 fail-closed. An Access login can succeed while the Worker sees
  no identity. Resolve the Static Assets case before committing to a
  context-only API. WARP remains untested on a registered device.
- The named fetch transport for #389 passed the routing checks. This alone
  does not authorize operations. Keep the identity boundary and per-operation
  authorization as prerequisites for real admin operations.
- Repeat with actual Hermet packaging and the development server before
  shipping.

## Reproduce locally

Run from this directory on a POSIX host with Rust, Node, npm and Python 3.
Use free loopback ports 18565–18567. The Cargo package is its own workspace.
Do not deploy the local fixtures.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
tools=$(mktemp -d)
npm install --prefix "$tools" wrangler@4.176.0 workerd@1.20261216.1
PATH="$tools/node_modules/.bin:$PATH" python3 test.py
```

The script builds the Wasm module, runs the direct workerd cases, then runs
Wrangler with two Workers and both static routing orders. It does not deploy.
