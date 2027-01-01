// The WebSocket route for members of this test site, on hermet dev (nothing reaches
// Cloudflare):
//   node tests/members.mjs
// It builds the default mode and the stopped mode with hermet build and starts hermet dev on each, on port 8805
// (HERMET names the hermet executable; default: hermet on PATH). The client is in tests/ws.mjs:
//  - who may connect (only_for, limit), and what a callback reads of who connected; and the same limit on a GET API whose
//    member types are on its path and on one with .only_for: it comes after who may ask and after the query, and before
//    the handler. On a route with a {name} in its path, the values share one count, per client and per route
//  - a member who is connected and loses access: the session expires, a logout, revoke_user, a login that ends the
//    earlier session. Nothing arrives after it, and the connection is closed
//  - a login that fails: one refused for its values, one whose new session cannot be stored, and one whose earlier
//    session cannot be ended. The earlier session stays as it was, no cookie is set, and no new session stays in the
//    session KV (the second of these is the one that fails if the earlier session is ended before the new one is
//    stored); and the state of the closing of the earlier session's connections that a login answers
//    (start_with_disconnect)
//  - a handshake and the end of its session that overlap
//  - a user taken out of one room (disconnect_member), its operation IDs and its retries
//  - a room that does not confirm: Pending, the retry by the site, the retry by the record's alarm (and when it
//    comes), and the time at which the record gives up
//  - a record that does not answer: the tries within the call, Unrecorded and the errors, an answer that is lost, and
//    the logout sent again, which asks the record whatever the earlier one told it
//  - a session whose end never reached the record: the room's own check of the session store closes its connection
//    (after a minute, and at once under a fault that makes every send check), a session store that cannot be read,
//    and how many keys a check reads (also more than the 100 of one KV operation)
//  - a session store that cannot be read, at the room's real interval: who is held back in the 10 seconds a room
//    waits after a failed read, and what waits for a room while a read does not answer (3 seconds)
//  - a logout whose markers cannot all be written: when it fails, what stays as it was, and what the logout sent
//    again does. Durable markers still cover a late session after a failed deletion.
//  - a logout with an ID the session KV does not show: a handshake of that session that comes after it, or
//    overlaps it, opens no connection; a session made by logging in again connects; and how many such ends a
//    user's record keeps; and that a cookie the site did not issue (a made-up ID, tag or MAC) is no session's
//    cookie: its logout reaches neither the session KV nor the record
//  - a logout form as a site writes it: a logout that fails sends the browser to the site's own page and deletes
//    no cookie (tests/logout.mjs follows it in a browser)
//  - a mode whose routes are stopped: no connection is accepted, and the end of a session still reaches the record
//    and the rooms (the stopped mode is started on the storage the default mode left), also on a build whose
//    manifest registers no route any more
// The room's faults and the sessions that expire in seconds come from hermet's feature test-faults (Cargo.toml).
import { cpSync, rmSync } from "node:fs";
import { request, seconds, wait } from "../../../scripts/site-test.mjs";
import { B, build, closedWith, connect, disconnect as disconnectWith, enter, fault, forget, keys, login, madeUp, member, notify, operation, post, recordCounts, recordFault, revoke as revokeWith, settle as settleWithin, state, whoami, withDev, withoutMac } from "./site.mjs";
import { check, isClose, isGone, isNone, quiet, same } from "./ws.mjs";

// --- Calls ------------------------------------------------------------------------------------------------------------

const ENDED = 4401, REMOVED = 4403;

const storedSessions = () => keys("default", "session:");
const isGuest = async (cookie) => (await whoami(cookie)) === "guest";
const isPaid = async (cookie, user) => (await whoami(cookie)) === `${user} (paid)`;
/** The status of a handshake at the members' route with this cookie. */
const handshake = (room, cookie) => connect(`/members/${room}/ws`, { headers: [`Cookie: ${cookie}`] });

/**
 * A logout with the call that answers the state of the closing: the status, the answer and the cookie it sets.
 * `marker`: a write that fails (ended-ref: the marker a room reads; ended: the logout marker; delete: the deletion of
 * the stored session).
 */
const logoutWith = (cookie, marker) => post("/logout", { with: true, marker_fault: marker }, cookie);
const logout = async (cookie) => (await logoutWith(cookie)).answer;
/** The logout with the call of before, which answers nothing of the closing. */
const logoutBefore = async (cookie) => (await post("/logout", { with: false }, cookie)).answer;
/** The logout as a site's form writes it: the status, where the answer sends the browser, and the Set-Cookie line. */
async function logoutForm(cookie, marker) {
  const { status, headers } = await request(B + "/logout-form", { form: marker ? { marker_fault: marker } : {}, headers: { cookie } });
  return { status, to: headers.location, cleared: headers["set-cookie"]?.[0] };
}
/**
 * A login from a browser that has a session. `more.with`: the call that answers the state of the closing;
 * `more.value_key`: the key of a first value; `more.marker_fault`: a write that fails, as in `logoutWith`, or save: the
 * write of the new session.
 */
const loginWith = (user, cookie, more) => post("/login", { user, ...more }, cookie);
/** Puts back the stored session `forget` took out: what a location shows that has not seen a logout's deletion yet. */
const remember = (cookie) => post("/remember", {}, cookie);
/** A logout of a session of the user's that the session KV does not show where it arrives. */
async function unseenLogout(user) {
  const cookie = await login(user);
  await forget(cookie);
  return logoutWith(cookie);
}
const retry = async (value) => (await post("/retry", { value: value ?? "" })).answer;
const revoke = async (user, operation) => (await revokeWith(user, { with: true, operation })).answer;
const disconnect = async (room, user, operation) => (await disconnectWith(room, user, operation)).answer;
const ofRoom = (at) => async (room) => (await post(at, { room })).answer;
/** When the room lost each notice under the fault lose-notices (Unix milliseconds). */
const lost = ofRoom("/lost");
/** How many keys the room read from the session KV in each check of its members' sessions, since a fault was last set. */
const checks = ofRoom("/checks");
/** How many times the room deserialized a socket's Kept attachment, and queried runtime::cookie_key across JS FFI. */
const deserializations = ofRoom("/deserializations");
const keyLookups = ofRoom("/key-lookups");
const settle = (user, calls, limit = 10_000) => settleWithin(user, calls, limit);

/**
 * Sends a notice to a room from a handler. Whether this client receives it (after what the room said of connections
 * that closed), and what was sent and received.
 */
async function hears(client, room, text, limit = 5000) {
  const sent = await notify("members", room, { text });
  let got = await client.line(limit);
  while (got.kind === "left") got = await client.line(limit);
  return [got.kind === "notice" && got.text === text, [sent, got]];
}
/** Everything the client receives within a time. */
async function linesFor(client, time) {
  const [got, until] = [[], Date.now() + time];
  while (Date.now() < until) {
    const line = await client.line(Math.max(50, until - Date.now()));
    if (isNone(line) || isGone(line)) break;
    got.push(line);
  }
  return got;
}
/** A handshake that is answered later, beside the test: await it for its status and head. */
const later = (room, cookie) => connect(`/members/${room}/ws`, { headers: [`Cookie: ${cookie}`], timeout: 60_000 }).catch((error) => ({ head: String(error) }));
const waitUntil = (at) => wait(Math.max(0, at - Date.now()));
/** The counts of the limits start again with each minute of the clock: does not start near the end of one. */
async function earlyInTheMinute() {
  const second = seconds() % 60;
  if (second > 45) await wait((61 - second) * 1000);
}
const all = (values, value) => values.every((one) => one === value);
async function times(n, call) {
  const answers = [];
  for (let i = 0; i < n; i++) answers.push(await call(i));
  return answers;
}

// --- The default mode ---------------------------------------------------------------------------------------------------

let said;
// The sessions the stopped mode is asked about, further down
const through = {};

build("default");
await withDev("default", async (log) => {
  said = log;
  const beside = Promise.allSettled([slowChecks(), slowWaits()]);
  const first = await whoMayConnect();
  await limits();
  await limitOfAGetApi();
  await crossedTag();
  await losesAccess(first);
  await expiry(first.u2);
  await callsOfBefore();
  await failedLogins();
  for (const [how, end] of [["logout", logout], ["revoke_user", (cookie, user) => revoke(user)]]) await overlaps(how, end);
  await roomsLeft();
  await departures();
  const u7 = await disconnectMember();
  await overlapsOfDisconnect(u7);
  await notConfirmed(u7);
  await endNotConfirmed();
  await revocationNotConfirmed();
  await recordTriesAgain();
  await recordDoesNotAnswer();
  await recordDoesNotAnswerOthers();
  await roomChecks();
  await storeNotReadable();
  await manyKeys();
  await countedLookups();
  const other = await markersNotWritten();
  await unseenSessions(other);
  await unseenAndConnecting();
  await notIssued();
  await fullRecord();
  for (const { status, reason } of await beside) if (status === "rejected") throw reason;
  await check("the Gate and the rooms say in the log why a connection was refused", said().includes("the record refuses it") && said().includes("the session can no longer be used"), said().slice(-1500));
  await beforeTheStop();
});

/** What takes the 30 seconds of a registration, or the time until the record gives up. Runs beside the rest. */
async function slowChecks() {
  // A registration is good for 30 seconds: the site's function takes longer
  const late = later("slow-31000-late", await login("late"));
  // ... and one that was used in time, whose socket would open after the time
  await fault("late-accept", "slow-accept:31000");
  const lateAccept = later("late-accept", await login("late2"));
  // A room that never confirms, and a session that expires in 8 seconds: the record's alarm gives up once the
  // session has expired and the registration's time is over
  await fault("never", "lose-notices");
  const short = await login("never", { seconds: 8 });
  const [never] = await member("never", short);
  const ended = await logout(short);
  await check("never confirmed: the logout answers Pending", ended.closing === "pending" && ended.retry, ended);
  await check("never confirmed: the room's alarm closes the connection at the session's expiry", ...(await closedWith(never, ENDED, 20_000)));
  let again = await retry(ended.retry);
  await check("never confirmed: the expiry is not a confirmation (the state is still Pending while the record tries)", again.closing === "pending", again);
  // The room's own check, at its real interval: a session whose end the record never heard of (it fails all three
  // tries of the call of before, which answers nothing about it)
  const began = Date.now();
  const [k1, k2] = [await login("k1"), await login("k2")];
  const [gone] = await member("minute", k1);
  const [stays] = await member("minute", k2);
  await recordFault("k1", "fail:3");
  await logoutBefore(k1);
  let [ok, got] = await hears(gone, "minute", "within the minute");
  let read = await checks("minute");
  await check("the room's check: a session the Gate confirmed less than a minute ago is not read again (its connection still receives, and no key was read)",
    ok && (await isGuest(k1)) && same(read, []), [got, read]);
  await stays.line();
  let refused = await late;
  await check("a registration past its 30 seconds does not open a connection (the function took 31 seconds); 403", refused.status === 403, refused.head);
  refused = await lateAccept;
  await check("a registration used in time does not open a connection after its 30 seconds (the room took 31 seconds); 403", refused.status === 403, refused.head);
  await wait(3000);
  again = await retry(ended.retry);
  await check("never confirmed: after the time fixed with the end, the answer is ExpiredUnconfirmed", again.closing === "expired unconfirmed", again);
  await waitUntil(began + 62_000);
  [ok, got] = await hears(stays, "minute", "after the minute");
  const [closed, was] = await closedWith(gone, ENDED);
  await check("the room's check: a minute after the handshake, the next send reads the session store and closes the connection of the ended session (4401), which receives nothing",
    closed && was[2] === "the session has ended", was);
  read = await checks("minute");
  await check("... the member whose session is valid receives the message, and one check read four keys (two sessions, two users)", ok && same(read, [4]), [got, read]);
  [ok, got] = await hears(stays, "minute", "right after");
  read = await checks("minute");
  await check("... and the send after it reads nothing: the session was confirmed a moment ago", ok && same(read, [4]), [got, read]);
}

/**
 * A session store that cannot be read, at the room's real interval (a check a minute for a connection): the 10 seconds
 * a room waits after a failed read, and what waits for a room during a read. Runs beside the rest.
 */
async function slowWaits() {
  const [q1, q3] = [await login("q1"), await login("q3")];
  const [a] = await member("wait", q1);
  const [s1] = await member("stall", q3);
  const aJoined = Date.now();
  await fault("wait", "fail-reads-of:q1");
  await wait(4000);
  const bBegan = Date.now();
  const [b] = await member("wait", await login("q2"));
  const bJoined = Date.now();
  // a is due and b is not: the read of a's markers fails, which begins the room's wait
  await waitUntil(aJoined + 60_500);
  const failedAt = Date.now();
  let [ok, got] = await hears(b, "wait", "a is due");
  let [nothing, was] = await quiet(a, 1000);
  let read = await checks("wait");
  await check("the room's wait, at the real interval: a member whose session was confirmed less than a minute ago receives; the one that is due and whose marker cannot be read receives nothing (one check, two keys)",
    failedAt < bBegan + 59_000 && ok && nothing && same(read, [2]), [failedAt - bBegan, got, was, read]);
  // b becomes due within the 10 seconds after the failed read: the room does not read, and b is held back too
  await waitUntil(bJoined + 60_500);
  const within = Date.now() - failedAt;
  await notify("members", "wait", { text: "b is due within the wait" });
  const [nothingB, wasB] = await quiet(b, 1500);
  const [nothingA, wasA] = await quiet(a, 300);
  read = await checks("wait");
  await check("... a member who becomes due within the 10 seconds after the failed read is not checked either: the room reads nothing, and that member receives nothing although nothing is wrong with their session",
    within < 9000 && nothingB && nothingA && same(read, [2]), [within, wasB, wasA, read]);
  // After the 10 seconds the room reads again: b's markers are read, a's still fail
  await waitUntil(failedAt + 12_500);
  [ok, got] = await hears(b, "wait", "after the wait");
  [nothing, was] = await quiet(a, 1000);
  read = await checks("wait");
  await check("... after the 10 seconds the room reads again (four keys): that member receives again, and the one whose marker cannot be read still receives nothing and is still connected",
    ok && nothing && same(read, [2, 4]), [got, was, read]);
  await fault("wait", "");
  await check("... and once the marker can be read, the held member receives again", ...(await hears(a, "wait", "the marker can be read again")));

  // A read that does not answer: the room gives it 3 seconds, and what reaches the room meanwhile waits for it
  await fault("stall", "stall-reads");
  const q4 = await login("q4");
  const timed = async (call) => {
    const began = Date.now();
    return [await call(), Date.now() - began];
  };
  const sending = timed(() => notify("members", "stall", { text: "KV does not answer" }));
  await wait(500);
  const [[s2, hello], handshakeTook] = await timed(() => member("stall", q4));
  const [answer, sendTook] = await sending;
  [nothing, was] = await quiet(s1, 1000);
  await check("a read that does not answer is given 3 seconds: the send that waited for it took 3 to 5 seconds, the member that was due receives nothing and stays connected",
    3000 <= sendTook && sendTook < 5000 && nothing, [sendTook, answer, was]);
  await check("... and what reaches the room meanwhile waits for the read: a handshake that came 0.5 seconds into it was answered when it was over (after 2 to 4.5 seconds), and then as usual",
    hello && 2000 <= handshakeTook && handshakeTook < 4500, [handshakeTook, hello]);
  await fault("stall", "");
  [ok, got] = await hears(s1, "stall", "KV answers again");
  const also = await s2.line();
  await check("... with KV answering again both receive", ok && also.text === "KV answers again", [got, also]);
}

// Returns the sessions and connections that `losesAccess` goes on with
async function whoMayConnect() {
  let c = await connect("/members/a/ws");
  await check("only_for: a guest is answered 401", c.status === 401, c.head);
  c = await handshake("a", await login("f1", { member: "free" }));
  await check("only_for: a member of another type is answered 403", c.status === 403, c.head);
  const u1 = await login("u1");
  c = await connect("/members/a/ws", { headers: [`Cookie: ${u1}`], origin: "https://evil.example" });
  await check("only_for: a member's handshake from another site is answered 403", c.status === 403, c.head);
  const [a1, hello] = await member("a", u1);
  await check("only_for: a member of the type connects, and the callback reads the user and the member type the Gate confirmed",
    a1.status === 101 && hello.user === "u1" && hello.member === "paid" && hello.route === "members", [a1.head, hello]);
  const [g, asGuest] = await enter("a");
  await check("a guest on a route for everyone has no user", g.status === 101 && asGuest.user === null && asGuest.member === null, asGuest);
  const [p, asUser] = await member("a", u1, "rooms");
  await check("a visitor who is logged in connects to a route for everyone as that user", p.status === 101 && asUser.user === "u1" && asUser.member === "paid", asUser);
  // A room still running the query-only protocol refuses the new upgrade during rollout
  const rollout = await login("rollout");
  await fault("rollout", "query-only-room");
  const [old] = await member("rollout", rollout);
  await check("an older room's internal 400 gives the browser 503 without a query fallback", old.status === 503, old.head);
  await fault("rollout", "");
  const [fresh, greeting] = await member("rollout", rollout);
  await check("a fresh handshake succeeds once the room upgrades", fresh.status === 101 && greeting.user === "rollout", greeting);
  await fresh.close();
  return { u1, u2: await login("u2"), a1, p };
}

async function limits() {
  let codes = await times(5, async () => (await connect("/limited/ws")).status);
  await check("limit: the handshakes over the route's limit are answered 429", same(codes, [101, 101, 101, 429, 429]), codes);
  // A route with a room's name in its path has one count, not one for each room: with a brake and with an exact
  // limit, per client and per route. The two brakes use one binding and the exact limits one table, and what is
  // counted at one route is not counted at another
  const [first, second] = [await login("limit-first"), await login("limit-second")];
  await earlyInTheMinute();
  codes = await times(5, async () => (await connect("/limited/exact/ws")).status);
  await check("exact limit: the handshakes over the route's limit are answered 429", same(codes, [101, 101, 101, 429, 429]), codes);
  for (const kind of ["brake", "exact"]) {
    const connects = async (path, cookie) => {
      const c = await connect(`/limited/${kind}/${path}/ws`, { headers: [`Cookie: ${cookie}`] });
      // An exact limit knows the end of its window, and says it
      return (c.header("retry-after") !== undefined) === (c.status === 429 && kind === "exact") ? c.status : c.head;
    };
    codes = await times(5, (i) => connects(`per-client/${"abcda"[i]}`, first));
    await check(`${kind}, per_client on a route with {room}: one user's handshakes share a count whatever the room is`, same(codes, [101, 101, 101, 429, 429]), codes);
    codes = await times(4, (i) => connects(`per-client/${"abcd"[i]}`, second));
    await check(`${kind}, per_client on a route with {room}: another user has a count of their own`, same(codes, [101, 101, 101, 429]), codes);
    codes = await times(5, (i) => connects(`per-route/${"abcda"[i]}`, i % 2 ? second : first));
    await check(`${kind}, per_route on a route with {room}: everyone's handshakes share one count whatever the room is`, same(codes, [101, 101, 101, 429, 429]), codes);
  }
}

// The limit of a GET API: 3 a minute for one visitor
async function limitOfAGetApi() {
  /** A GET as a page of the site sends it. */
  const asked = (at, cookie, { method, headers } = {}) => request(B + at, { method, headers: { "sec-fetch-site": "same-origin", cookie, ...headers } });
  const status = async (...args) => (await asked(...args)).status;
  const [paid, free] = [await login("limit-paid"), await login("limit-free", { member: "free" })];
  // One for a member type (only_for), and one for whoever asks (a path alone)
  for (const [at, members] of [["/limited/on-the-path", true], ["/limited/whoever", false]]) {
    await earlyInTheMinute();
    if (members) {
      const refused = [await times(4, () => status(at)), await times(4, () => status(at, free))];
      await check(`${at}: a guest gets 401 and another member type 403, also more often than the limit`, all(refused[0], 401) && all(refused[1], 403), refused);
    }
    const broken = await times(4, () => status(`${at}?q=%zz`, paid));
    await check(`${at}: a broken query is a 400, also more often than the limit`, all(broken, 400), broken);
    const got = [];
    for (const options of [{}, { method: "HEAD" }, { headers: { range: "bytes=0-0" } }, {}, { method: "HEAD" }]) got.push(await asked(at, paid, options));
    await check(`${at}: what was refused is not counted, a HEAD and a Range are, and the fourth is a 429`, same(got.map((one) => one.status), [200, 200, 200, 429, 429]), got);
    await check(`${at}: the handler ran for the three requests that were let in, and for no other`, got[0].body === "1" && got[2].body === "3", got);
    const after = [await status(at), await status(at, free)];
    if (members) await check(`${at}, over the limit: a guest still gets 401 and another member type 403`, same(after, [401, 403]), after);
    else await check(`${at}, over the limit for one user: a guest and another user have counts of their own`, same(after, [200, 200]), after);
  }
  // A route with a value in its path has one count, not one for each value. The two routes use the same binding, and
  // what is counted at one is not counted at the other
  const paid2 = await login("limit-paid2");
  await earlyInTheMinute();
  let got = await times(5, async (i) => {
    const { status, body } = await asked(`/limited/per-client/${[1, 2, 3, 4, 1][i]}`, paid);
    return [status, body];
  });
  const over = [429, "Too Many Requests"];
  await check("per_client on /limited/per-client/{id}: one user's requests share a count whatever the id is", same(got, [[200, "1"], [200, "2"], [200, "3"], over, over]), got);
  got = await times(4, (i) => status(`/limited/per-client/${i + 1}`, paid2));
  await check("per_client on /limited/per-client/{id}: another user has a count of their own", same(got, [200, 200, 200, 429]), got);
  got = await times(6, (i) => status(`/limited/per-route/${[1, 2, 3, 4, 5, 1][i]}`, [paid, paid2, paid, paid2, paid, paid][i]));
  await check("per_route on /limited/per-route/{id}: everyone's requests share one count whatever the id is", same(got, [200, 200, 200, 429, 429, 429]), got);
}

// A session's cookie with another user's tag in place of its own is not a value the site issued (the MAC is
// over the tag and the ID): it cannot authenticate, and a logout with it ends nothing
async function crossedTag() {
  const [own, other] = [await login("tag-own"), await login("tag-other")];
  const [mine] = await member("crossed", own);
  const [theirs] = await member("crossed", other);
  const tagOf = (cookie) => cookie.split("=")[1].split(".")[0];
  const crossed = own.replace(tagOf(own), tagOf(other));
  await check("a cookie with a different owner's tag is refused", crossed !== own && (await isGuest(crossed)), crossed);
  let out = await logout(crossed);
  // One notice to the room: both connections are in it, and each receives it
  const text = "after a logout with a crossed cookie";
  await notify("members", "crossed", { text });
  const got = [await mine.line(5000), await theirs.line(5000)];
  const heard = (one) => one.kind === "notice" && one.text === text;
  await check("logout with a mismatched tag ends nothing: the session of its ID is still accepted, and its connection receives", heard(got[0]) && (await isPaid(own, "tag-own")), [out, got[0]]);
  await check("the owner of the supplied tag stays connected", heard(got[1]), got[1]);
  out = await logout(own);
  const [ok, was] = await closedWith(mine, ENDED, 5000);
  await check("... and the logout with the session's own cookie closes its connection", ok && out.closing === "complete", [out, was]);
  await theirs.close();
}

// A member who only listens, and loses access: a logout, and a revocation
async function losesAccess({ u1, u2, a1, p }) {
  const [a2] = await member("a", u2);
  const [b1] = await member("b", u1);
  let [ok, got] = await hears(a1, "a", "to a");
  const also = await a2.line();
  await check("members: a handler's message reaches the members connected to the room", ok && same(also, got[1]), [got, also]);
  await check("members: ... and no connection in another room", isNone(await b1.read(500)));
  const ended = await logout(u1);
  await check("logout: end_with_disconnect answers Complete, with no value for a retry", same(ended, { closing: "complete", retry: null, operation: null, error: null }), ended);
  let closes = await times(3, (i) => closedWith([a1, b1, p][i], ENDED));
  await check("logout: the session's connections are closed with 4401, in every room and on a route for everyone", closes.every(([ok]) => ok), closes);
  await check("logout: another member's connection in the room stays, and receives", ...(await hears(a2, "a", "after the logout")));
  await check("logout: the session is no session any more", await isGuest(u1));
  const c = await handshake("a", u1);
  await check("logout: a handshake with the ended session is answered 401", c.status === 401, c.head);

  const sessions = [await login("u3"), await login("u3")];
  const connections = [(await member("a", sessions[0]))[0], (await member("b", sessions[1]))[0]];
  const done = await revoke("u3");
  await check("revoke_user_with_disconnect answers Complete, with the operation ID Hermet made", done.closing === "complete" && /^[0-9a-f-]{36}$/.test(done.operation), done);
  closes = await times(2, (i) => closedWith(connections[i], ENDED));
  await check("revoke_user: the connections of every session of the user are closed with 4401", closes.every(([ok]) => ok), closes);
  await check("revoke_user: ... and the sessions are no sessions any more", (await isGuest(sessions[0])) && (await isGuest(sessions[1])));
}

// Expiry: the time is read at each send, and the room's alarm closes the connection
async function expiry(u2) {
  let [e] = await member("expiry", await login("u4", { seconds: 3 }));
  await check("expiry: before the time, the connection receives", ...(await hears(e, "expiry", "before the expiry")));
  let [ok, got] = await closedWith(e, ENDED);
  await check("expiry: at the time, the room's alarm closes the connection with 4401", ok && got[2].includes("expired"), got);
  // An earlier alarm runs while the next connection waits to be accepted
  const [first, greeting] = await member("overlap-expiry", await login("earlier", { seconds: 3 }));
  await fault("overlap-expiry", "slow-accept:4000");
  const [next] = await member("overlap-expiry", await login("later", { seconds: 8 }));
  [ok, got] = await closedWith(first, ENDED);
  // Answering the first close can deliver that member's departure before the next close
  let nextGot = await next.line();
  if (nextGot.kind === "left" && nextGot.connection === greeting.connection) nextGot = await next.line();
  await check("expiry: an alarm during acceptance leaves the next connection its own alarm", ok && isClose(nextGot, ENDED), [got, nextGot]);
  // ... with the alarm held back: nothing is sent after the time, also while the connection is still open
  await fault("expiry2", "skip-alarm");
  [e] = await member("expiry2", await login("u4", { seconds: 3 }));
  const [other] = await member("expiry2", u2);
  await wait(3500);
  [ok, got] = await hears(other, "expiry2", "after the expiry");
  const still = await e.read(1000);
  await check("expiry: a message sent after the time and before the connection is closed reaches the others, and not that connection", ok && isNone(still), [got, still]);
  e.say({ text: "from an expired session" });
  [ok, got] = await closedWith(e, ENDED);
  const heard = await other.read(1000);
  await check("expiry: a message from that connection reaches no callback, and closes it with 4401", ok && !(heard[0] === "text" && heard[1].includes("from an expired session")), [got, heard]);
  await other.close();
}

// The calls of before: end, a login that ends the earlier session, revoke_user
async function callsOfBefore() {
  let u5 = await login("u5");
  let [c] = await member("a", u5);
  const out = await logoutBefore(u5);
  await check("end (the call of before) answers as before", same(out, { closing: null, retry: null, operation: null, error: null }), out);
  await check("end (the call of before) closes the session's connections", ...(await closedWith(c, ENDED)));
  u5 = await login("u5");
  [c] = await member("a", u5);
  const u5b = (await loginWith("u5", u5)).cookie;
  const [ok, got] = await closedWith(c, ENDED);
  await check("a login that ends the earlier session closes that session's connections", ok && (await isGuest(u5)) && (await isPaid(u5b, "u5")), got);
  [c] = await member("a", u5b);
  await revokeWith("u5");
  await check("revoke_user (the call of before) closes the connections of the user's sessions", ...(await closedWith(c, ENDED)));
}

// A login that fails leaves the earlier session; and the state of the closing a login answers
async function failedLogins() {
  const f1 = await login("f1");
  const [cf] = await member("fail", f1);
  const before = await storedSessions();
  /** A login that fails with this status sets no cookie, and the earlier session is still accepted. */
  const fails = async (name, status, more, text) => {
    const answer = await loginWith("f1", f1, more);
    const [ok, got] = text ? await hears(cf, "fail", text) : [true];
    await check(name, answer.status === status && answer.cookie === undefined && (await isPaid(f1, "f1")) && ok, [answer, got]);
  };
  const nothingStored = async (name) => {
    const now = await storedSessions();
    await check(name, same(now, before), [before, now]);
  };
  await fails("a login refused for its values (400) sets no cookie: the earlier session is still accepted and its connection receives", 400, { value_key: "a b" }, "after a login refused for its values");
  await nothingStored("... and nothing was written to the session KV");
  await fails("... the same with the call that answers the state of the closing", 400, { with: true, value_key: "a b" });
  // The new session cannot be stored. It is written before the earlier session is ended, so nothing has changed:
  // with the earlier session ended first, this login would leave the visitor logged out
  for (const [how, more] of [["start", {}], ["start_with_disconnect", { with: true }]]) {
    await fails(`a login whose new session cannot be stored (${how}) fails (500) and sets no cookie: the earlier session is still accepted and its connection receives`, 500, { marker_fault: "save", ...more }, `after a login whose session could not be stored (${how})`);
    await nothingStored("... and nothing was written to the session KV");
  }
  // The earlier session's first marker (the one a room reads) cannot be written: nothing of it has changed
  await fails("a login whose earlier session cannot be ended (the marker a room reads is not written) fails (500) and sets no cookie: the earlier session is still accepted and its connection receives", 500, { marker_fault: "ended-ref" }, "after a login that could not end the earlier session");
  await nothingStored("... and the new session is not left in the session KV");
  // The logout marker cannot be written (the marker a room reads was written before it): the session is accepted
  await fails("a login whose earlier session cannot be ended (the logout marker is not written) fails (500) and sets no cookie: the earlier session is still accepted", 500, { marker_fault: "ended" });
  await nothingStored("... and the new session is not left in the session KV");

  // The login sent again ends the earlier session and answers the closing of its connections
  const f2 = await login("f2");
  const [cf2] = await member("fail", f2);
  let logged = await loginWith("f2", f2, { with: true });
  let [ok, got] = await closedWith(cf2, ENDED);
  await check("start_with_disconnect: the login answers the new session's cookie and Complete once the room has closed the earlier session's connection",
    logged.status === 200 && logged.answer.closing === "complete" && logged.answer.retry === null && ok && (await isGuest(f2)) && (await isPaid(logged.cookie, "f2")), [logged, got]);
  logged = await loginWith("f3", undefined, { with: true });
  const f3 = logged.cookie;
  await check("start_with_disconnect: a login that replaces no session answers Complete", logged.status === 200 && logged.answer.closing === "complete" && (await isPaid(f3, "f3")), logged);
  // The record does not answer: the login succeeds, and says that the record is not known to have the end
  const [cf3] = await member("fail", f3);
  await recordFault("f3", "fail:3");
  logged = await loginWith("f3", f3, { with: true });
  await check("start_with_disconnect: when the record of the user's connections does not answer, the login succeeds and answers Unrecorded with the value to retry with",
    logged.status === 200 && logged.answer.closing === "unrecorded" && logged.answer.retry && (await isGuest(f3)) && (await isPaid(logged.cookie, "f3")), logged);
  const again = await retry(logged.answer.retry);
  [ok, got] = await closedWith(cf3, ENDED);
  await check("... retry_session_disconnect with that value closes the earlier session's connection (Complete)", again.closing === "complete" && ok, [again, got]);
}

// A handshake and the end of its session that overlap
async function overlaps(how, end) {
  // The end returns after the registration and before the room asks
  let u6 = await login("u6");
  let c = later("slow-2500-x", u6);
  await wait(1000);
  let ended = await end(u6, "u6");
  await check(`overlap, ${how}: the end between the registration and the room's question answers Complete (no room has a connection)`, ended.closing === "complete", ended);
  c = await c;
  await check(`overlap, ${how}: ... and the room's question is refused: no connection opens; 401`, c.status === 401, c.head);
  // The room has asked and has not finished accepting when the notice arrives
  await fault("slow-room", "slow-accept:2500");
  u6 = await login("u6");
  c = later("slow-room", u6);
  await wait(1200);
  ended = await end(u6, "u6");
  await check(`overlap, ${how}: the end while the room is accepting answers Complete`, ended.closing === "complete", ended);
  c = await c;
  await check(`overlap, ${how}: ... and the connection is not accepted; 401`, c.status === 401, c.head);
  await fault("slow-room", "");
}

// Rooms a session left. The room tells the user's record when a session's last connection in it closes, and the record
// takes the room out of the session's list: the session's end tells the rooms that are left. A room that can still hold
// a connection of the session stays in the list, and its connections are closed before the end answers Complete
async function roomsLeft() {
  await twoTabs();
  // A reconnect after the room was left: the handshake puts the room back in the list
  let cookie = await login("again");
  const [gone] = await member("again-1", cookie);
  await recordCounts("again");
  await gone.close();
  const left = await settle("again", 1);
  const [back] = await member("again-1", cookie);
  let out = await logout(cookie);
  let [ok, got] = await closedWith(back, ENDED);
  let told = await recordCounts("again");
  await check("a reconnect to a room the session left: the logout tells the room again and closes the new connection (Complete)",
    left.calls === 1 && back.status === 101 && out.closing === "complete" && ok && told.notices === 1, [left, out, got, told]);

  // Closes that were interrupted: the client's connection is cut without a Close frame, the connection fails
  // (connection-error), and a failure whose attachment could not be cleared (failed-clear, claimed by the close
  // that follows). Each tells the record once that the session left, and the logout tells no room
  for (const kind of ["cut", "connection-error", "failed-clear"]) {
    const user = `cut-${kind}`;
    cookie = await login(user);
    const [leaving, hello] = await member(user, cookie);
    await recordCounts(user);
    if (kind === "cut") leaving.cut();
    else {
      await fault(user, `${kind}:${hello.connection}`);
      await closedWith(leaving, 1011);
    }
    const left = await settle(user, 1);
    await wait(500);
    const more = await recordCounts(user);
    out = await logout(cookie);
    told = await recordCounts(user);
    await check(`an interrupted close (${kind}): the record is told once that the session left, and the logout tells no room (Complete)`,
      left.calls === 1 && more.calls === 0 && out.closing === "complete" && told.notices === 0, [left, more, out, told]);
  }

  // A connection being accepted while the session's other connections in the room close: the room says nothing
  // of leaving until it is accepted, and the logout after it closes it
  cookie = await login("entering");
  const [staying] = await member("entering-1", cookie);
  await recordCounts("entering");
  await fault("entering-1", "slow-accept:3000");
  const entering = later("entering-1", cookie);
  await wait(1200);
  await fault("entering-1", "");
  const [quick] = await member("entering-1", cookie);
  await quick.close();
  await staying.close();
  const c = await entering;
  if (c.status === 101) await c.line();
  const meanwhile = await settle("entering", 4, 2000);
  out = await logout(cookie);
  [ok, got] = c.status === 101 ? await closedWith(c, ENDED) : [false, c.head];
  told = await recordCounts("entering");
  await check("a connection accepted while the session's other connections in the room closed: the record is not told that the session left, and the logout closes it (Complete)",
    meanwhile.calls === 4 && out.closing === "complete" && ok && told.notices === 1, [meanwhile, out, got, told]);

  // A user taken out of a room (disconnect_member): the closes tell the record, and the session's logout later
  // tells no room
  cookie = await login("taken");
  const [taken] = await member("taken-1", cookie);
  await recordCounts("taken");
  out = await disconnect("taken-1", "taken", await operation());
  [ok, got] = await closedWith(taken, REMOVED);
  // The call of disconnect_member, and the room's after the close
  await settle("taken", 2);
  const out2 = await logout(cookie);
  told = await recordCounts("taken");
  await check("disconnect_member: the closes it made take the room out of the session's list, and a later logout tells no room",
    out.closing === "complete" && ok && out2.closing === "complete" && told.notices === 0, [out, got, out2, told]);
}

async function twoTabs() {
  // The first tab's close tells the record nothing; the second's does
  let cookie = await login("tabs");
  let [first] = await member("tabs-1", cookie);
  let [second] = await member("tabs-1", cookie);
  const [elsewhere] = await member("tabs-2", cookie);
  await recordCounts("tabs");
  await first.close();
  await wait(1000);
  const one = await settle("tabs", 1, 1000);
  await second.close();
  const two = await settle("tabs", 1);
  await check("two tabs in one room: the close of the first tells the record nothing, the close of the second tells it once", one.calls === 0 && two.calls === 1, [one, two]);
  let out = await logout(cookie);
  let [ok, got] = await closedWith(elsewhere, ENDED);
  let told = await recordCounts("tabs");
  await check("... the logout tells the one room the session is still in, and closes its connection (Complete)", out.closing === "complete" && ok && told.notices === 1, [out, got, told]);
  // The logout while both are open: the room is told once and closes both
  cookie = await login("tabs");
  [first] = await member("tabs-3", cookie);
  [second] = await member("tabs-3", cookie);
  await recordCounts("tabs");
  out = await logout(cookie);
  [ok, got] = await closedWith(first, ENDED);
  const [ok2, got2] = await closedWith(second, ENDED);
  told = await recordCounts("tabs");
  await wait(1000);
  const after = await recordCounts("tabs");
  await check("two tabs in one room at the logout: one notice closes both (Complete), and their closes tell the record nothing",
    out.closing === "complete" && ok && ok2 && told.notices === 1 && after.calls === 0, [out, got, got2, told, after]);
}

async function departures() {
  // A terminal error claims the departure only if it can consume the attachment
  for (const kind of ["connection-error", "failed-clear"]) {
    const [watcher] = await member(kind, await login("watcher"));
    const [leaving, hello] = await member(kind, await login("leaving"));
    const clears = kind === "connection-error";
    await fault(kind, `${kind}:${hello.connection}`);
    const before = clears ? [await watcher.line()] : await linesFor(watcher, 500);
    const [ok, got] = await closedWith(leaving, 1011);
    const after = clears ? [] : [await watcher.line()];
    const more = await linesFor(watcher, 500);
    const left = { kind: "left", connection: hello.connection, user: "leaving" };
    await check(`${kind}: exactly one departure, reported by the first event that clears the attachment`,
      ok && same([before, after, more], clears ? [[left], [], []] : [[], [left], []]), [before, got, after, more]);
    await watcher.close();
  }

  // A room upgraded with old attachments still reports the connection's departure
  let [watcher] = await member("rollout", await login("watcher"));
  let [leaving, hello] = await member("rollout", await login("leaving"));
  await fault("rollout", `legacy-attachment:${hello.connection}`);
  await notify("members", "rollout", { text: "after rollout" });
  const [ok, got] = await closedWith(leaving, ENDED);
  const left = { kind: "left", connection: hello.connection, user: "leaving" };
  const lines = [await watcher.line(), await watcher.line(), ...(await linesFor(watcher, 500))];
  await check("a legacy connection closes before delivery and reports exactly one departure", ok && lines.filter((line) => same(line, left)).length === 1, [got, lines]);
  await watcher.close();

  // Permission ends when the room confirms, even while the close handshake is pending
  for (const [kind, code] of [["remove", REMOVED], ["logout", ENDED]]) {
    const name = `closing-${kind}`;
    const cookie = await login(name);
    [watcher] = await member(name, await login("watcher"));
    [leaving] = await member(name, cookie);
    const out = kind === "remove" ? await disconnect(name, name, await operation()) : await logout(cookie);
    const frame = await leaving.read(5000, { answerClose: false });
    leaving.say({ text: "during close" });
    const heard = await linesFor(watcher, 1000);
    await check(`${kind}: messages stop before the peer answers the close`, out.closing === "complete" && isClose(frame, code) && heard.length === 0, [out, frame, heard]);
    await leaving.close(code);
    await watcher.close();
  }
}

// A user taken out of one room. Returns the user's session
async function disconnectMember() {
  const [u7, u7b, u8] = [await login("u7"), await login("u7"), await login("u8")];
  let [a7] = await member("a", u7);
  const [a7b] = await member("a", u7b);
  const [b7] = await member("b", u7);
  const [a8] = await member("a", u8);
  const op = await operation();
  let out = await disconnect("a", "u7", op);
  await check("disconnect_member answers Complete", out.closing === "complete", out);
  const closes = await times(2, (i) => closedWith([a7, a7b][i], REMOVED));
  await check("disconnect_member: the user's connections in the room are closed with 4403, for every session of theirs", closes.every(([ok]) => ok), closes);
  const heard = [await hears(b7, "b", "to b"), await hears(a8, "a", "to a")];
  await check("disconnect_member: the user's connection in another room stays open, and another user's in the room", heard.every(([ok]) => ok), heard);
  await check("disconnect_member: the session is still valid", await isPaid(u7, "u7"));
  [a7] = await member("a", u7);
  await check("disconnect_member: a later handshake is the function's to decide (here it lets the user in)", a7.status === 101, a7.head);
  out = await disconnect("a", "u7", op);
  let [ok, got] = await hears(a7, "a", "after the second call");
  await check("disconnect_member: a call under the same operation ID closes nothing permitted since", out.closing === "complete" && ok, [out, got]);
  out = await disconnect("b", "u7", op);
  [ok, got] = await hears(b7, "b", "after the conflict");
  await check("disconnect_member: the same operation ID with another room is answered as a conflict, and nothing is closed there", out.error?.includes("conflict") && ok, [out, got]);
  const now = Date.now();
  out = await disconnect("b", "u7", await operation(now + 120_000));
  await check("disconnect_member: an operation ID dated more than 60 seconds ahead is answered with an error", out.error?.includes("ahead"), out);
  out = await disconnect("b", "u7", await operation(now - 25 * 3600 * 1000));
  await check("disconnect_member: an operation ID past its 24 hours is answered with the error that says it has expired", out.error?.includes("expired"), out);
  out = await disconnect("b", "u7", "not-an-id");
  [ok, got] = await hears(b7, "b", "after the errors");
  await check("disconnect_member: ... and none of them closes a connection", out.error && ok, [out, got]);
  out = await disconnect("b", "u7", await operation(now + 30_000));
  [ok, got] = await closedWith(b7, REMOVED);
  await check("disconnect_member: an operation ID dated ahead within the 60 seconds is accepted", out.closing === "complete" && ok, [out, got]);
  return u7;
}

// A handshake and the closing in one room that overlap
async function overlapsOfDisconnect(u7) {
  let c = later("slow-2500-y", u7);
  await wait(1000);
  let out = await disconnect("slow-2500-y", "u7", await operation());
  c = await c;
  await check("overlap, disconnect_member: a registration made before the operation and not used yet is refused at the room's question; 403", out.closing === "complete" && c.status === 403, [out, c.head]);
  await fault("slow-room", "slow-accept:2500");
  c = later("slow-room", u7);
  await wait(1200);
  out = await disconnect("slow-room", "u7", await operation());
  c = await c;
  await check("overlap, disconnect_member: a registration used before the operation, whose connection reaches the accepting after Complete, is not accepted; 403", out.closing === "complete" && c.status === 403, [out, c.head]);
  await fault("slow-room", "");
}

// The room does not confirm: Pending, and the retry under the same operation ID
async function notConfirmed(u7) {
  await fault("deaf", "lose-notices");
  let [old] = await member("deaf", u7);
  let op = await operation();
  let out = await disconnect("deaf", "u7", op);
  await check("disconnect_member: a room that does not confirm leaves the answer Pending", out.closing === "pending", out);
  let [since] = await member("deaf", u7);
  await check("disconnect_member: after Pending, the user who is let in again connects", since.status === 101, since.head);
  await fault("deaf", "");
  out = await disconnect("deaf", "u7", op);
  let [ok, got] = await closedWith(old, REMOVED);
  let [ok2, got2] = await hears(since, "deaf", "after the retry");
  await check("disconnect_member: the retry under the same ID closes the connections from before, and the one made since stays open", out.closing === "complete" && ok && ok2, [out, got, got2]);
  // The caller never received the first answer
  [old] = await member("lost", u7);
  op = await operation();
  await disconnect("lost", "u7", op);
  [since] = await member("lost", u7);
  out = await disconnect("lost", "u7", op);
  [ok, got] = await closedWith(old, REMOVED);
  [ok2, got2] = await hears(since, "lost", "after the lost answer");
  await check("disconnect_member: a caller that never received the first answer calls again under the same ID: the number saved then is used", out.closing === "complete" && ok && ok2, [out, got, got2]);
}

// The end of a session whose room does not confirm
async function endNotConfirmed() {
  await fault("deaf2", "lose-notices");
  const u9 = await login("u9");
  const [name, own] = u9.split("=");
  const [old] = await member("deaf2", u9);
  const [old2] = await member("deaf2", u9);
  const ended = await logout(u9);
  await check("end_with_disconnect: a room that does not confirm leaves the answer Pending, with the value for the retry", ended.closing === "pending" && ended.retry, ended);
  await check("end_with_disconnect: the session has ended all the same", await isGuest(u9));
  const c = await handshake("deaf2", u9);
  await check("end_with_disconnect: no new connection of that session is permitted meanwhile", c.status === 401, c.head);
  await check("the value for the retry is no session's cookie", (await isGuest(`${name}=${ended.retry}`)) && !ended.retry?.includes(own), ended.retry);
  const u9b = await login("u9");
  const [since] = await member("deaf2", u9b);
  await old2.close();
  let again = await retry(ended.retry);
  await check("retry_session_disconnect: one of the session's two connections has closed, and the state stays Pending until the room confirms", again.closing === "pending", again);
  // The logout sent again with the session's own cookie (Issue #308): the record has the end and the room has not
  // confirmed yet. The answer is the record's, with a value for the retry; the retry below uses that value
  const resent = await logout(u9);
  await check("end_with_disconnect sent again while the room still does not confirm: Pending, with a value for the retry, and the session stays ended",
    resent.closing === "pending" && resent.retry && (await isGuest(u9)), resent);
  await fault("deaf2", "");
  again = await retry(resent.retry ?? ended.retry);
  await old.read(1000); // what the room said of the connection that closed
  const [ok, got] = await closedWith(old, ENDED);
  const [ok2, got2] = await hears(since, "deaf2", "after the retry");
  await check("retry_session_disconnect (with the value of the logout sent again): once the room answers, the closing is Complete and the old session's connection is closed", again.closing === "complete" && ok, [again, got]);
  await check("retry_session_disconnect: the session made by logging in again is valid, and its connection stays open", ok2 && (await isPaid(u9b, "u9")), got2);
  const refused = [await retry("v1.x"), await retry(own)];
  await check("retry_session_disconnect: text that is not such a value is refused", refused.every(({ error }) => error === "not a value"), refused);
}

async function revocationNotConfirmed() {
  await fault("deaf3", "lose-notices");
  const u10 = await login("u10");
  const [old] = await member("deaf3", u10);
  const done = await revoke("u10");
  await check("revoke_user_with_disconnect: a room that does not confirm leaves the answer Pending; the sessions are revoked", done.closing === "pending" && (await isGuest(u10)), done);
  await wait(10);
  const u10b = await login("u10");
  const [since] = await member("deaf3", u10b);
  await fault("deaf3", "");
  let again = await revoke("u10", done.operation);
  const [ok, got] = await closedWith(old, ENDED);
  const [ok2, got2] = await hears(since, "deaf3", "after the retry");
  await check("revoke_user_with_disconnect: the retry under the same ID completes the closing", again.closing === "complete" && again.operation === done.operation && ok, [again, got]);
  await check("revoke_user_with_disconnect: ... the time of the revocation has not moved: the session made since is valid, and its connection stays open", ok2 && (await isPaid(u10b, "u10")), got2);
  // A retry under an older ID after a later revocation
  const second = await revoke("u10");
  const u10c = await login("u10");
  again = await revoke("u10", done.operation);
  await check("revoke_user_with_disconnect: a retry under an older ID does not undo a later revocation, and ends nothing made since",
    second.closing === "complete" && again.closing === "complete" && (await isGuest(u10b)) && (await isPaid(u10c, "u10")), [second, again]);
}

// Without a retry by the site: the record's alarm tries the notice again
async function recordTriesAgain() {
  for (const how of ["end", "revoke_user"]) {
    await fault("deaf4", "lose-notices");
    const u11 = await login("u11");
    const [old] = await member("deaf4", u11);
    if (how === "end") await logoutBefore(u11);
    else await revokeWith("u11");
    await check(`${how} (the call of before), the notice lost: the connection is still open`, ...(await hears(old, "deaf4", "the notice was lost")));
    await fault("deaf4", "");
    await check(`${how} (the call of before): the record's alarm tries again, and the connection is closed once the room answers`, ...(await closedWith(old, ENDED, 20_000)));
  }
  // When the record tries again: the call carries the notice once, and the alarm follows 5 seconds later (a tenth
  // either way), then 10 seconds after that. A call is one try: it is not counted twice
  for (const [i, how] of ["end", "revoke_user", "end_with_disconnect"].entries()) {
    // A room and a user of its own each time: a notice of the round before, tried again later, is not counted
    const [room, user] = [`deaf5${i}`, `u12${i}`];
    await fault(room, "lose-notices");
    const u12 = await login(user);
    await member(room, u12);
    if (how === "revoke_user") await revokeWith(user);
    else if (how === "end") await logoutBefore(u12);
    else await logout(u12);
    await wait(18_000);
    const at = await lost(room);
    const waits = at.slice(1).map((time, i) => time - at[i]);
    await check(`${how}: the room is told once by the call, then by the alarm after 5 and after 10 more seconds`,
      waits.length === 2 && 4350 <= waits[0] && waits[0] <= 6550 && 8850 <= waits[1] && waits[1] <= 12_050, [at, waits]);
    await fault(room, "");
  }
}

// A record that does not answer: a logout
async function recordDoesNotAnswer() {
  // Two failures: the call tries three times, and the third is answered
  const v1 = await login("v1");
  let [old] = await member("rec", v1);
  await recordFault("v1", "fail:2");
  let ended = await logout(v1);
  let [ok, got] = await closedWith(old, ENDED);
  await check("the record fails twice: the third try within the call is answered (Complete), and the connection is closed", ended.closing === "complete" && !ended.retry && ok, [ended, got]);
  await check("... and the log names the tries", ["the end of a session was not answered", "try 2 of 3 follows", "try 3 of 3 follows"].every((text) => said().includes(text)), said().slice(-1500));

  // Three failures: the session is ended, and the answer says that the record is not known to have it
  const v2 = await login("v2");
  [old] = await member("rec", v2);
  await recordFault("v2", "fail:6");
  ended = await logout(v2);
  await check("the record fails three times: the session is ended, and the answer is Unrecorded with the value for a retry", ended.closing === "unrecorded" && ended.retry && (await isGuest(v2)), ended);
  await check("... the connection is still open: nothing has closed it (the room's own check comes a minute after the handshake)", ...(await hears(old, "rec", "nobody told the record")));
  let again = await retry(ended.retry);
  await check("retry_session_disconnect while the record still fails: Unrecorded again", again.closing === "unrecorded", again);
  again = await retry(ended.retry);
  [ok, got] = await closedWith(old, ENDED);
  await check("retry_session_disconnect once the record answers: Complete, and the connection is closed", again.closing === "complete" && ok, [again, got]);

  // The call of before: the same, said in the log
  const v3 = await login("v3");
  [old] = await member("rec", v3);
  await recordFault("v3", "fail:3");
  await logoutBefore(v3);
  [ok, got] = await hears(old, "rec", "end() could not tell the record");
  await check("end (the call of before), the record fails three times: the session is ended and the connection stays open", ok && (await isGuest(v3)), got);
  await check("... and the log says that the record did not answer, and that nothing is guaranteed to try again",
    said().includes("did not answer to the end of a session in 3 tries") && said().includes("not guaranteed that anything tries again"), said().slice(-1500));

  // The logout sent again (Issue #308): the ID has its logout marker, and the record is asked all the same. Above,
  // the logout ended the session and did not reach the record, so the record is told now. Before, the logout sent
  // again answered Complete without asking, and the connection stayed open
  again = await logout(v3);
  [ok, got] = await closedWith(old, ENDED);
  await check("the logout sent again after the record did not answer: the record is told now (Complete), and the connection is closed", again.closing === "complete" && !again.retry && ok, [again, got]);
  // While the record still does not answer, the logout sent again says so, with the value to go on with
  const v3b = await login("v3b");
  [old] = await member("rec", v3b);
  await recordFault("v3b", "fail:6");
  await logoutBefore(v3b);
  again = await logout(v3b);
  await check("the logout sent again while the record still does not answer: Unrecorded with the value for a retry, and the session stays ended", again.closing === "unrecorded" && again.retry && (await isGuest(v3b)), again);
  again = await retry(again.retry);
  [ok, got] = await closedWith(old, ENDED);
  await check("... retry_session_disconnect with that value once the record answers: Complete, and the connection is closed", again.closing === "complete" && ok, [again, got]);
  // Sent once more, the record has the end: it answers the state it has
  again = await logout(v3b);
  await check("... and the logout sent once more answers Complete, with nothing to retry", again.closing === "complete" && !again.retry, again);

  // An answer that is lost: the record has the end and has told the room; the next try finds that
  const v4 = await login("v4");
  [old] = await member("rec", v4);
  await recordFault("v4", "lose-answer:1");
  ended = await logout(v4);
  [ok, got] = await closedWith(old, ENDED);
  await check("the record's answer is lost once: the next try within the call answers what the first did (Complete)", ended.closing === "complete" && ok, [ended, got]);
  const v5 = await login("v5");
  [old] = await member("rec", v5);
  await recordFault("v5", "lose-answer:3");
  ended = await logout(v5);
  [ok, got] = await closedWith(old, ENDED);
  await check("every answer is lost: Unrecorded does not say that nothing was saved (the connection is closed)", ended.closing === "unrecorded" && ok, [ended, got]);
  again = await retry(ended.retry);
  await check("... and the retry finds the closing Complete", again.closing === "complete", again);
}

// A record that does not answer: a revocation, and a user taken out of a room
async function recordDoesNotAnswerOthers() {
  // revoke_user_with_disconnect: an error, and the call under the same ID goes on from what was fixed
  const v6 = await login("v6");
  let [old] = await member("rec", v6);
  let op = await operation();
  await recordFault("v6", "fail:3");
  const call = (user) => revokeWith(user, { with: true, operation: op });
  let revoked = await call("v6");
  await check("revoke_user_with_disconnect, the record fails three times: an error, and nothing is revoked", revoked.status === 500 && (await isPaid(v6, "v6")), revoked);
  revoked = await call("v6");
  let [ok, got] = await closedWith(old, ENDED);
  await check("... the call under the same ID revokes and closes (Complete)", revoked.answer.closing === "complete" && (await isGuest(v6)) && ok, [revoked, got]);
  const v7 = await login("v7");
  [old] = await member("rec", v7);
  op = await operation();
  await recordFault("v7", "lose-answer:3");
  revoked = await call("v7");
  [ok, got] = await closedWith(old, ENDED);
  await check("revoke_user_with_disconnect, every answer lost: an error, while the record has fixed the revocation and closed the connection", revoked.status === 500 && ok, [revoked, got]);
  const v7b = await login("v7");
  const [since] = await member("rec", v7b);
  revoked = await call("v7");
  [ok, got] = await hears(since, "rec", "made after the revocation");
  await check("... the call under the same ID keeps the time fixed first: a session made since is valid, and its connection stays open",
    revoked.answer.closing === "complete" && (await isGuest(v7)) && (await isPaid(v7b, "v7")) && ok, [revoked, got]);

  // disconnect_member: an error, and the call under the same ID closes
  const v8 = await login("v8");
  [old] = await member("rec", v8);
  op = await operation();
  await recordFault("v8", "fail:3");
  let out = await disconnect("rec", "v8", op);
  await check("disconnect_member, the record fails three times: the error that says the record could not be called", out.error?.includes("could not be called"), out);
  out = await disconnect("rec", "v8", op);
  [ok, got] = await closedWith(old, REMOVED);
  await check("... the call under the same ID closes (Complete)", out.closing === "complete" && ok, [out, got]);
}

// The room's own check of the session store. The fault check-every-send makes each send check every member's connection,
// in place of once a minute
async function roomChecks() {
  const [w1, w2] = [await login("w1"), await login("w2")];
  let [gone] = await member("chk", w1);
  const [stays] = await member("chk", w2);
  await fault("chk", "check-every-send");
  let [ok, got] = await hears(stays, "chk", "both are members");
  const also = await gone.line();
  const read = await checks("chk");
  await check("the room's check: sessions that have not ended are confirmed, and both connections receive", ok && also.text === "both are members" && same(read, [4]), [got, also, read]);
  await recordFault("w1", "fail:3");
  await logoutBefore(w1);
  [ok, got] = await hears(stays, "chk", "after the logout nobody told the record of");
  let [closed, was] = await closedWith(gone, ENDED);
  await check("the room's check, end (the call of before) whose record failed three times: the next send closes the connection (4401) before anything is sent to it",
    closed && was[2] === "the session has ended" && (await isGuest(w1)), was);
  await check("... and the other member receives the message", ok, got);
  await check("... the log says that the session store closed it, not a notice", said().includes("the session store says their session has ended"), said().slice(-1500));

  // revoke_user (the call of before) whose record failed: the call fails and nothing is revoked. A write of the
  // marker beside the record would be outside the order the record keeps
  const w3 = await login("w3");
  [gone] = await member("chk", w3);
  await recordFault("w3", "fail:3");
  let revoked = await revokeWith("w3");
  [ok, got] = await hears(gone, "chk", "after a revocation that failed");
  await check("revoke_user (the call of before) whose record failed three times: the call answers 500, the session is still accepted and its connection receives", revoked.status === 500 && ok && (await isPaid(w3, "w3")), [revoked, got]);
  await check("... and the log says that the record did not answer and that the call wrote no time",
    said().includes("revoke_user: the record of the user's revocations did not answer in 3 tries") && said().includes("this call wrote none"), said().slice(-1500));
  // The call again, with a room that loses the record's notice: the user's revocation marker closes, and a session
  // made after the revocation stays
  await fault("chk", "lose-notices-and-check-every-send");
  revoked = await revokeWith("w3");
  const w3b = await login("w3");
  const [since] = await member("chk", w3b);
  [ok, got] = await hears(since, "chk", "after the revocation whose notice the room lost");
  [closed, was] = await closedWith(gone, ENDED);
  const notices = await lost("chk");
  await check("the room's check, revoke_user (the call of before) whose notice the room lost: the next send closes the connection of the revoked session (4401)",
    closed && (await isGuest(w3)) && notices.length >= 1, [revoked, was, notices]);
  await check("... and the connection of a session made after the revocation receives", ok && (await isPaid(w3b, "w3")), got);
  await fault("chk", "check-every-send");

  // A message from a member whose session has ended reaches no callback
  const w4 = await login("w4");
  [gone] = await member("chk", w4);
  await recordFault("w4", "fail:3");
  await logoutBefore(w4);
  await linesFor(stays, 1000);
  gone.say({ text: "said after the logout" });
  [closed, was] = await closedWith(gone, ENDED);
  let lines = await linesFor(stays, 1500);
  await check("the room's check: a message from a member whose session has ended closes the connection (4401) and reaches no callback (nobody receives it)", closed && !lines.some((line) => line.kind === "said"), [was, lines]);
  stays.say({ text: "said by a member" });
  lines = await linesFor(since, 1500);
  await check("... and a message from a member whose session is valid reaches the room as before", lines.some((line) => line.text === "said by a member"), lines);

  // One key for a session and one for a user: two tabs of one session, and a second session of the same user
  const w5 = await login("w5");
  const tabs = [(await member("keys", w5))[0], (await member("keys", w5))[0], (await member("keys", await login("w5")))[0]];
  await fault("keys", "check-every-send");
  await notify("members", "keys", { text: "three connections" });
  lines = await times(3, (i) => tabs[i].line());
  const keysRead = await checks("keys");
  await check("the room's check: three connections of two sessions of one user are checked with three keys", same(keysRead, [3]) && lines.every((line) => line.text === "three connections"), [keysRead, lines]);
}

// A session store that cannot be read: the connection that could not be checked receives nothing and stays open
async function storeNotReadable() {
  const [held] = await member("unread", await login("w6"));
  const [fine] = await member("unread", await login("w7"));
  await fault("unread", "fail-checks-of:w6");
  await check("the room's check, a marker that cannot be read: the member whose session was confirmed receives the message", ...(await hears(fine, "unread", "one marker cannot be read")));
  await check("... the member whose session could not be confirmed receives nothing, and the connection stays open", ...(await quiet(held, 1500)));
  held.say({ text: "said while unconfirmed" });
  await check("... and a message from that member reaches no callback meanwhile", ...(await quiet(fine, 1500)));
  await check("... the log says how many connections could not be confirmed", said().includes("could not be confirmed in the session store"), said().slice(-1500));
  await fault("unread", "check-every-send");
  await check("... once the markers can be read again, the connection receives again; what was not sent meanwhile is not sent later", ...(await hears(held, "unread", "the markers can be read again")));
  await fine.line();
  await fault("unread", "fail-checks");
  await notify("members", "unread", { text: "no marker can be read" });
  const nothing = [await quiet(held, 1500), await quiet(fine)];
  await check("the room's check, no marker can be read: no member receives, and no connection is closed", nothing.every(([ok]) => ok), nothing);
  await fault("unread", "");
  const [ok, got] = await hears(held, "unread", "back to the usual");
  const also = await fine.line();
  await check("... and without the fault both receive again", ok && also.text === "back to the usual", [got, also]);
}

// More keys than one KV operation reads (100): 51 members, each with a session and a user of their own
async function manyKeys() {
  const crowd = await times(51, async (i) => (await member("many", await login(`many${i}`)))[0]);
  await fault("many", "check-every-send");
  const began = Date.now();
  await notify("members", "many", { text: "to all 51" });
  const took = Date.now() - began;
  const got = await times(51, (i) => crowd[i].line());
  const read = await checks("many");
  await check("the room's check, 102 keys (51 sessions of 51 users): one check reads them in two operations made at once, and every member receives",
    same(read, [102]) && got.every((line) => line.text === "to all 51") && took < 3000, [read, took, got.filter((line) => line.text !== "to all 51").slice(0, 3)]);
  for (const client of crowd) await client.close();
}

// Attachment deserialization and session key FFI lookup counts:
// - Warm broadcasts, reply, and websocket_message hit the in-memory attachment and key caches (0 parses, 0 FFI key lookups).
// - A cold broadcast after simulated hibernation wake (`cold-cache`) hydrates M sockets once and looks up each distinct key once.
async function countedLookups() {
  const counted = async (room) => [await deserializations(room), await keyLookups(room)];
  const clients = await times(5, async (i) => (await member("deser-bcast", await login(`db${i}`)))[0]);
  const broadcast = async (text) => {
    await notify("members", "deser-bcast", { text });
    for (const client of clients) await client.line();
    return counted("deser-bcast");
  };
  await fault("deser-bcast", "");
  let got = [await broadcast("fast broadcast")];
  await fault("deser-bcast", "check-every-send");
  got.push(await broadcast("due broadcast"));
  await check("warm send_to_all (M=5): 0 deserializations and 0 key lookups on fast and due paths", same(got, [[0, 0], [0, 0]]), got);
  await fault("deser-bcast", "");
  await fault("deser-bcast", "cold-cache");
  got = [await broadcast("cold wake broadcast"), await broadcast("post-wake warm broadcast")];
  await check("cold wake send_to_all (M=5): hydrates M sockets once and looks up 1 key, then 0 on next broadcast", same(got, [[5, 1], [5, 1]]), got);
  for (const client of clients) await client.close();

  const user = await login("dr1");
  const replies = [];
  got = [];
  for (const how of ["", "check-every-send"]) {
    await fault("deser-reply", how);
    replies.push((await member("deser-reply", user))[0]);
    got.push(await deserializations("deser-reply"));
  }
  await check("warm Connection::reply: 0 deserializations on fast path and due path", same(got, [0, 0]), got);
  for (const client of replies) await client.close();

  const [client] = await member("deser-msg", await login("dm1"));
  got = [];
  for (const how of ["", "check-every-send"]) {
    await fault("deser-msg", how);
    client.say({ text: "count" });
    got.push([await client.line(), ...(await counted("deser-msg"))]);
  }
  await check("warm websocket_message + reply: 0 deserializations and 0 key lookups on fast and due paths",
    got.every(([reply, parsed, looked]) => reply.kind === "count" && parsed === 0 && looked === 0), got);
  await client.close();
}

// A logout whose markers cannot all be written, of a session the session KV shows: two markers, the one a room reads
// first. Returns the connection of another member in the room "mark"
async function markersNotWritten() {
  // The first one fails: nothing changed
  const m1 = await login("m1");
  const [one] = await member("mark", m1);
  const [other] = await member("mark", await login("m2"));
  await fault("mark", "check-every-send");
  let out = await logoutWith(m1, "ended-ref");
  let [ok, got] = await hears(one, "mark", "after a logout that failed at its first marker");
  await check("a logout whose marker for the rooms cannot be written fails (500, the cookie is kept), and nothing has changed: the session is accepted and its connection receives",
    out.status === 500 && out.cookie === undefined && (await isPaid(m1, "m1")) && ok, [out, got]);
  out = await logoutWith(m1);
  let [closed, was] = await closedWith(one, ENDED);
  await check("... sent again, the logout ends the session and its connection is closed", out.status === 200 && out.cookie !== undefined && closed && (await isGuest(m1)), [out, was]);
  await linesFor(other, 1000);

  // ... the second one fails: the session is still accepted, and the rooms close its connections
  const m3 = await login("m3");
  const [half] = await member("mark", m3);
  out = await logoutWith(m3, "ended");
  await check("a logout whose logout marker cannot be written, after the marker for the rooms was, fails (500, the cookie is kept), and the session is still accepted",
    out.status === 500 && out.cookie === undefined && (await isPaid(m3, "m3")), out);
  [ok, got] = await hears(other, "mark", "after a logout that failed at its second marker");
  [closed, was] = await closedWith(half, ENDED);
  await check("... its connection is closed by the room's check at the next send (4401), and the other member receives", closed && ok, [was, got]);
  const [again, hello] = await member("mark", m3);
  await check("... a new connection of the session is accepted (the Gate still accepts the session) and closed at the room's first check of it (4401)", again.status === 101 && isClose(hello, ENDED), [again.status, hello]);
  out = await logoutWith(m3);
  await check("... sent again, the logout writes both markers and ends the session", out.status === 200 && out.cookie !== undefined && (await isGuest(m3)), out);
  await linesFor(other, 1000);
  return other;
}

// The same for a session still propagating through KV, which requires both markers
async function unseenSessions(other) {
  const m5 = await login("m5");
  const [seen] = await member("mark", m5);
  await forget(m5);
  let [ok, got] = await hears(seen, "mark", "the session KV does not show the session");
  await check("(a session the session KV no longer shows: the Gate does not accept it, and its connection is as it was)", (await isGuest(m5)) && ok, got);
  let out = await logoutWith(m5);
  let [closed, was] = await closedWith(seen, ENDED);
  await check("the record closes the connection even when the stored session has not arrived", out.status === 200 && out.answer.closing === "complete" && out.cookie !== undefined && closed, [out, was]);
  await linesFor(other, 1000);

  // ... the record does not answer and the room marker cannot be written
  const m4 = await login("m4");
  let [kept] = await member("mark", m4);
  await forget(m4);
  await recordFault("m4", "fail:3");
  out = await logoutWith(m4, "ended-ref");
  [ok, got] = await hears(kept, "mark", "after a logout that wrote the end nowhere");
  await check("a logout with an ID the session KV does not show, whose record did not answer and whose marker for the rooms cannot be written, fails (500, the cookie is kept): its connection still receives",
    out.status === 500 && out.cookie === undefined && ok, [out, got]);
  await check("... the failed marker write kept the cookie for another attempt", out.cookie === undefined, out);
  await linesFor(other, 1000);
  await recordFault("m4", "fail:3");
  out = await logoutWith(m4);
  await check("... sent again with the record still not answering: the marker for the rooms is written, and the logout succeeds as Unrecorded with the value to go on with",
    out.status === 200 && out.answer.closing === "unrecorded" && out.answer.retry && out.cookie !== undefined, out);
  [ok, got] = await hears(other, "mark", "after the logout that wrote the marker");
  [closed, was] = await closedWith(kept, ENDED);
  await check("... and the room's check closes the connection at the next send (4401)", closed && ok, [was, got]);

  // Once the markers are durable the deletion can fail
  let m6 = await login("m6");
  await forget(m6);
  out = await logoutWith(m6, "delete");
  await check("a verified expiry allows logout even when deletion fails", out.status === 200 && out.cookie !== undefined, out);
  await check("... the deletion failure is logged", said().includes("the stored session could not be deleted"), said().slice(-1500));
  await remember(m6);
  await check("... the marker covers a session arriving later", await isGuest(m6));
  m6 = await login("m6-again");
  let form = await logoutForm(m6, "delete");
  await check("... a session the session KV shows, whose stored session cannot be deleted: the logout succeeds, because the marker ends it (303 to the top page, the cookie deleted, the session no longer accepted)",
    form.status === 303 && form.to === "/" && form.cleared?.includes("Max-Age=0") && (await isGuest(m6)), form);
  const m7 = await login("m7");
  await forget(m7);
  form = await logoutForm(m7, "ended");
  await check("... the site's form answers a logout that fails this way with its own page: 303 to the page that says the logout could not be confirmed, and no cookie is deleted",
    form.status === 303 && form.to === "/logout-failed" && form.cleared === undefined, form);
  out = await logoutWith(m7);
  await remember(m7);
  const c = await handshake("late", m7);
  await check("... sent again, with the key deleted this time, the logout succeeds; and a later session write is ignored (a handshake is refused; 401)", out.status === 200 && out.cookie !== undefined && c.status === 401, [out, c.head]);

  // The markers remain effective even when delivery and deletion both fail
  const m8 = await login("m8");
  [kept] = await member("mark", m8);
  await linesFor(other, 1000);
  await forget(m8);
  await recordFault("m8", "fail:3");
  out = await logoutWith(m8, "delete");
  await check("a durable end with no record response is retryable", out.status === 200 && out.cookie !== undefined && out.answer.closing === "unrecorded" && out.answer.retry, out);
  await remember(m8);
  await check("... the marker covers the restored session", await isGuest(m8));
  [ok, got] = await hears(other, "mark", "after a logout with a durable marker");
  [closed, was] = await closedWith(kept, ENDED);
  await check("... and the marker for the rooms was written before the failure: the room's check closes the session's connection at the next send (4401), and the other member receives", closed && ok, [was, got]);
  out = await logoutWith(m8);
  await check("... sent again, the logout ends the session: the cookie is deleted and the session is no longer accepted", out.status === 200 && out.cookie !== undefined && (await isGuest(m8)), out);
}

// A logout with an ID the session KV does not show, and a registration of that session. The session exists, and KV does
// not show it where the logout arrives (forget). Then KV shows it where a handshake arrives (remember): a location that
// has not seen the logout's deletion yet
async function unseenAndConnecting() {
  const n1 = await login("n1");
  await forget(n1);
  let out = await logoutWith(n1);
  const complete = () => out.status === 200 && out.answer.closing === "complete";
  await check("a logout with an ID the session KV does not show, of a session that never connected: it succeeds (Complete), and the record has the end", complete() && out.cookie !== undefined, out);
  await remember(n1);
  let c = await handshake("late", n1);
  await check("... the Gate refuses a restored session after logout", (await isGuest(n1)) && c.status === 401, c.head);
  const [again, hello] = await member("late", await login("n1"));
  const [ok, got] = await hears(again, "late", "after logging in again");
  await check("... and a session the member makes by logging in again connects and receives", again.status === 101 && ok, [again.status, hello, got]);

  // ... the handshake and the logout overlap: the registration is made, and the logout comes before the room asks
  let n2 = await login("n2");
  c = later("slow-2500-n", n2);
  await wait(1000);
  await forget(n2);
  out = await logoutWith(n2);
  await remember(n2);
  c = await c;
  await check("overlap, a logout with an ID the session KV does not show between the registration and the room's question: Complete, and the room's question is refused (no connection opens; 401)", complete() && c.status === 401, [out, c.head]);
  // ... and while the room is accepting
  await fault("slow-room", "slow-accept:2500");
  n2 = await login("n2");
  c = later("slow-room", n2);
  await wait(1200);
  await forget(n2);
  out = await logoutWith(n2);
  await remember(n2);
  c = await c;
  await check("overlap, the same while the room is accepting: Complete, and the connection is not accepted; 401", complete() && c.status === 401, [out, c.head]);
  await fault("slow-room", "");
  c = await handshake("late", n2);
  await check("... and no later handshake of that session opens a connection either; 401", c.status === 401, c.head);
}

// A cookie the site did not issue is no session's cookie. Its MAC is checked before anything is read, so a logout with
// it ends nothing and records nothing: 70 of them under a user's tag (more than a record keeps of ends the session KV
// did not show) leave the record as it was, and the user's own logout of that kind is recorded after them
async function notIssued() {
  const n0 = await login("n0");
  const [stays] = await member("late", n0);
  const answers = [];
  for (const [part, n] of [[1, 70], [0, 3], [4, 3]]) answers.push(...(await times(n, async () => (await logoutWith(madeUp(n0, part))).status)));
  await check("logouts with a made-up session ID, tag or MAC are answered 200 (there is no session to end)", answers.length === 76 && all(answers, 200), answers);
  const who = [await whoami(madeUp(n0)), await whoami(madeUp(n0, 4)), await whoami(withoutMac(n0))];
  await check("... a made-up cookie is a guest's, and so is the cookie of before (without a MAC)", all(who, "guest"), who);
  const c = await handshake("late", madeUp(n0, 4));
  await check("... and its handshake is a guest's: 401", c.status === 401, c.head);
  const out = await unseenLogout("n0");
  await check("... the record kept none of them: a logout of the user's that the session KV does not show is recorded after them (200)", out.status === 200 && out.cookie !== undefined, out);
  const [ok, got] = await hears(stays, "late", "after the made-up logouts");
  await check("... and the user's own session is as it was: its connection receives", ok && (await isPaid(n0, "n0")), got);
}

// The site's own cookies, where the session KV does not show their sessions: a user's record keeps 64 such ends, and
// no more
async function fullRecord() {
  const n3 = await login("n3");
  const [keeps] = await member("late", n3);
  const answers = await times(64, async () => (await unseenLogout("n3")).status);
  await check("64 logouts of a user's sessions that the session KV does not show are answered 200", all(answers, 200), answers);
  let out = await unseenLogout("n3");
  await check("the 65th is answered 429: the record keeps no more, and nothing was written for it", out.status === 429 && out.cookie === undefined, out);
  await check("... the log says why, as a warning", said().includes("keeps no more"), said().slice(-1500));
  const [ok, got] = await hears(keeps, "late", "the record is full of ends the session KV did not show");
  const [fresh] = await member("late", n3);
  await check("... the user's own session is untouched: its connection receives, and a new handshake of it is accepted", ok && fresh.status === 101 && (await isPaid(n3, "n3")), [got, fresh.head]);
  const n3b = await login("n3");
  await forget(n3b);
  out = await logoutWith(n3b);
  await check("... a logout of the user's with an ID the session KV does not show is answered 429 then, and the cookie is kept (the end is not recorded, so it is not answered as ended)", out.status === 429 && out.cookie === undefined, out);
  // The same logout from a site's form (the example of the README and the guide): what the visitor is told
  let form = await logoutForm(n3b);
  const failed = () => form.status === 303 && form.to === "/logout-failed" && form.cleared === undefined;
  await check("... the site's form answers it with its own page: 303 to the page that says the logout could not be confirmed, and no cookie is deleted", failed(), form);
  await remember(n3b);
  form = await logoutForm(n3b, "ended-ref");
  await check("... the same for a logout whose marker cannot be written: 303 to that page, no cookie deleted, and the session is still accepted", failed() && (await isPaid(n3b, "n3")), form);
  const n3c = await login("n3");
  form = await logoutForm(n3c);
  await check("... and a logout that succeeds: 303 to the top page with the cookie deleted (Max-Age=0), and the session is no longer accepted",
    form.status === 303 && form.to === "/" && form.cleared?.includes("Max-Age=0") && (await isGuest(n3c)), form);
  out = await logoutWith(n3b);
  await check("... sent again once the session KV shows the session, the logout succeeds: the end of a session KV shows is always recorded", out.status === 200 && out.cookie !== undefined && (await isGuest(n3b)), out);
  await linesFor(keeps, 1000);
  out = await logoutWith(n3);
  const closes = [await closedWith(keeps, ENDED), await closedWith(fresh, ENDED)];
  await check("... and the logout of the connected session closes its connections as ever (Complete)", out.status === 200 && out.answer.closing === "complete" && closes.every(([ok]) => ok), [out, closes]);
}

// What the stopped mode is started on, further down: members whose records know of a connection in a room. The
// room "through-deaf" loses its notices, which shows in the stopped mode whether a room was told
async function beforeTheStop() {
  for (const [user, room] of [["t1", "through"], ["t2", "through"], ["t3", "through"], ["t4", "through-deaf"], ["t5", "through-deaf2"]]) {
    through[user] = await login(user);
    const [client, greeting] = await member(room, through[user]);
    await check(`before the stop: ${user} is connected in ${room}`, greeting, client.head);
  }
  await fault("through-deaf", "lose-notices");
  await fault("through-deaf2", "lose-notices");
  // The stop of hermet dev closes these connections, and their rooms would tell the records that the sessions left.
  // At a deploy the connections are cut without the rooms hearing of it: the records keep the rooms
  for (const user of Object.keys(through)) await recordFault(user, "ignore-leave:1");
}

// --- The stopped mode, on the storage the default mode left ---------------------------------------------------------------

// The sessions, the records and the rooms are those of before the stop, as they are at a deploy that stops the routes.
// (The connections themselves do not outlast hermet dev.)
build("stopped");
rmSync(state("stopped"), { recursive: true, force: true });
cpSync(state("default"), state("stopped"), { recursive: true });
await withDev("stopped", async (said) => {
  await check("stopped: a session of before the stop is still one", await isPaid(through.t1, "t1"));
  const c = await handshake("through", through.t1);
  await check("stopped: a member's handshake is refused with 503", c.status === 503, c.head);
  // The record is reached and tells the room, which confirms: the answers are those of a mode whose routes are on
  let ended = await logout(through.t1);
  await check("stopped: end_with_disconnect ends the session, and the room of its connection confirms (Complete)", ended.closing === "complete" && !ended.retry && (await isGuest(through.t1)), ended);
  const done = await revoke("t2");
  await check("stopped: revoke_user_with_disconnect revokes the sessions, and the room confirms (Complete)", done.closing === "complete" && (await isGuest(through.t2)), done);
  const out = await disconnect("through", "t3", await operation());
  await check("stopped: disconnect_member reaches the record and the room (Complete), and the session stays", out.closing === "complete" && (await isPaid(through.t3, "t3")), out);
  // A room that does not confirm: Pending with the value for a retry, as where the routes are on; and the retry
  // goes on once the room answers
  ended = await logout(through.t4);
  await check("stopped: a room that loses the notice leaves the closing Pending, with the value for a retry", ended.closing === "pending" && ended.retry, ended);
  // The record goes on by itself in a stopped mode too: its alarm carries the notice again (the first time after 5
  // seconds), which the room's log line shows while the room still loses it
  const notices = () => said().split('the room "through-deaf" of route "members" answered 500 to a notice').length - 1;
  const until = Date.now() + 30_000;
  while (Date.now() < until && notices() < 2) await wait(500);
  await check("stopped: the record's alarm carries the notice to the room again by itself", notices() >= 2, notices());
  await fault("through-deaf", "");
  const again = await retry(ended.retry);
  await check("stopped: the retry goes on with the closing once the room answers (Complete)", again.closing === "complete", again);
  await check("stopped: the log says why the handshake was refused", said().includes("the WebSocket routes are not on in this mode"), said().slice(-1500));
  // A session started while the routes are stopped, with no connection anywhere: nothing to close
  const s1 = await login("s1");
  ended = await logout(s1);
  await check("stopped: the end of a session that has no connection is Complete", ended.closing === "complete" && (await isGuest(s1)), ended);
}, { fresh: false });

// The routes taken out of the manifest, in a mode that keeps the two classes: the rooms can still hold connections, so
// the end of a session is told to the record as before. The room "through-deaf2" loses its notices, which is what shows
// that it was told (a session nobody was told of would be answered Complete)
build("stopped", "no-routes");
await withDev("stopped", async () => {
  await check("no route in the manifest: a session of before is still one", await isPaid(through.t5, "t5"));
  const c = await handshake("through", through.t5);
  await check("no route in the manifest: nothing answers at the route's URL (404)", c.status === 404, c.head);
  const ended = await logout(through.t5);
  await check("no route in the manifest: the end of a session reaches the record and the room (Pending, as the room loses the notice)", ended.closing === "pending" && ended.retry && (await isGuest(through.t5)), ended);
  await fault("through-deaf2", "");
  const again = await retry(ended.retry);
  await check("no route in the manifest: the retry goes on with the closing once the room answers (Complete)", again.closing === "complete", again);
}, { fresh: false });
