// One cached page that several people open: each sees themselves in its Server Islands, and nothing of anyone is in the
// shared HTML or in the cache. The property `shared-html` of security/model.json.
//
// The checks are apart from the Worker they run on: verify.mjs and shared.mjs run them on the Worker hermet build made, and
// shared.mjs on Workers that are broken on purpose, where they must fail.
import { ask, OWNERS, parts, person, sign } from "./worker.mjs";

// `w`: a Worker whose cache is empty and that reads the key `keys` as the key "a" of the team. `is(what, got, want)` takes each result
export async function sharedPage(w, keys, is) {
  const others = [person, { sub: "0a1b2c3d-0000-4000-8000-000000000001", email: "owner@example.com" }, { sub: "0a1b2c3d-0000-4000-8000-000000000002", email: "packer@example.com" }];
  const people = await Promise.all(others.map(async (who) => ({ token: await sign(keys, "a", who), said: `${who.sub} ${who.email}` })));
  const desk = async (who, path = "/staff/desk") => { const r = await ask(w.base, path, who?.token); return { status: r.status, cache: r.headers.get("cache-control"), ...parts(r.text) }; };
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
  const guest = await ask(w.base, "/staff/desk");
  is("the page without a token, with the copy there", [guest.status, guest.text], [403, "Forbidden"]);
  // All at once: on the copy there is, and on none (the time goes past the five minutes it is kept). The number of the
  // render says which it was. With no copy yet, several of them may render the page: none waits for another
  for (const [what, later] of [["on a kept copy", 0], ["with no copy yet", 301]]) {
    if (later) await w.later(later);
    const now = w.now(), fresh = await Promise.all(others.map(async (who) => ({ token: await sign(keys, "a", who, { now }), said: `${who.sub} ${who.email}` })));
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
  const owner = { token: await sign(keys, "a", { ...others[1], aud: [OWNERS] }, { now: w.now() }), said: people[1].said };
  is("a page of another application: its own people", [(await desk(people[1], "/owners/desk")).status, (await desk(owner, "/owners/desk")).said], [403, itself(owner)]);
  // The Islands of a page without cloudflare_access have no one, whatever token comes with the request
  const open = [await desk(people[0], "/desk"), await desk(null, "/desk")];
  is("a page for everyone, with a token and without", [open.map((s) => s.said), open[0].shared === open[1].shared], [[["no one", "no one"], ["no one", "no one"]], true]);
  const kept = await w.kept();
  is("the cache has one copy of each page", kept.map((entry) => entry.path).filter((path) => path.endsWith("desk")).sort(), ["/desk", "/owners/desk", "/staff/desk"]);
  is("and names no one, in the HTML, the headers or what a copy is kept under", names(JSON.stringify(kept)), []);
  return { others, people, itself, owner };
}
