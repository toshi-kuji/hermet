// Who is let in at cloudflare_access(…): the Worker hermet build made, in workerd, with a stand-in for the team's keys.
//   1. Which tokens are taken: the signature, the algorithm, the issuer, the application, the times, and a person's
//   2. What a page and an API answer, and that a cached page is not given to anyone else
//   3. A cached page that people share, with Server Islands that say who asks: each sees themselves alone, on a miss, on a
//      hit and all at once, and nothing of anyone is in the shared HTML or in the cache
//   4. Forms: who may send one, what the handler reads, and the page shown again for a refused one
//   5. The team's keys over time: read once, read again after ten minutes, a new key beside the old one, a key taken
//      away, and keys that cannot be read (503, never let in)
// Nothing of a browser or of a real login is here: what Access itself sends is in the pull request of Issue #136.
//
// Usage (in examples/access-checks, after hermet build): node tests/verify.mjs
import { get as httpGet } from "node:http";
import { setTimeout as wait } from "node:timers/promises";
import { ask, done, is, jwk, OWNERS, pair, part, parts, person, sign, STAFF, start, TEAM } from "./worker.mjs";

const [a, b, c, other, a2, long] = await Promise.all([pair(), pair(), pair(), pair(), pair(), pair("SHA-512")]);
const A = await jwk(a, "a"), B = await jwk(b, "b"), C = await jwk(c, "c"), A2 = await jwk(a2, "a");
const curve = await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, true, ["sign", "verify"]);
const EC = { ...(await crypto.subtle.exportKey("jwk", curve.publicKey)), kid: "a" };

const w = await start(8801);
try {
  const post = (token, headers) => ask(w.base, "/staff/price", token, { body: "7", headers });
  const as = async (keys, kid) => (await post(await sign(keys, kid, {}, { now: w.now() }))).status;

  // 1. Tokens
  await w.keys([A]);
  const now = w.now(), token = await sign(a, "a"), [head, claims, signature] = token.split(".");
  const good = await post(token);
  is("a person of the application", [good.status, good.text], [200, JSON.stringify([person.sub, person.email, 7])]);
  is("the answer is kept by no one", good.headers.get("cache-control"), "no-store");
  is("the AUD tag as text", (await post(await sign(a, "a", { aud: STAFF }))).status, 200);
  is("the AUD tag among others", (await post(await sign(a, "a", { aud: [OWNERS, STAFF] }))).status, 200);
  const hmac = await crypto.subtle.importKey("raw", Buffer.from(JSON.stringify(A)), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  const hs = `${part({ alg: "HS256", kid: "a" })}.${claims}`;
  const refused = {
    "no token": [null],
    "the email header alone": [null, { "cf-access-authenticated-user-email": person.email }],
    "the cookie of Access alone": [null, { cookie: `CF_Authorization=${token}` }],
    "a session cookie alone": [null, { cookie: "__Host-session=1.x.y" }],
    "two tokens": [`${token}, ${token}`],
    "not a token": ["abc"],
    "four parts": [`${token}.x`],
    "no signature": [`${head}.${claims}.`],
    "claims changed after signing": [`${head}.${part({ iss: TEAM, aud: [STAFF], exp: now + 600, type: "app", sub: "someone", email: "owner@example.com" })}.${signature}`],
    "a signature changed": [`${head}.${claims}.${signature[0] === "A" ? "B" : "A"}${signature.slice(1)}`],
    "alg none": [`${part({ alg: "none", kid: "a" })}.${claims}.`],
    "HS256 with the public key as the secret": [`${hs}.${Buffer.from(await crypto.subtle.sign("HMAC", hmac, Buffer.from(hs))).toString("base64url")}`],
    "RS512": [await sign(long, "a", {}, { alg: "RS512" })],
    "another key under the kid": [await sign(other, "a")],
    "another issuer": [await sign(a, "a", { iss: "https://elsewhere.cloudflareaccess.com" })],
    "another application": [await sign(a, "a", { aud: [OWNERS] })],
    "no application": [await sign(a, "a", { aud: undefined })],
    "expired": [await sign(a, "a", { exp: now - 1 })],
    "without an end": [await sign(a, "a", { exp: undefined })],
    "not valid yet": [await sign(a, "a", { nbf: now + 300 })],
    "issued in the future": [await sign(a, "a", { iat: now + 300 })],
    "the token of the login itself (type org)": [await sign(a, "a", { type: "org" })],
    "a service token": [await sign(a, "a", { common_name: "x.access", sub: "", email: undefined })],
    "a service token with a person's claims": [await sign(a, "a", { common_name: "x.access" })],
    "no subject": [await sign(a, "a", { sub: "" })],
    "no email address": [await sign(a, "a", { email: undefined })],
  };
  for (const [what, [sent, headers]] of Object.entries(refused)) {
    const r = await post(sent, headers);
    is(`refused: ${what}`, [r.status, r.text], [403, "Forbidden"]);
  }
  is("a form of another site, with a good token", (await post(token, { origin: "https://elsewhere.invalid" })).status, 403);

  // 2. Pages and APIs
  const get = (path, sent) => ask(w.base, path, sent);
  const me = await get("/staff/me.json", token);
  is("a GET API", [me.status, JSON.parse(me.text), me.headers.get("cache-control")], [200, [person.sub, person.email], "private, no-store"]);
  is("a GET API without a token", (await get("/staff/me.json")).status, 403);
  is("a GET API of another application of the team", (await get("/owners/me.json", token)).status, 403);
  is("a GET API of another team, with the same AUD tag", (await get("/elsewhere/me.json", token)).status, 403);
  const closed = await get("/staff");
  is("the page without a token", [closed.status, closed.text, closed.headers.get("cache-control")], [403, "Forbidden", "no-store"]);
  const page = await get("/staff", token);
  is("the page", [page.status, page.text.includes("For the staff"), page.headers.get("cache-control")], [200, true, "private, no-store"]);
  is("the page says nothing of who asked", page.text.includes(person.email) || page.text.includes(person.sub), false);
  is("the page without a token, after it was rendered", (await get("/staff")).status, 403);
  is("the page to HEAD without a token", (await fetch(w.base + "/staff", { method: "HEAD" })).status, 403);
  is("a page for editors as well, without a token", (await get("/staff/editors")).status, 403);
  is("a page for everyone", (await get("/")).status, 200);
  const first = await get("/first");
  is("a redirect does not say where a page of Access leads", [first.status, first.headers.get("location")], [302, "/staff/second"]);
  is("that page, without a token", (await get("/staff/second")).status, 403);
  is("that page, let in", (await get("/staff/second", token)).headers.get("location"), "/staff");

  // 3. One cached page, and several people
  const others = [person, { sub: "0a1b2c3d-0000-4000-8000-000000000001", email: "owner@example.com" }, { sub: "0a1b2c3d-0000-4000-8000-000000000002", email: "packer@example.com" }];
  const people = await Promise.all(others.map(async (who) => ({ token: await sign(a, "a", who), said: `${who.sub} ${who.email}` })));
  const desk = async (who, path = "/staff/desk") => { const r = await get(path, who?.token); return { status: r.status, cache: r.headers.get("cache-control"), ...parts(r.text) }; };
  const itself = (who) => [who.said, who.said];
  const names = (text) => others.flatMap((who) => [who.sub, who.email]).filter((name) => text.includes(name));
  is("the page before anyone was let in", [(await desk()).status, (await w.kept()).filter((entry) => entry.path === "/staff/desk").length], [403, 0]);
  const copy = await desk(people[0]);
  is("the one who made the shared copy", [copy.status, copy.said, copy.cache], [200, itself(people[0]), "private, no-store"]);
  for (const who of [people[1], people[2], people[0]]) {
    const seen = await desk(who);
    is(`the same copy, for ${who.said.split(" ")[1]}`, [seen.shared === copy.shared, seen.said, seen.cache], [true, itself(who), "private, no-store"]);
  }
  is("the shared HTML names no one", names(copy.shared), []);
  const guest = await get("/staff/desk");
  is("the page without a token, with the copy there", [guest.status, guest.text], [403, "Forbidden"]);
  // All at once: on the copy there is, and on none (the time goes past the five minutes it is kept). The number of the
  // render says which it was. With no copy yet, several of them may render the page: none waits for another
  for (const [what, later] of [["on a kept copy", 0], ["with no copy yet", 301]]) {
    if (later) await w.later(later);
    const now = w.now(), fresh = await Promise.all(others.map(async (who) => ({ token: await sign(a, "a", who, { now }), said: `${who.sub} ${who.email}` })));
    const asks = Array.from({ length: 30 }, (_, i) => fresh[i % 3]);
    const seen = await Promise.all(asks.map((who) => desk(who)));
    is(`30 at once ${what}: each sees themselves`, seen.filter((s, i) => s.status !== 200 || JSON.stringify(s.said) !== JSON.stringify(itself(asks[i]))).map((s) => s.said), []);
    is(`30 at once ${what}: the shared HTML names no one`, seen.flatMap((s) => names(s.shared)), []);
    if (later) {
      is("the copy that is too old is given to no one", seen.filter((s) => !(s.copy > copy.copy)).map((s) => s.copy), []);
      const after = [await desk(fresh[0]), await desk(fresh[1])];
      is("and one of the new renders is the copy from then on", [seen.some((s) => s.copy === after[0].copy), after[1].copy === after[0].copy], [true, true]);
    } else is("a kept copy is given to all of them, with no new render", seen.filter((s) => s.copy !== copy.copy).map((s) => s.copy), []);
    people.splice(0, 3, ...fresh);
  }
  const owner = { token: await sign(a, "a", { ...others[1], aud: [OWNERS] }, { now: w.now() }), said: people[1].said };
  is("a page of another application: its own people", [(await desk(people[1], "/owners/desk")).status, (await desk(owner, "/owners/desk")).said], [403, itself(owner)]);
  // The Islands of a page without cloudflare_access have no one, whatever token comes with the request
  const open = [await desk(people[0], "/desk"), await desk(null, "/desk")];
  is("a page for everyone, with a token and without", [open.map((s) => s.said), open[0].shared === open[1].shared], [[["no one", "no one"], ["no one", "no one"]], true]);
  const kept = await w.kept();
  is("the cache has one copy of each page", kept.map((entry) => entry.path).filter((path) => path.endsWith("desk")).sort(), ["/desk", "/owners/desk", "/staff/desk"]);
  is("and names no one, in the HTML, the headers or what a copy is kept under", names(JSON.stringify(kept)), []);

  // 4. Forms
  const send = (sent, note, { path = "/staff/note", ...headers } = {}) => ask(w.base, path, sent, { body: new URLSearchParams(note === undefined ? {} : { note }), headers });
  const noted = await Promise.all(people.map((who) => send(who.token, "a-b")));
  is("a form of each person", noted.map((r) => [r.status, r.headers.get("location"), r.headers.get("cache-control")]), others.map((who) => [303, `/noted?who=${who.sub}&note=a-b`, "no-store"]));
  const none = await send(null, "a");
  is("a form without a token", [none.status, none.text, none.headers.get("location")], [403, "Forbidden", null]);
  is("a form with a token of another application", (await send(owner.token, "a")).status, 403);
  is("a form of another site, with a good token of its own", (await send(people[0].token, "a", { origin: "https://elsewhere.invalid" })).status, 403);
  is("who may send it is decided before what was sent", [(await send(null, "a", { "content-type": "text/plain" })).status, (await send(people[0].token, "a", { "content-type": "text/plain" })).status], [403, 415]);
  const again = await Promise.all(people.map((who) => send(who.token)));
  is("the page shown again: its Islands have the person who sent the form", again.map((r) => [r.status, parts(r.text).said, r.headers.get("cache-control")]), people.map((who) => [422, itself(who), "private, no-store"]));
  is("and it is not in the cache", (await w.kept()).filter((entry) => entry.html.includes("for a refused form")).length, 0);

  // 5. The keys. One that cannot be read lets no one in, and is asked for again
  for (const [what, list, how, want] of [
    ["answer 503", [A], "503", 503], ["cannot be reached", [A], "error", 503], ["are a redirect", [A], "redirect", 503], ["are slow", [A], "slow", 503], ["are not JSON", "<html>", "ok", 503],
    ["have no list", "{}", "ok", 403], ["are none", [], "ok", 403], ["are not a list", '{"keys":"x"}', "ok", 403],
    ["are for another algorithm", [{ ...A, alg: "RS512" }], "ok", 403], ["are of another kind", [EC], "ok", 403], ["are broken", [{ ...A, n: "" }], "ok", 403],
  ]) {
    await w.cold();
    await w.keys(list, how);
    const began = performance.now();
    is(`the keys ${what}`, await as(a, "a"), want);
    if (how === "slow") is("a slow answer is not waited for", performance.now() - began < 5000, true);
    await w.keys([A]);
    await w.later(31);
    is(`the keys ${what}, and are back`, await as(a, "a"), 200);
  }

  await w.cold();
  await w.keys([A]);
  is("the first request", [await as(a, "a"), await w.asked()], [200, 1]);
  await Promise.all(Array.from({ length: 20 }, () => as(a, "a")));
  await w.later(560);
  is("the list is kept", [await as(a, "a"), await w.asked()], [200, 1]);
  await w.later(41);
  is("after ten minutes it is read again", [await as(a, "a"), await w.asked()], [200, 2]);
  await w.later(601);
  await w.keys([A], "503");
  is("an old list is not used when no new one can be read", await as(a, "a"), 503);
  await w.keys([A]);
  const afterFailure = await w.asked();
  is("the failed refresh has a retry interval", [await as(a, "a"), await w.asked()], [503, afterFailure]);
  await w.later(31);
  is("the next request after the retry interval reads it", [await as(a, "a"), await w.asked()], [200, afterFailure + 1]);

  // Access puts a new key beside the old one, and takes the old one away later
  await w.later(31);
  await w.keys([B, A]);
  let asked = await w.asked();
  is("a new key", [await as(b, "b"), await as(a, "a"), (await w.asked()) - asked], [200, 200, 1]);
  await w.later(31);
  await w.keys([C, B]);
  is("a newer one, and the first one taken away", [await as(c, "c"), await as(b, "b"), await as(a, "a")], [200, 200, 403]);
  await w.cold();
  await w.keys([A]);
  await as(a, "a");
  await w.keys([A2]);
  await w.later(601);
  is("another key under the same kid", [await as(a, "a"), await as(a2, "a")], [403, 200]);

  // Tokens with made-up keys do not become requests, and do not stand in anyone's way
  await w.cold();
  await w.keys([A]);
  await as(a, "a");
  asked = await w.asked();
  const made = await Promise.all(Array.from({ length: 50 }, (_, i) => as(b, `x${i}`)));
  is("50 made-up keys", [made.every((s) => s === 403), (await w.asked()) - asked], [true, 0]);
  await w.later(31);
  await w.keys([A], "503");
  is("a made-up key while the keys cannot be read, and a known one", [await as(b, "b"), await as(a, "a")], [503, 200]);
  await w.cold();
  await w.keys([A, B]);
  const many = await Promise.all(Array.from({ length: 20 }, (_, i) => (i % 2 ? as(a, "a") : as(b, "b"))));
  is("20 at once, before any key was read", [many.every((s) => s === 200), await w.asked()], [true, 1]);
  // Disconnect the client that started a cold read, after the team received it.
  await w.cold();
  await w.keys([A], "delayed");
  const initiating = httpGet(w.base + "/staff/me.json", {
    agent: false, headers: { "cf-access-jwt-assertion": await sign(a, "a") },
  });
  initiating.on("error", (error) => { if (error.code !== "ECONNRESET") throw error; });
  const disconnected = new Promise((resolve) => initiating.once("close", resolve));
  for (let i = 0; i < 100 && await w.asked() === 0; i++) await wait(10);
  is("the first client started a refresh", [await w.asked(), !!initiating.res], [1, false]);
  initiating.socket.resetAndDestroy();
  await disconnected;
  is("another request can use the refresh after disconnect", [await as(a, "a"), await as(a, "a"), await w.asked()], [200, 200, 1]);

  await w.cold();
  await w.keys([{ ...B, n: "" }, A]);
  is("a broken key beside a good one", [await as(a, "a"), await as(b, "b")], [200, 403]);
  // Many RSA keys plus a malformed one imported in parallel: every valid key works and the malformed one is refused
  const multiPairs = await Promise.all(Array.from({ length: 8 }, () => pair()));
  const multiJwks = await Promise.all(multiPairs.map((p, i) => jwk(p, `m${i}`)));
  await w.cold();
  await w.keys([...multiJwks.slice(0, 4), { ...A, kid: "broken", n: "" }, ...multiJwks.slice(4)]);
  const multiStatuses = await Promise.all(multiPairs.map((p, i) => as(p, `m${i}`)));
  is("8 RSA keys beside a malformed one", [multiStatuses.every((s) => s === 200), await as(a, "broken")], [true, 403]);

  // The log says why, and nothing of the token
  is("the log says why someone was not let in", /\/staff\/price: no one from Cloudflare Access \(Audience\)/.test(w.log()), true);
  is("the log has no token and no one's address", w.log().includes(signature) || w.log().includes(person.email), false);
} catch (e) {
  console.error(w.log().slice(-2000));
  throw e;
} finally {
  await w.stop();
}
done();
