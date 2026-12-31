// What a user's record of WebSocket connections is asked and what it writes, counted on hermet dev (nothing reaches
// Cloudflare):
//   node tests/cost.mjs
// It builds the default mode with hermet build and starts hermet dev on it, on port 8805 (HERMET names the hermet
// executable; default: hermet on PATH). For each step it prints what the record of one user did: the calls it
// answered, its writes of the record (one row), its writes of the alarm (billed as one row each), the runs of its
// alarm, and the size of the record as stored afterwards. A save whose text is what is stored writes no row; the
// last column of the table counts two rows for every save, which is what a record costs that writes itself and its
// alarm each time. The counts come from hermet's feature test-faults
// (Cargo.toml); they are the object's own, in memory, so each is read right after its step.
//  - handshakes: the alarm is written when the record is made, and not again for a connection that needs no earlier time
//  - logouts: of a session with a connection (the first, and the same one sent again: the record is asked for the
//    state of the closing and writes nothing), of a session without one, and of a session the session KV does not
//    show (the first, and the same one sent again: the record is called and writes nothing)
//  - a cookie the site did not issue (a made-up ID, tag or MAC, and the value of before without a MAC): its logout
//    and its handshake reach no record, also of a user who has none yet
//  - a cookie whose session has expired (the cookie carries the session's expiry, signed with the rest; Issue #322):
//    its logout and its handshake reach no record and write or delete nothing in the session KV, whether the session
//    KV still shows the session or not
//  - rooms a session left: a session in two rooms that visited 0, 10 and 50 other rooms before (a handshake and a
//    close in each). The room tells the record when the session's last connection in it closes, so the size of the
//    record, the rooms its logout tells and the time of the logout stay those of two rooms; a version that kept
//    every room told 2, 12 and 52. The connections the logout closes tell the record nothing
// The numbers in the README ("What the record costs") are the ones this prints.
import { wait } from "../../../scripts/site-test.mjs";
import { build, connect, disconnect, forget, keys as keysOf, login, madeUp, member, operation, post, recordCounts, revoke, settle as settleWithin, whoami, withDev, withoutMac } from "./site.mjs";
import { check, isClose, same } from "./ws.mjs";

const keys = () => keysOf("default");
const settle = (user, calls) => settleWithin(user, calls, 15_000);
const logout = async (cookie) => (await post("/logout", { with: true }, cookie)).status;
const all = (statuses, status) => statuses.every((one) => one === status);
const complete = ({ status, answer }) => status === 200 && answer.closing === "complete";
const times = async (n, call) => {
  const answers = [];
  for (let i = 0; i < n; i++) answers.push(await call(i));
  return answers;
};
const handshake = async (cookie) => (await connect("/members/one/ws", { headers: [`Cookie: ${cookie}`] })).status;

const rows = [];
/** Reads the record's counts after a step (or takes `got`), prints them, and checks the ones the step is about. */
async function step(name, user, expected, got) {
  got ??= await recordCounts(user);
  rows.push([name, got]);
  console.log(`${name}: ${got.calls} calls, ${got.record_writes} writes of the record, ${got.alarm_writes} of the alarm, ${got.alarm_runs} runs of the alarm, ${got.notices} notices, ${got.stored_bytes} bytes stored`);
  await check(name, Object.entries(expected).every(([key, value]) => got[key] === value), { got, expected });
  return got;
}
const NOTHING = { calls: 0, record_writes: 0, alarm_writes: 0 };

build("default");
await withDev("default", async () => {
  const extra = await handshakesAndLogouts("cost-1");
  await revocations("cost-revoke");
  await disconnects("cost-disconnect");
  await notIssued("cost-1", extra);
  await expired("cost-1");
  await roomsLeft();
});

/** Returns the connection of the user's second session, which stays. */
async function handshakesAndLogouts(user) {
  await recordCounts(user);
  const cookie = await login(user);
  await step("a login (no connection yet)", user, NOTHING);
  const [first] = await member("one", cookie);
  await check("(the first handshake opens a connection)", first.status === 101, first.head);
  await step("the user's first handshake: the record is made, and its alarm is set", user, { calls: 2, record_writes: 2, alarm_writes: 1 });
  let statuses = await times(4, async () => (await member("one", cookie))[0].status);
  await check("(four more handshakes of the session, to the same room)", all(statuses, 101), statuses);
  await step("four more handshakes to the same room: no write of the alarm", user, { calls: 8, record_writes: 8, alarm_writes: 0 });
  statuses = await times(3, async (i) => (await member(["two", "three", "four"][i], cookie))[0].status);
  await check("(handshakes to three other rooms)", all(statuses, 101), statuses);
  await step("handshakes to three other rooms: no write of the alarm", user, { calls: 6, record_writes: 6, alarm_writes: 0 });
  const [extra] = await member("one", await login(user));
  await step("a handshake of a second session of the user's (a session that ends later): no write of the alarm", user, { calls: 2, record_writes: 2, alarm_writes: 0 });

  await logout(cookie);
  // The end is saved with an alarm for the notices before a room hears of it, and saved again with the rooms'
  // confirmations, which moves the alarm on: no alarm is left to run for nothing
  await step("the logout of a session with connections in four rooms: one call, and the four rooms are told from it", user, { calls: 1, loads: 2, record_writes: 2, alarm_writes: 2 });
  await wait(7000);
  await step("... and 7 seconds later: no alarm has run for a notice that was confirmed", user, { ...NOTHING, loads: 0, alarm_runs: 0 });
  await logout(cookie);
  await step("the same logout sent again (the session KV shows its logout marker): the record is asked for the state of the closing, and writes nothing (Issue #308)", user, { calls: 1, loads: 1, record_writes: 0, alarm_writes: 0 });
  await logout(await login(user));
  await step("the logout of a session that opened no connection", user, { calls: 1, loads: 1, record_writes: 1, alarm_writes: 0 });

  const unseen = await login(user);
  await forget(unseen);
  const before = await keys();
  const status = await logout(unseen);
  const kept = await step("the logout of a session the session KV does not show: the record keeps its end", user, { calls: 1, loads: 1, record_writes: 1, alarm_writes: 0 });
  const added = (await keys()).filter((key) => !before.includes(key));
  await check("... answered 200, and it leaves both markers in the session KV", status === 200 && added.length === 2, [status, added]);
  statuses = await times(5, () => logout(unseen));
  const repeated = await step("the same logout sent five more times: five calls, and nothing is written", user, { calls: 5, loads: 5, saves: 5, record_writes: 0, alarm_writes: 0 });
  await check("... each answered 200, and the record holds one end for them", all(statuses, 200) && repeated.stored_bytes === kept.stored_bytes, [statuses, repeated, kept]);
  return extra;
}

async function revocations(user) {
  await recordCounts(user);
  const [connection] = await member("one", await login(user));
  await recordCounts(user);
  const op = await operation();
  let revoked = await revoke(user, { with: true, operation: op });
  await check("(revoke with a connection answers 200 and Complete)", complete(revoked), revoked);
  await step("a revocation with a connection in one room: 2 loads (initial, and one merged load after KV put and room notice)", user, { calls: 1, loads: 2, saves: 2, notices: 1 });
  await connection.close();
  revoked = await revoke(user, { with: true, operation: op });
  await check("(the same revocation sent again answers 200 and Complete)", complete(revoked), revoked);
  await step("the same revocation sent again (already stored, no notices): 1 load", user, { calls: 1, loads: 1, notices: 0 });
  revoked = await revoke(user, { with: true });
  await check("(a new revocation with no connections answers 200 and Complete)", complete(revoked), revoked);
  await step("a revocation with no connections (KV put, no notices): 2 loads", user, { calls: 1, loads: 2, notices: 0 });
}

async function disconnects(user) {
  await recordCounts(user);
  const [connection] = await member("one", await login(user));
  await recordCounts(user);
  const op = await operation();
  let out = await disconnect("one", user, op);
  await check("(disconnect_member with a connection answers 200 and Complete)", complete(out), out);
  await step("disconnect_member with a notice: 2 loads (initial and after room notice)", user, { calls: 1, loads: 2, notices: 1 });
  await connection.close();
  await settle(user, 1);
  await recordCounts(user);
  out = await disconnect("one", user, op);
  await check("(the same disconnect_member sent again answers 200 and Complete)", complete(out), out);
  await step("the same disconnect_member sent again (no notices): 1 load", user, { calls: 1, loads: 1, notices: 0 });
}

// A cookie the site did not issue
async function notIssued(user, extra) {
  await extra.close();
  const live = await login(user);
  await member("one", live);
  // The second session's last connection in room one closed: the room tells the record, after the close
  await settle(user, 3);
  const before = await keys();
  const forged = [...Array.from({ length: 10 }, () => madeUp(live, 1)), ...Array.from({ length: 5 }, () => madeUp(live, 4)), withoutMac(live)];
  let statuses = await times(forged.length, (i) => logout(forged[i]));
  await check("(logouts with a made-up ID or MAC under the user's tag, and with the value of before without a MAC, are answered 200: there is no session to end)", statuses.length === 16 && all(statuses, 200), statuses);
  const some = [...forged.slice(0, 3), forged.at(-1)];
  statuses = await times(4, (i) => handshake(some[i]));
  await check("(their handshakes are a guest's: 401)", all(statuses, 401), statuses);
  await step("16 logouts and 4 handshakes with cookies the site did not issue: the user's record is not called", user, NOTHING);
  const after = await keys();
  await check("... and the session KV is as it was: nothing written, nothing deleted", same(after, before), [before, after]);
  // A made-up tag names a record nobody has: the logout makes none
  const stranger = "cost-stranger";
  const tagOf = (cookie) => cookie.split("=")[1].split(".")[0];
  const crossed = live.replace(tagOf(live), tagOf(await login(stranger)));
  await recordCounts(stranger);
  statuses = [...(await times(5, () => logout(crossed))), ...(await times(5, () => logout(madeUp(live, 0))))];
  await step("10 logouts with another user's tag or a made-up tag: that user's record is not called, and none is made", stranger, { ...NOTHING, stored_bytes: 0 });
  const who = await whoami(live);
  await check("... each answered 200, and the user's own session is as it was", all(statuses, 200) && who === `${user} (paid)`, [statuses, who]);
}

// A cookie whose session has expired
async function expired(user) {
  // Two sessions of 3 seconds: the session KV still shows the first after its expiry (KV keeps a key for 60 seconds
  // at least), and no longer shows the second (taken out, as KV drops a session at its expiry)
  const expiring = await login(user, { seconds: 3 });
  const dropped = await login(user, { seconds: 3 });
  await forget(dropped);
  let who = [await whoami(expiring), await whoami(dropped)];
  await check("(the two sessions are accepted before their expiry, as long as KV shows them)", same(who, [`${user} (paid)`, "guest"]), who);
  await wait(4000);
  await recordCounts(user);
  const before = await keys();
  const answers = await times(10, (i) => post("/logout", { with: true }, i < 5 ? expiring : dropped));
  await step("10 logouts with the cookies of two sessions that have expired, one the session KV still shows and one it does not: the record is not called", user, NOTHING);
  const after = await keys();
  await check("... each answered 200 with the cookie deleted, and the session KV is as it was: nothing written, nothing deleted",
    answers.every(({ status, cookie }) => status === 200 && cookie?.endsWith("=")) && same(after, before), [answers, before, after]);
  const statuses = [await handshake(expiring), await handshake(dropped)];
  who = [await whoami(expiring), await whoami(dropped)];
  await check("... their handshakes are a guest's (401), and so are their pages", all(statuses, 401) && same(who, ["guest", "guest"]), [statuses, who]);
  await step("... and the handshakes reach no record either", user, NOTHING);
}

// Rooms a session left: three sessions (of three users), in two rooms each, that visited 0, 10 and 50 other rooms before
async function roomsLeft() {
  const sessions = [];
  for (const visited of [0, 10, 50]) {
    const user = `cost-rooms-${visited}`;
    await recordCounts(user);
    const cookie = await login(user);
    const connections = await times(2, async (n) => (await member(`${user}-kept-${n}`, cookie))[0]);
    await times(visited, async (n) => (await member(`${user}-visited-${n}`, cookie))[0].close());
    // Two calls for each handshake, and one for each close: the room tells the record that the session left
    const calls = 4 + 3 * visited;
    await step(`a session that visited ${visited} rooms and is in two: two calls for each handshake, one for each room it left`, user, { calls, notices: 0 }, await settle(user, calls));
    sessions.push({ visited, user, cookie, connections });
  }
  // The registrations of the handshakes are kept for their 30 seconds; the logout's save drops them after that
  await wait(31_000);
  for (const session of sessions) {
    const { visited, user, cookie, connections } = session;
    const began = Date.now();
    await logout(cookie);
    session.took = Date.now() - began;
    session.size = (await step(`... its logout, 31 seconds later: the two rooms it is in are told, not the ${visited} it left`, user, { calls: 1, notices: 2 })).stored_bytes;
    const closes = await times(2, (i) => connections[i].read());
    await check("... the logout closed its two connections (4401), and the client answered each close", closes.every((got) => isClose(got, 4401)), closes);
    await wait(1000);
    await step("... the closes the logout made tell the record nothing", user, { calls: 0, record_writes: 0 });
  }
  const sizes = sessions.map(({ size }) => size);
  const took = sessions.map(({ took }) => took);
  await check("the size of the record after the logout does not grow with the rooms the session left (0, 10 and 50)", Math.max(...sizes) - Math.min(...sizes) < 16, sizes);
  await check("the logout of a session that left 50 rooms takes no longer than one that left none, give or take half a second", took[2] < took[0] + 500, took);
}

console.log("\nstep | calls | writes of the record | writes of the alarm | rows written | rows written when every save wrote the record and set the alarm | notices to rooms | bytes stored");
for (const [name, got] of rows) {
  console.log([name, got.calls, got.record_writes, got.alarm_writes, got.record_writes + got.alarm_writes, 2 * got.saves, got.notices, got.stored_bytes].join(" | "));
}
