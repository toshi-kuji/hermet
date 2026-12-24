// hermet dev --access-email: a stand-in for Cloudflare Access. It signs the token Access adds to a request, for the person
// named on the command line, and answers the Worker's request for the team's keys. The Worker is the built one: it checks
// this token with the code that checks a real one.
//
// The key is made here, in memory, when the first request needs it, and ends with this run. It is written nowhere, so no
// build and no deploy can carry it, and a deployed Worker asks the real team for its keys, which do not have this one.
//
// What it is not: a login, a policy or a session. The person is let into every application of the site's team.
import { WorkerEntrypoint } from "cloudflare:workers";

let signer; // { kid, privateKey, jwk }

const base64url = (bytes) => btoa(String.fromCharCode(...bytes)).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
const part = (value) => base64url(new TextEncoder().encode(JSON.stringify(value)));

async function key() {
  if (signer) return signer;
  const pair = await crypto.subtle.generateKey({ name: "RSASSA-PKCS1-v1_5", modulusLength: 2048, publicExponent: new Uint8Array([1, 0, 1]), hash: "SHA-256" }, false, ["sign", "verify"]);
  const { kty, n, e } = await crypto.subtle.exportKey("jwk", pair.publicKey);
  const kid = `hermet-dev-${crypto.randomUUID()}`;
  // Two first requests at once make two keys: the first one done is everyone's (one request cannot wait for another's work)
  signer ??= { kid, privateKey: pair.privateKey, jwk: { kty, n, e, kid, alg: "RS256", use: "sig" } };
  return signer;
}

// The same ID for the same address in every run, so that what the site stored under it is found again
async function subject(email) {
  const hash = [...new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(email)))].map((b) => b.toString(16).padStart(2, "0")).join("");
  return `${hash.slice(0, 8)}-${hash.slice(8, 12)}-${hash.slice(12, 16)}-${hash.slice(16, 20)}-${hash.slice(20, 32)}`;
}

// Only front.js is bound to this entrypoint. POST with the JSON body { team, auds }: answers the token.
export class Sign extends WorkerEntrypoint {
  async fetch(request) {
    const { team, auds } = await request.json();
    const { kid, privateKey } = await key();
    const now = Math.floor(Date.now() / 1000);
    const claims = { aud: auds, email: this.env.EMAIL, exp: now + 600, iat: now, nbf: now, iss: `https://${team}.cloudflareaccess.com`, type: "app", sub: await subject(this.env.EMAIL) };
    const text = `${part({ alg: "RS256", kid, typ: "JWT" })}.${part(claims)}`;
    const signature = await crypto.subtle.sign("RSASSA-PKCS1-v1_5", privateKey, new TextEncoder().encode(text));
    return new Response(`${text}.${base64url(new Uint8Array(signature))}`);
  }
}

// Every request the site's Worker sends out comes here (its globalOutbound). The keys of a team are answered; anything
// else goes where it was going.
export default {
  async fetch(request) {
    const url = new URL(request.url);
    if (url.protocol === "https:" && url.hostname.endsWith(".cloudflareaccess.com") && url.pathname === "/cdn-cgi/access/certs") {
      return Response.json({ keys: [(await key()).jwk] });
    }
    return fetch(request);
  },
};
