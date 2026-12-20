# Access and service bindings on Cloudflare

These checks used disposable Workers with compatibility date `2026-11-13`.
No Hermet site was deployed. The named handler used the Rust fixture in
this directory. The Access tests used a small JS handler to measure the
runtime independently of the Rust adapter. A person signed in through
Cloudflare's account member identity provider. The test applications
allowed one email address. Separate Service Auth applications allowed only
a temporary service token.

## Which requests reach the handler?

| Deployment and application | Signed-out result |
| --- | --- |
| Worker protection, workers.dev and version preview | 302 to Access on both |
| Host/path protection, workers.dev at /check and /check/a | 302 to Access |
| Same path on the version preview with only hostname/path protection | 200, no audience or identity |
| Static file under /check, no Access | 200 on workers.dev and preview |
| Same file, Worker protection | 302 to Access on both |
| Same file, workers.dev path protection | 302 on workers.dev, 200 on preview |
| Service Auth, no token, matching protected requests | 403 |

The static test used a directly uploaded text file at `/check/file.txt`.
The Worker did not handle that response. Removing Worker protection restored
200 on both hosts. The successful service token request also returned the
file. These checks distinguish Access at the edge from checks inside the
Gate. A hostname/path policy on one hostname leaves other hostnames outside
its scope. Disable alternate routes or explicitly cover them.

## What reaches the Worker?

The handler returned presence flags only. It ran on a dynamic URL without a
matching file. The groups flag checks for an array, including an empty one.
The audience flag checks for a nonempty value, not an audience match.

```js
let id, failed = false;
try { id = await ctx.access?.getIdentity(); } catch { failed = true; }
return Response.json({
  aud: !!ctx.access?.aud, identity: !!id, email: !!id?.email,
  name: !!id?.name, groups: Array.isArray(id?.groups), failed
}, {headers: {"Cache-Control": "no-store"}});
```

| Credential | Scope | Static Assets attached | HTTP | Audience | Identity | Email | Name | Groups array |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Browser | Worker | No | 200 | Yes | Yes | Yes | No | Yes |
| Browser | Host/path | No | 200 | Yes | Yes | Yes | No | Yes |
| Browser | Worker | Yes | 200 | No | No | No | No | No |
| Service token | Worker | No | 200 | Yes | No | No | No | No |
| Service token | Host/path | No | 200 | Yes | No | No | No | No |
| Service token | Worker and its preview | Yes | 200 | No | No | No | No | No |
| Service token | Host/path | Yes | 200 | No | No | No | No | No |
| Service token | Worker, worker-first routing | Yes | 200 | No | No | No | No | No |

No lookup threw. A valid service token admitted the request without
identifying a person. The missing audience on the Worker with assets
reproduced in a second run, including the version preview. Do not require
a display name, assume group membership, or create a Member from this data.

## Who can select the named handler?

The public Worker's default fetch returned 404 for `/Operations` on its
workers.dev hostname, its version preview and a temporary custom domain.
Two bindings to the same Worker received the same request path. The binding
without an entrypoint returned 404 from the default handler. The binding
selecting `Operations` returned 200 and the expected Rust constant. A
separate unbound Worker observed no OPERATIONS binding and returned its own
403. These tests demonstrate dispatch, not exclusive caller authorization.
In particular the transport self-test deliberately used a public caller
with a fixed request and a constant result. Do not expose a forwarding
route like this for real operations.

## Implications and limits

On an assets-enabled Worker protected by a hostname/path application, the
dynamic service-token request carried a `Cf-Access-Jwt-Assertion` header.
Only header presence was tested. Its presence proves neither validity nor
a human identity. Do not trust unsigned headers. Before choosing an
alternative, compare a separate Worker without assets with an adapter that
uses a maintained JWT verifier and checks issuer, audience, expiry and
identity type. Deny on failure. No JWT validation was implemented here.

One immediate round of anonymous checks following policy creation returned 200
while a repeat after a 16-second wait returned 403. Do not put private material behind a
new policy until anonymous denial has been verified on every exposed
route. All fixtures here were public constants or field-presence flags.

The browser tests covered Worker-level protection with and without assets
and path protection without assets. The path test with assets and the
worker-first test used service credentials. WARP remains untested. These
results do not establish the platform's internal cause or guarantee that
other compatibility dates behave identically.

All temporary Workers, the custom domain and DNS record, test applications,
policies and service tokens were checked for absence after cleanup.
