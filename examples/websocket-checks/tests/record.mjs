// The revocation of a user's sessions and the record that orders it, on hermet dev (nothing reaches Cloudflare):
//   node tests/record.mjs
// It builds three modes with hermet build and starts hermet dev on each, on port 8805 (HERMET names the hermet
// executable; default: hermet on PATH):
//  - default (WebSocket routes, so the Worker has the record) and record (no routes, Worker::revocation_record): the
//    record writes the user's time of revocation to the session store. Two revocations that overlap leave the later
//    time, also when the earlier one's write ends last; a write that fails or that KV refuses for its rate fails the
//    call and is done again by the record's alarm; a call again under the same operation ID keeps the first time
//  - record alone: what the Worker exports and binds, and a logout that leaves nothing for a room
//  - both: a revocation from a Gate of the version before, whose own write of the marker arrives after a later
//    revocation's: the record writes the latest time once more 5 seconds later
//  - default: a record that answers as a version built without the rooms (a test fault), beside the Gate and the
//    rooms of the version that has them: it takes no registration of a connection, and the handshake answers 503
//  - record, started on the storage the default mode left (the rooms deleted, the record kept): a revocation that
//    was pending for a room answers complete, and the record tries no room
//  - unsaid (no routes, no record): the call writes the marker itself, and a call again under the same operation ID
//    leaves a marker from the time in the ID on; an ID past its 24 hours, or ahead of the clock at all, is refused
// The faults of the record's writes come from hermet's feature test-faults (Cargo.toml).
import { cpSync, rmSync } from "node:fs";
import { sessionKv, wait } from "../../../scripts/site-test.mjs";
import { SITE, build, classes, closedWith, fault, keys, login, member, operation, post, recordFault, revoke, state, whoami, withDev } from "./site.mjs";
import { check, isNone } from "./ws.mjs";

const complete = ({ status, answer }) => status === 200 && answer.closing === "complete";
const isUser = async (cookie, user) => (await whoami(cookie)).startsWith(user);
const isGuest = async (cookie) => (await whoami(cookie)) === "guest";

/** The time of revocation the session store holds for a cookie's user (Unix milliseconds), if any. */
async function marker(mode, cookie) {
  const key = `revoked:${cookie.split("=")[1].split(".")[0]}`;
  return (await keys(mode, key)).includes(key) ? Number(await sessionKv(SITE, mode, encodeURIComponent(key))) : undefined;
}
/** Waits until the cookie's session is refused. Returns whether it came to that, and after how many milliseconds. */
async function untilGuest(cookie, limit) {
  const began = Date.now();
  while (Date.now() - began < limit) {
    if (await isGuest(cookie)) return [true, Date.now() - began];
    await wait(200);
  }
  return [false, limit];
}
/** A revocation that runs beside the test: what it answers, and when it began and ended. */
async function revokeBeside(user, more) {
  const began = Date.now();
  return { ...(await revoke(user, more)), began, ended: Date.now() };
}

/** What holds wherever the Worker has the record: with the WebSocket routes, and with the record alone. */
async function withTheRecord(mode, n) {
  const u = (name) => `${name}-${n}`;
  await writesTheTime(mode, u("a"));
  await overlap(mode, u("b"));
  await writesThatFail(mode, u("c"), u("d"), u("f"));
  await sameOperation(mode, u("e"), u("i"));
  await gateOfBefore(mode, u("h"));
}

async function writesTheTime(mode, user) {
  const cookie = await login(user);
  const before = Date.now();
  await check(`${mode}: a session is accepted, and no marker is there`, (await isUser(cookie, user)) && (await marker(mode, cookie)) === undefined, await whoami(cookie));
  const revoked = await revoke(user);
  const at = await marker(mode, cookie);
  await check(`${mode}: revoke_user answers 200, and the session store holds the time`, revoked.status === 200 && before - 5000 <= at && at <= Date.now() + 5000, [revoked, at, before]);
  await check(`${mode}: the session is refused`, await isGuest(cookie));
  await check(`${mode}: a session made after it is accepted`, await isUser(await login(user), user));
}

async function overlap(mode, user) {
  // The first one's write to the session store waits 2 seconds. The second revocation comes meanwhile, after a
  // session made between the two: that session is from before the second time, and after the first
  const first = await login(user);
  await recordFault(user, "store-slow-2000:1");
  const calls = [revokeBeside(user)];
  await wait(500);
  const between = await login(user);
  await wait(300);
  calls.push(revokeBeside(user));
  const [one, two] = await Promise.all(calls);
  await check(`${mode}: two revocations that overlap: both answer 200`, one.status === 200 && two.status === 200, [one, two]);
  await check(`${mode}: the second write waited for the first to end`, two.began < one.ended && one.ended <= two.ended + 50 && two.ended - two.began > 800, [one, two]);
  await check(`${mode}: the session made between the two is refused: the store holds the later time`, (await isGuest(between)) && (await isGuest(first)));
  await wait(3000);
  await check(`${mode}: ... and still is once nothing is under way`, await isGuest(between));
}

async function writesThatFail(mode, fails, refused, again) {
  let cookie = await login(fails);
  await recordFault(fails, "store-fail:1");
  let revoked = await revoke(fails);
  await check(`${mode}: a write to the session store that fails: the call answers 500, and the session is still accepted`,
    revoked.status === 500 && (await isUser(cookie, fails)) && (await marker(mode, cookie)) === undefined, revoked);
  let [done, after] = await untilGuest(cookie, 10_000);
  await check(`${mode}: the record's alarm writes the time without another call (from 2 seconds on)`, done && 1000 < after && after < 8000, [done, after]);
  cookie = await login(refused);
  await recordFault(refused, "store-limit:1");
  revoked = await revoke(refused);
  await check(`${mode}: refused for KV's rate: the call answers 429, and the session is still accepted`, revoked.status === 429 && (await isUser(cookie, refused)), revoked);
  [done, after] = await untilGuest(cookie, 10_000);
  await check(`${mode}: ... and the alarm writes the time`, done, after);
  cookie = await login(again);
  await recordFault(again, "store-limit:5");
  const statuses = [];
  for (let i = 0; i < 5; i++) statuses.push((await revoke(again)).status);
  [done, after] = await untilGuest(cookie, 15_000);
  await check(`${mode}: five calls refused one after another answer 429 each, and the alarm writes 2 seconds after the last (the wait does not grow with each call)`,
    statuses.every((status) => status === 429) && done && after < 6000, [statuses, done, after]);
}

async function sameOperation(mode, user, ahead) {
  const cookie = await login(user);
  const op = await operation();
  const call = () => revoke(user, { with: true, operation: op });
  await recordFault(user, "store-fail:1");
  let revoked = await call();
  await check(`${mode}: under an operation ID, the first call's write fails: 500`, revoked.status === 500, revoked);
  const relogin = await login(user);
  revoked = await call();
  await check(`${mode}: the call again answers complete under the same ID`, complete(revoked) && revoked.answer.operation === op, revoked);
  await check(`${mode}: the earlier session is refused, and the one made since is accepted`, (await isGuest(cookie)) && (await isUser(relogin, user)));
  const first = await marker(mode, cookie);
  revoked = await call();
  let now = await marker(mode, cookie);
  await check(`${mode}: a third call writes nothing: the time in the store is the same`, revoked.status === 200 && now === first && (await isUser(relogin, user)), [revoked, first, now]);
  // A later revocation, then the old ID again: the later time stays
  revoked = await revoke(user);
  const later = await marker(mode, cookie);
  const old = await call();
  now = await marker(mode, cookie);
  await check(`${mode}: a call under the old ID after a later revocation leaves the later time`,
    revoked.status === 200 && old.status === 200 && later > first && now === later && (await isGuest(relogin)), [revoked, old, first, later, now]);
  revoked = await revoke(ahead, { with: true, operation: await operation(Date.now() + 30_000) });
  await check(`${mode}: an operation ID 30 seconds ahead is taken: the record keeps the operation and its time`, complete(revoked), revoked);
}

// A Gate of the version before, which writes the marker itself (two versions during a deploy)
async function gateOfBefore(mode, user) {
  // That Gate's own write reaches the store 1.5 seconds after the record answered it. A revocation from a Gate
  // of this version comes meanwhile, and the record writes its time
  const first = await login(user);
  const earlier = revoke(user, { as_before_after_ms: 1500 });
  await wait(500);
  const between = await login(user);
  await wait(300);
  const revoked = await revoke(user);
  await check(`${mode}: beside a Gate of the version before, this version's revocation answers 200, and the session made between the two is refused`, revoked.status === 200 && (await isGuest(between)), revoked);
  const old = await earlier;
  await check(`${mode}: the earlier Gate's write arrives after it: the store holds the earlier time, and that session is accepted again`,
    old.status === 200 && (await isUser(between, user)) && (await isGuest(first)), old);
  const [done, after] = await untilGuest(between, 12_000);
  await check(`${mode}: the record writes the latest time once more, 5 seconds after the earlier Gate's revocation, though the store took the record's own write meanwhile`, done && 1500 < after && after < 6000, [done, after]);
}

// What the default mode leaves for the mode that keeps the record without the rooms
const kept = {};

build("default");
await withDev("default", async () => {
  await check("default: the Worker has the two classes", (await classes()) === "exported");
  await withTheRecord("default", 1);
  await slowStore();
  await withoutRooms();
  kept.cookie = await login("k-1");
  await member("left", kept.cookie);
  await fault("left", "lose-notices");
  kept.operation = await operation();
  const { status, answer } = await revoke("k-1", { with: true, operation: kept.operation });
  kept.time = await marker("default", kept.cookie);
  await check("a revocation whose room loses the record's notice is pending", status === 200 && answer.closing === "pending" && kept.time !== undefined, [status, answer, kept.time]);
  kept.joined = await login("m-1");
  await check("a second user's session is in a room, with nothing to confirm", (await member("other", kept.joined))[0].status === 101);
});

async function slowStore() {
  const [client] = await member("slow-room", await login("slow-kv-room"));
  await check("connected to room before revocation", client.status === 101, client.head);
  await recordFault("slow-kv-room", "store-slow-2000:1");
  const began = Date.now();
  const call = revokeBeside("slow-kv-room", { with: true });
  const [closed, got] = await closedWith(client, 4401, 1500);
  const closedAfter = Date.now() - began;
  const revoked = await call;
  await check("the room connection closes (4401) before the 2 s KV write finishes",
    closed && closedAfter < 1500 && complete(revoked) && revoked.ended - began >= 1800, [got, closedAfter, revoked, revoked.ended - began]);
}

// A record of a version built without the rooms, beside rooms that run (a deploy that adds WebSocket routes to a site
// that had the record alone)
async function withoutRooms() {
  // The user's record answers as the earlier version's, which has the record's class alone; the Gate and the rooms
  // are the later version's
  await recordFault("n-1", "without-rooms:1");
  const early = await login("n-1");
  let [client, greeting] = await member("added", early);
  await check("that record takes no registration: the handshake is refused (503), and no connection opens", client.status === 503, [client.status, greeting]);
  let revoked = await revoke("n-1", { with: true });
  const leftOpen = client.status === 101 && isNone(await client.read(3000));
  await check("its revocation answers complete with no connection left open", complete(revoked) && !leftOpen && (await isGuest(early)), [revoked, leftOpen]);
  // The object then runs the later version
  await recordFault("n-1", "without-rooms:0");
  [client] = await member("added", await login("n-1"));
  revoked = await revoke("n-1", { with: true });
  const [closed, got] = client.status === 101 ? await closedWith(client, 4401) : [false, client.head];
  await check("the record of the later version registers the connection, and the revocation closes it (4401) and answers complete", closed && complete(revoked), [got, revoked]);
}

// The rooms deleted and the record kept (WebSockets::DeleteData with RevocationRecord::Enabled, at a deploy): the mode
// with the record alone is started on the storage the default mode left
build("record", "no-routes");
rmSync(state("record"), { recursive: true, force: true });
cpSync(state("default"), state("record"), { recursive: true });
await withDev("record", async (said) => {
  await check("record, on the storage of the mode with the routes: the site's code has the record's class alone", (await classes()) === "record");
  let revoked = await revoke("k-1", { with: true, operation: kept.operation });
  const time = await marker("record", kept.cookie);
  await check("the revocation that was pending answers complete under its ID, with its time kept", complete(revoked) && time === kept.time, [revoked, kept.time, time]);
  revoked = await revoke("m-1", { with: true });
  await check("a revocation of the user whose session was in a room answers complete, and the session is refused", complete(revoked) && (await isGuest(kept.joined)), revoked);
  await wait(7000);
  await check("the record tries no room: nothing in the log of a room that could not be told", !said().includes("could not be told") && !said().includes("WebSocket record:"), said().slice(-1500));
}, { fresh: false });

await withDev("record", async (said) => {
  await check("record: the site's code has the record's class alone", (await classes()) === "record");
  await check("hermet dev says so", said().includes("Record of revocations: on (RevocationRecord::Enabled)") && !said().includes("WebSocket routes:"), said().slice(-1500));
  await withTheRecord("record", 2);
  // A logout has no room to tell
  let cookie = await login("f-2");
  const ended = await post("/logout", { with: true }, cookie);
  await check("a logout answers complete, with nothing to go on with", complete(ended) && !ended.answer.retry, ended);
  const markers = [await keys("record", "ended-ref:"), await keys("record", "ended:")];
  await check("the session is refused and the room marker is available across deployments", (await isGuest(cookie)) && markers.every((names) => names.length === 1), markers);
  cookie = await login("g-2");
  const revoked = await revoke("g-2", { with: true });
  await check("revoke_user_with_disconnect answers complete", complete(revoked) && (await isGuest(cookie)), revoked);
});

build("unsaid", "no-routes");
await withDev("unsaid", async () => {
  await check("unsaid: the site's code has neither class", (await classes()) === "none");
  let cookie = await login("a-3");
  let revoked = await revoke("a-3");
  await check("revoke_user writes the marker itself", revoked.status === 200 && (await isGuest(cookie)) && (await marker("unsaid", cookie)) !== undefined, revoked);
  cookie = await login("b-3");
  const op = await operation();
  revoked = await revoke("b-3", { with: true, operation: op });
  const first = await marker("unsaid", cookie);
  await check("revoke_user_with_disconnect answers complete and writes the marker", complete(revoked) && revoked.answer.operation === op && (await isGuest(cookie)) && first !== undefined, [revoked, first]);
  let relogin = await login("b-3");
  revoked = await revoke("b-3", { with: true, operation: op });
  let now = await marker("unsaid", cookie);
  await check("a call again under the same ID leaves the marker: the session made since is accepted", revoked.status === 200 && now === first && (await isUser(relogin, "b-3")), [revoked, first, now]);
  await wait(1100);
  revoked = await revoke("b-3", { with: true, operation: await operation() });
  now = await marker("unsaid", cookie);
  await check("a call under a new ID is a new revocation", revoked.status === 200 && now > first && (await isGuest(relogin)), [revoked, first, now]);

  const began = Date.now();
  cookie = await login("c-3");
  const refuses = async (at, why) => {
    const revoked = await revoke("c-3", { with: true, operation: await operation(at) });
    return [revoked.status === 200 && revoked.answer.error?.includes(why) && (await isUser(cookie, "c-3")) && (await marker("unsaid", cookie)) === undefined, revoked];
  };
  await check("an ID past its 24 hours is refused, and nothing is revoked", ...(await refuses(began - 25 * 3600 * 1000, "expired")));
  // Nothing keeps the operation here. A call writes the time it is made at, and a call again leaves a marker from
  // the ID's time on: with an ID ahead of the first call, that call's marker would be before the ID's time, and the
  // call again would write a new one, ending a session started between the two
  for (const seconds of [30, 120]) {
    await check(`an ID ${seconds} seconds ahead is refused, and nothing is revoked`, ...(await refuses(began + seconds * 1000, "ahead")));
  }
  // An ID made before another revocation's marker: the marker is from the ID's time on, and stays
  revoked = await revoke("c-3");
  const at = await marker("unsaid", cookie);
  await wait(1100);
  relogin = await login("c-3");
  const old = await revoke("c-3", { with: true, operation: await operation(began - 3600 * 1000) });
  now = await marker("unsaid", cookie);
  await check("an ID from before a later revocation's marker leaves that marker", revoked.status === 200 && old.status === 200 && at !== undefined && now === at && (await isUser(relogin, "c-3")), [revoked, old, at, now]);
});
