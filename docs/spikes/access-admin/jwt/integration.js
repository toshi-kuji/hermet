// Exercise the bundled Worker and the Rust export against a local JWKS service.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { setTimeout as wait } from "node:timers/promises";
import { exportJWK, generateKeyPair, SignJWT } from "jose";

const { publicKey, privateKey } = await generateKeyPair("RS256");
const key = { ...await exportJWK(publicKey), kid: "demo", alg: "RS256" };
const issuer = "https://team.cloudflareaccess.com";
const dir = await mkdtemp("dist/local-");
try {
  await writeFile(dir + "/keys.js", `export default {
    fetch(req) {
      if (req.url !== "${issuer}/cdn-cgi/access/certs") return new Response(null, {status:404});
      return Response.json({ keys: [${JSON.stringify(key)}] });
    }
  }`);
  await writeFile(dir + "/local.capnp", `using W = import "/workerd/workerd.capnp";
const config :W.Config = (
  services = [
    (name = "keys", worker = (compatibilityDate = "2026-11-13",
       modules = [(name = "keys.js", esModule = embed "keys.js")])),
    (name = "probe", worker = (compatibilityDate = "2026-11-13",
       globalOutbound = (name = "keys"),
       modules = [(name = "index.js", esModule = embed "../index.js"),
                  (name = "access_probe_bg.wasm", wasm = embed "../access_probe_bg.wasm")],
       bindings = [(name = "ISSUER", text = "${issuer}"), (name = "AUDIENCE", text = "demo")]))
  ],
  sockets = [(name = "probe", address = "127.0.0.1:18568", http = (), service = "probe")]
);`);
  const server = spawn("workerd", ["serve", dir + "/local.capnp"], { stdio: "inherit" });
  const exit = once(server, "exit");
  const url = "http://127.0.0.1:18568/check";
  try {
    for (let i = 0; i < 80 && server.exitCode === null; i++) {
      try {
        const response = await fetch(url);
        assert.equal(response.status, 403);
        break;
      } catch (err) {
        if (err.cause?.code !== "ECONNREFUSED") throw err;
        await wait(50);
      }
    }
    assert.equal(server.exitCode, null);
    for (const [claims, expected] of [
      [{}, "person"],
      [{ common_name: "example.access", sub: "" }, "service"],
      [{ aud: ["other"] }, "denied"],
    ]) {
      const jwt = await new SignJWT({
        iss: issuer, aud: ["demo"], type: "app", sub: "reader",
        email: "reader@example.invalid", ...claims,
      }).setProtectedHeader({ alg: "RS256", kid: "demo" })
        .setIssuedAt().setExpirationTime("2m").sign(privateKey);
      const response = await fetch(url, { headers: { "Cf-Access-Jwt-Assertion": jwt } });
      assert.deepEqual(await response.json(), { result: expected });
      assert.equal(response.status, expected === "person" ? 200 : 403);
      assert.equal(response.headers.get("Cache-Control"), "private, no-store");
      console.log(expected, response.status);
    }
  } finally {
    server.kill();
    await exit;
  }
} finally {
  await rm(dir, { recursive: true, force: true });
}
