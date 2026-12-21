import assert from "node:assert/strict";
import test from "node:test";
import { customFetch, exportJWK, generateKeyPair, SignJWT } from "jose";
import { verifier } from "./verify.js";

const issuer = "https://team.cloudflareaccess.com";
const aud = "demo-app";
const now = Math.floor(Date.now() / 1000);
const person = {
  iss: issuer, aud: [aud], iat: now - 10, exp: now + 600,
  type: "app", sub: "demo-person", email: "user@example.invalid",
};
const first = await generateKeyPair("RS256");
const second = await generateKeyPair("RS256");
const key = { ...await exportJWK(first.publicKey), kid: "one", alg: "RS256" };
const next = { ...await exportJWK(second.publicKey), kid: "two", alg: "RS256" };
const fixture = (options = {}) => verifier(issuer, aud, {
  [customFetch]: async () => Response.json({ keys: [key] }),
  ...options,
});
const check = fixture();
const headers = token => new Headers({ "Cf-Access-Jwt-Assertion": token });
const sign = (claims = {}, pair = first, kid = "one", alg = "RS256") =>
  new SignJWT({ ...person, ...claims }).setProtectedHeader({ kid, alg }).sign(pair.privateKey);

test("only verified person fields reach the handler", async () => {
  const calls = [];
  const result = await check(headers(await sign()), (...fields) => calls.push(fields));
  assert.equal(result, "person");
  assert.deepEqual(calls, [[person.sub, person.email]]);
});

for (const [name, claims, expected = "denied"] of [
  ["wrong issuer", { iss: "https://elsewhere.invalid" }],
  ["wrong application", { aud: ["other"] }],
  ["expired", { iat: now - 200, exp: now - 60 }],
  ["missing expiry", { exp: undefined }],
  ["missing issuance", { iat: undefined }],
  ["future issuance", { iat: now + 300 }],
  ["not active", { nbf: now + 300 }],
  ["organization token", { type: "org" }],
  ["no subject", { sub: "" }],
  ["no email", { email: undefined }],
  ["service", { sub: "", email: undefined, common_name: "example.access" }, "service"],
  ["mixed credentials", { service_token_id: "example.access" }, "service"],
  ["service status", { service_token_status: true }, "service"],
]) {
  test(name, async () => {
    let called = false;
    assert.equal(await check(headers(await sign(claims)), () => called = true), expected);
    assert.equal(called, false);
  });
}

test("missing, duplicate, malformed and incorrectly signed assertions", async () => {
  const valid = await sign();
  const emailOnly = new Headers({ "Cf-Access-Authenticated-User-Email": person.email });
  for (const input of [
    emailOnly, headers(valid + "," + valid), headers("invalid"),
    headers(await sign({}, second)), headers(await sign({}, first, "unknown")),
    headers(await sign({}, await generateKeyPair("RS512"), "one", "RS512")),
  ]) assert.equal(await check(input, () => true), "denied");
});

test("JWKS unavailable", async () => {
  const fail = fixture({ [customFetch]: async () => new Response(null, { status: 503 }) });
  assert.equal(await fail(headers(await sign()), () => true), "denied");
});

test("reuse keys, then refresh on a new key ID after cooldown", async () => {
  let requests = 0;
  const rotate = fixture({
    cooldownDuration: 0,
    [customFetch]: async (url, options) => {
      assert.equal(String(url), issuer + "/cdn-cgi/access/certs");
      assert.equal(options.redirect, "manual");
      return Response.json({ keys: [requests++ ? next : key] });
    },
  });
  for (const token of [await sign(), await sign(), await sign({}, second, "two")]) {
    assert.equal(await rotate(headers(token), () => true), "person");
  }
  assert.equal(requests, 2);
});
