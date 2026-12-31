// The rooms sample served by hermet dev (nothing reaches Cloudflare):
//   hermet build && sh ../../scripts/with-hermet-dev.sh 8807 / default node tests/local.mjs
// (node tests/local.mjs [port]; default 8807). Run it on fresh local storage (--fresh, as the script above does).
// The WebSocket client is the one of examples/websocket-checks (tests/ws.mjs there): written on a plain socket, so
// that a test chooses each header of a handshake.
//  1. The pages: a room's page has the room's name and nothing that was said; a name the site does not allow is 404
//  2. The handshake: from a page of the site, 101; from another site, 403; a name the site does not allow, 404; a
//     plain GET of the route's URL, 426
//  3. Two visitors in the lobby and one in the garden: a word reaches the lobby, sender included, and not the garden
//  4. A message that is not one of the five words closes the connection with 1008
//  5. The form: 303 back to the room, and the bell reaches the room's visitors over their connections; a form sent
//     from another site is refused (403), and so is a room name the site does not allow (400)
//  6. A visitor who comes later is told the words the room kept and how often its bell was rung
//  7. A visitor leaves: the room is told
//  8. The limits: 8 visitors in a room, 30 messages a minute for a visitor, and 30 bells and 30 handshakes a minute
//     for an IP
import assert from "node:assert/strict";
import { client as requests, seconds } from "../../../scripts/site-test.mjs";
import { Client, check, isClose, isNone, same } from "../../websocket-checks/tests/ws.mjs";

const HOST = `127.0.0.1:${process.argv[2] ?? 8807}`;
const send = requests(`http://${HOST}`);

/** Connects to a room: the client, and the first message (what the room kept). */
async function enter(room, options) {
  const client = await Client.connect(HOST, `/rooms/${room}/ws`, options);
  return [client, client.status === 101 ? await client.line() : undefined];
}
/** Connects, and reads up to the news of its own arrival: the client, and the name the room gave it. */
async function visit(room) {
  const [client] = await enter(room);
  return [client, (await client.line()).who];
}
const ring = (room, headers) => send("/bell", { form: { room }, headers });
const status = async (path) => (await send(path)).status;
const minute = () => Math.floor(seconds() / 60);
/** The next message of each client is this one. */
async function each(clients, message) {
  const got = [];
  for (const client of clients) got.push(await client.line());
  return [got.every((one) => same(one, message)), got];
}

// 1. The pages
const { body: html } = await send("/rooms/lobby");
await check("the room's page has the room's name for its Client Island", html.includes('data-room="lobby"') && html.includes("<x-room"), html.slice(0, 300));
await check("... and nothing that was said: the list is empty in the page's HTML", /<ol[^>]*data-lines[^>]*><\/ol>/.test(html));
await check("a room name the site does not allow: the page is 404", (await status("/rooms/Lobby")) === 404 && (await status(`/rooms/${"a".repeat(33)}`)) === 404);

// 2. The handshake
const [a, keptBefore] = await enter("lobby");
await check("a handshake from a page of the site: 101, and the room says what it kept (nothing yet)", a.status === 101 && same(keptBefore, { kind: "before", said: [], bells: 0 }), keptBefore);
const joined = await a.line();
await check("the room is told that a visitor came, the visitor included", joined.kind === "joined" && /^visitor [0-9a-f]{4}$/.test(joined.who), joined);
const whoA = joined.who;
const other = await Client.connect(HOST, "/rooms/lobby/ws", { origin: "https://other.example" });
await check("a handshake from another site: 403", other.status === 403, other.head);
await check("a handshake for a room name the site does not allow: 404", (await enter("Lobby"))[0].status === 404);
await check("a plain GET of the route's URL: 426", (await status("/rooms/lobby/ws")) === 426);

// 3. Two visitors in the lobby, one in the garden
const [b, whoB] = await visit("lobby");
await check("the first visitor is told that the second came", ...(await each([a], { kind: "joined", who: whoB })));
const [g] = await visit("garden");
a.say({ word: "hello" });
await check("a word reaches the room: the other visitor and the sender", ...(await each([b, a], { kind: "said", who: whoA, word: "hello" })));
await check("... and not the visitor of another room", isNone(await g.read(700)));

// 4. Not one of the five words
const [c] = await visit("garden");
await g.line();
c.say({ word: "anything else" });
const closed = await c.read();
await check("a message that is not one of the words closes the connection with 1008", isClose(closed, 1008), closed);
const left = await g.line();
await check("... no visitor received it; the room is told that the visitor left", left.kind === "left", left);

// 5. The form
let rung = await ring("lobby");
await check("the form: 303 back to the room's page", rung.status === 303 && rung.headers.location === "/rooms/lobby", [rung.status, rung.headers.location]);
await check("the bell reaches the room's visitors over their connections", ...(await each([a, b], { kind: "bell", bells: 1 })));
await check("... and not the visitor of another room", isNone(await g.read(700)));
rung = await ring("lobby", { origin: "https://other.example" });
await check("the form sent from another site: 403, and no bell rings", rung.status === 403 && isNone(await a.read(700)), rung.status);
rung = await ring("Lobby");
await check("the form with a room name the site does not allow: 400", rung.status === 400, rung.status);

// 6. A visitor who comes later
const [late, before] = await enter("lobby");
await check("a visitor who comes later is told the words the room kept and its bell's count", same(before, { kind: "before", said: [{ who: whoA, word: "hello" }], bells: 1 }), before);
const whoLate = (await late.line()).who;
await a.line();
await b.line();

// 7. A visitor leaves
await late.close();
await check("a visitor leaves: the room is told", ...(await each([a, b], { kind: "left", who: whoLate })));
for (const client of [a, b, g]) await client.close();

// 8. The limits. Each room has its own capacity. Wait for the departure broadcast before reconnecting
const visitors = [];
for (let i = 0; i < 8; i++) visitors.push((await enter("full"))[0]);
for (const visitor of visitors) await visitor.line();
const [extra] = await enter("full");
await check("a full room returns 429", visitors.every((visitor) => visitor.status === 101) && extra.status === 429, extra.head);
const [elsewhere] = await enter("elsewhere");
await check("another room can still open", elsewhere.status === 101, elsewhere.head);
await elsewhere.close();
await visitors[0].close();
const place = await visitors.at(-1).line();
await check("a place is released", place.kind === "left", place);
const [again] = await enter("full");
await check("a visitor can reconnect", again.status === 101, again.head);
for (const visitor of [...visitors.slice(1), again]) await visitor.close();

// A minute boundary during the exchange starts a new count. Try a fresh room then
let result, peer, whoPeer, whoSender;
for (let attempt = 0; attempt < 2; attempt++) {
  let sender;
  [sender, whoSender] = await visit(`words-${attempt}`);
  [peer, whoPeer] = await visit(`words-${attempt}`);
  assert.deepEqual(await sender.line(), { kind: "joined", who: whoPeer });
  const started = minute();
  for (let i = 0; i < 30; i++) {
    sender.say({ word: "hello" });
    const [ok, got] = await each([sender, peer], { kind: "said", word: "hello", who: whoSender });
    assert.ok(ok, `message ${i + 1} of 30: ${JSON.stringify(got)}`);
  }
  sender.say({ word: "hello" });
  result = await sender.read();
  sender.cut();
  if (started === minute()) break;
  await peer.close();
}
await check("the thirty-first message closes the sender", isClose(result, 1008), result);
await check("the other visitor sees the departure instead of the extra message", ...(await each([peer], { kind: "left", who: whoSender })));
peer.say({ word: "thanks" });
await check("the other visitor can still send and receive", ...(await each([peer], { kind: "said", word: "thanks", who: whoPeer })));
await peer.close();

// Two independent per-IP counters. Invalid names reach the handler without opening a room. A valid name after the limit
// must be refused before dispatch
let bells, handshakes;
for (let attempt = 0; attempt < 2; attempt++) {
  const ip = `192.0.2.${attempt + 1}`;
  const started = minute();
  [bells, handshakes] = [[], []];
  const names = [...Array(30).fill("Lobby"), "limited"];
  for (const name of names) bells.push((await ring(name, { "cf-connecting-ip": ip })).status);
  for (const name of names) {
    const [client] = await enter(name, { headers: [`cf-connecting-ip: ${ip}`] });
    handshakes.push(client.status);
    client.cut();
  }
  if (started === minute()) break;
}
await check("the bell form limits one IP across rooms", same(bells, [...Array(30).fill(400), 429]), bells);
await check("the handshake has its own limit across rooms", same(handshakes, [...Array(30).fill(404), 429]), handshakes);
