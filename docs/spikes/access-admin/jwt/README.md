# Access application JWT probe

Follow-up to the [edge tests](../edge.md) for #136. The earlier Worker with
Static Assets received no usable identity through the JS context. This
experiment reads the Access assertion at a dynamic URL on an assets-enabled
Worker. It changes no Hermet runtime behavior.

## Trust boundary

The Worker gets a team issuer and application audience from deployment
configuration. It reads only `Cf-Access-Jwt-Assertion`. The issuer fixes the
HTTPS key endpoint. Neither the request host nor a token supplies a key URL.

- [jose](https://github.com/panva/jose) uses Web Crypto to verify RS256
  against the team's published JWKS. Require a key ID, expected issuer,
  matching audience, unexpired application token and valid issue time.
  Check the not-before time if present. Reject a global session token.
- Treat service credentials separately even if a token also supplies email
  and subject. A person must have nonblank subject and email in this probe.
  The callback passes both to Rust directly via wasm-bindgen. No header
  containing an asserted identity crosses this boundary.
- The synthetic Rust handler returns a boolean. The diagnostic endpoint
  reports only `person` (200), `service` (403) or `denied` (403) with
  private, no-store caching. There is no Member, Session, permission grant,
  Renderer input, or persistence. Production should use a generic refusal.
- Reuse the key set per isolate and configuration. The fetch timeout is
  three seconds, cache lifetime ten minutes and refresh cooldown thirty
  seconds. An unknown key during cooldown can cause temporary denials.
  Retrieval or validation failures deny access. Never fall back to email
  headers, a member session, or an unverified assertion.

See Cloudflare's [application token fields](https://developers.cloudflare.com/cloudflare-one/access-controls/applications/http-apps/authorization-cookie/application-token/)
and [signature validation guidance](https://developers.cloudflare.com/cloudflare-one/access-controls/applications/http-apps/authorization-cookie/validating-json/).

## Local reproduction

Use Node 24, npm and esbuild 0.28.2. Run the [parent build and tests](../README.md)
first to generate the Rust bindings in `../out`. From this directory run

```sh
npm ci --ignore-scripts
npm test
mkdir -p dist
cp ../out/access_probe_bg.wasm dist/
esbuild worker.js --format=esm --platform=browser --bundle --minify \
  --external:cloudflare:workers --external:./access_probe_bg.wasm --outfile=dist/index.js
node integration.js
```

The 17 Node tests use ephemeral keys and an in-memory JWKS response. They
cover issuer, audience, token type, time, malformed input, wrong signing
key and algorithm, service claims, missing identity, unavailable keys,
reuse and rotation. The rotation test sets the cooldown to zero to exercise
refresh without sleeping. No account, live token or network is needed for
the tests. The built module imports the separate Wasm file by name.

The integration test uses workerd 1.20261216.1 on loopback port 18568.
It routes the entire outbound network to a fixture serving ephemeral public
keys. The actual bundle returned 403 without an assertion, 200 for a
synthetic person through Rust, 403 for a service and 403 for another
application. It also checked private, no-store responses.

## Live checks

A disposable Worker used compatibility date `2026-11-13`, a static text file,
and the same JS and Wasm modules tested above. Its Worker-level Access
application allowed a single browser user. A temporary Service Auth policy
was added for the service check. Neither JWTs nor identity fields were
included in the response.

| Request | Result |
| --- | --- |
| Signed out, /check | 302 to Access |
| Browser after Access login, /check | 200 person (confirmed by the tester) |
| Temporary service token, /sample.txt | 200 with the constant asset |
| Same service token, /check | 403 service twice |

The signed-in result confirms that the assets-enabled Worker verified the
application JWT and passed the subject and email to Rust. The temporary
Worker, Access application, policies and service token were removed and
checked for absence.

A static file can still be served without running the handler. Keep
person-only data out of static output. The token check establishes identity
for the dynamic handler only. Use the verified issuer and subject together
for identity within an organization and apply site authorization separately.
An email match never links a Member automatically.

The prototype uses public-cloud team domains only. It does not check live
session revocation, retrieve group memberships, test WARP or implement a
development login. Key rotation and failure were simulated locally. A real
integration must also decide how to package the JS dependency only for
sites opting in, and how to map trusted fields to a request-scoped Rust
type without exposing them to shared rendering.
