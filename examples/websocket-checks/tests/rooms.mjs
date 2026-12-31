// The WebSocket routes of this test site, on hermet dev (nothing reaches Cloudflare):
//   node tests/rooms.mjs
// It builds the default mode (the routes are on) and the stopped mode with hermet build and starts hermet dev on
// each, on port 8805 (HERMET names the hermet executable; default: hermet on PATH). The client is in tests/ws.mjs:
//  - which handshakes the Gate lets through (an Origin that is the site's), and what the others are answered
//  - the rooms: who receives what, what a callback reads, the room's storage
//  - the messages that do not fit (size, binary, not JSON, not the type) and the Close code of each
//  - a handler's send to a room, and what it is refused for
//  - a mode whose routes are stopped
import { request } from "../../../scripts/site-test.mjs";
import { B, HOST, LARGEST, build, connect, enter, notify, withDev } from "./site.mjs";
import { check, isClose, isNone, quiet, same } from "./ws.mjs";

const EMPTY = '{"text":""}'.length;
/** {"text":"…"} of exactly n bytes of UTF-8. */
function textOf(n, fill = "a") {
  const [room, unit] = [n - EMPTY, Buffer.byteLength(fill)];
  return `{"text":"${fill.repeat(Math.floor(room / unit))}${"a".repeat(room % unit)}"}`;
}

build("default");
await withDev("default", async (said) => {
  await handshakes();
  const lobby = await rooms();
  await names();
  const text = await twoRoutes(lobby);
  await doNotFit();
  const sizes = await fromTheRoom();
  await fromAHandler(...sizes);
  for (const client of [...sizes, lobby, text]) await client.close();
  // The bindings to the two classes are Hermet's: the site's code is not given them, so only Hermet calls a room
  const { body } = await request(B + "/bindings");
  const refusal = "a binding of the WebSocket routes is Hermet's and cannot be used here (a handler sends to a room with Deps::room)";
  await check("the site's code is not given Hermet's bindings to the two classes", body === JSON.stringify([refusal, refusal]), body);
  const errors = said().split("\n").filter((line) => /panicked|unreachable/i.test(line));
  await check("the Worker did not panic", errors.length === 0, errors);
});

// A mode whose routes are stopped (WebSockets::DisabledKeepData)
build("stopped");
await withDev("stopped", async (said) => {
  let c = await connect("/rooms/a/ws");
  await check("stopped: a handshake is refused with 503", c.status === 503, c.head);
  c = await connect("/rooms/a/ws", { origin: "https://evil.example" });
  await check("stopped: a handshake from another site is still answered 403", c.status === 403, c.head);
  const sent = await notify("rooms", "a", { text: "x" });
  await check("stopped: a handler's send is refused", sent.result === "stopped", sent);
  await check("stopped: the Gate says in its log what refused the handshake", said().includes("the WebSocket routes are not on in this mode"), said().slice(-1500));
});

async function handshakes() {
  let c = await connect("/rooms/a/ws");
  await check("handshake: the site's Origin and no Sec-Fetch-Site (what Chromium sends) is let through", c.status === 101, c.head);
  let hello = await c.line();
  await check("handshake: the connection's callback reads the route's ID, the room's name, the connection's ID and the route's value",
    hello.kind === "hello" && hello.route === "rooms" && hello.room === "a" && /^[0-9a-f]{32}$/.test(hello.connection) && hello.room_param === "a", hello);
  await c.close();
  for (const [name, options] of [
    ["the Origin of another site", { origin: "https://evil.example" }],
    ["no Origin", { origin: null }],
    ["Origin: null", { origin: "null" }],
    ["the site's host under another scheme", { origin: `https://${HOST}` }],
    ["the site's Origin with Sec-Fetch-Site: cross-site", { headers: ["Sec-Fetch-Site: cross-site"] }],
    ["the site's Origin with Sec-Fetch-Site: same-site", { headers: ["Sec-Fetch-Site: same-site"] }],
    ["no Origin with Sec-Fetch-Site: same-origin", { origin: null, headers: ["Sec-Fetch-Site: same-origin"] }],
  ]) {
    c = await connect("/rooms/a/ws", options);
    await check(`handshake: ${name} is refused with 403`, c.status === 403, c.head);
  }
  c = await connect("/rooms/a/ws", { headers: ["Sec-Fetch-Site: same-origin"] });
  await check("handshake: the site's Origin with Sec-Fetch-Site: same-origin is let through", c.status === 101, c.head);
  await c.close();
  c = await connect("/rooms/a/ws", { upgrade: false });
  await check("handshake: a plain GET of the route's URL is answered 426", c.status === 426, c.head);
  c = await connect("/rooms/closed/ws");
  await check("handshake: a refusal of the site's function is the answer (403), and no connection opens", c.status === 403, c.head);
  c = await connect("/rooms/api/ws");
  await check("handshake: a GET API at a path the route's pattern matches keeps the path (200, no connection)", c.status === 200, c.head);
  c = await connect(`/rooms/${"x".repeat(513)}/ws`);
  await check("handshake: a room name over 512 bytes is answered 404", c.status === 404, c.head);
  [c, hello] = await enter("x".repeat(512));
  await check("handshake: a room name of 512 bytes is a room", c.status === 101 && hello.room === "x".repeat(512), c.head);
  await c.close();
  const { status } = await request(B + "/rooms/a/ws", { method: "POST", headers: { origin: B } });
  await check("handshake: a POST to the route's URL is not a handshake", status === 404 || status === 405, status);

  // What the room is told about the connection is what the Gate wrote: a browser that sends the same names sets nothing
  const forged = new URLSearchParams({ kept: JSON.stringify({ id: "forged", params: [["room", "other"]] }) });
  const [c1, hello1] = await enter("a", { headers: [`x-hermet-connection-token: ${forged}`, "Cookie: kept=forged"] });
  await check("the Gate supplies its own connection header even if the browser sends a valid one",
    c1.status === 101 && typeof hello1.connection === "string" && hello1.connection !== "forged" && hello1.room_param === "a", [c1.status, hello1]);
  const c2 = await connect(`/rooms/a/ws?${forged}`);
  const hello2 = c2.status === 101 ? await c2.line() : undefined;
  await check("what the room learns of a connection cannot be set by the browser (a query named as the Gate's, a header)",
    hello2 && hello2.connection !== "forged" && hello2.room_param === "a" && hello2.room === "a" && hello2.kept == null && hello1.kept == null, [hello1, hello2]);
  await c1.close();
  await c2.close();
}

/** Returns the connection that stays, in the room "lobby". */
async function rooms() {
  const [a1, h1] = await enter("lobby");
  const [a2, h2] = await enter("lobby");
  const [b1, h3] = await enter("other");
  await check("rooms: each connection has an ID of its own", new Set([h1.connection, h2.connection, h3.connection]).size === 3, [h1, h2, h3]);
  a1.say({ text: "hello" });
  let got = [await a1.line(), await a2.line()];
  const want = { kind: "said", from: h1.connection, text: "hello" };
  await check("rooms: a message to the room reaches every connection of the room, the sender's included", same(got, [want, want]), got);
  await check("rooms: another room receives none of it", ...(await quiet(b1)));
  got = [];
  for (const client of [a1, a2, b1]) {
    client.say({ text: "count" });
    got.push(await client.line());
  }
  await check("rooms: a room's storage is the room's own (the count goes 1, 2 in one room and 1 in the other)", same(got, [1, 2, 1].map((count) => ({ kind: "count", count }))), got);
  await check("rooms: an answer to the sender reaches no other connection", ...(await quiet(a2)));
  a1.say({ text: "keys" });
  got = await a1.line();
  await check("rooms: the storage lists the site's keys alone, under the names the site gave", same(got, { kind: "refused", why: "count" }), got);
  a1.say({ text: "fail" });
  a1.say({ text: "after" });
  got = await a1.line();
  await check("rooms: a callback that answers an error leaves the connection open", same(got, { kind: "said", from: h1.connection, text: "after" }), got);
  await a2.line();
  await a2.close();
  got = await a1.line();
  await check("rooms: a connection that closes is told to the room, with its ID", same(got, { kind: "left", connection: h2.connection, user: null }), got);
  await b1.close();
  return a1;
}

// Room names with a ":" and in Japanese are rooms of their own
async function names() {
  const names = ["a:b", "a", "b", "部屋", "部", "5:rooms"];
  const clients = [];
  for (const name of names) clients.push(await enter(name));
  await check("room names: a name with ':' and a name in Japanese reach the callback as they were given", same(clients.map(([, hello]) => hello?.room), names), clients.map(([, hello]) => hello));
  clients[0][0].say({ text: "to a:b" });
  clients[3][0].say({ text: "to 部屋" });
  const firsts = [];
  for (const [client] of clients) firsts.push(await client.line(1000));
  await check("room names: each is its own room (a message to 'a:b' and one to '部屋' reach those two alone)",
    firsts.every((got, i) => (i === 0 ? got.text === "to a:b" : i === 3 ? got.text === "to 部屋" : isNone(got))), firsts);
  for (const [client] of clients) await client.close();
}

// Two routes with a room of the same name. Returns the connection to the second route
async function twoRoutes(a1) {
  const t = await connect("/text/ws");
  await check("two routes: the second route's handshake is let through", t.status === 101, t.head);
  const [l] = await enter("lobby");
  a1.say({ text: "to rooms/lobby" });
  let got = await l.line();
  const [ok, other] = await quiet(t);
  await check("two routes: a message to the room 'lobby' of one route does not reach the room 'lobby' of the other", got.text === "to rooms/lobby" && ok, [got, other]);
  await a1.line();
  t.text('"hi"');
  got = await t.read();
  await check("a route whose messages are a String: it travels as a JSON string each way", same(got, ["text", '"you said: hi"']), got);
  t.text("hi");
  got = await t.read();
  await check("a route whose messages are a String: text that is not a JSON string closes the connection with 1008", isClose(got, 1008), got);
  await l.close();
  return t;
}

// Messages from a browser that do not fit
async function doNotFit() {
  for (const [name, code, send] of [
    ["one byte over the largest size", 1009, (c) => c.text(textOf(LARGEST + 1))],
    ["one byte over the largest size, in Japanese", 1009, (c) => c.text(textOf(LARGEST + 1, "あ"))],
    ["a small value with whitespace up to one byte over", 1009, (c) => c.text('{"text":"hi"}'.padStart(LARGEST + 1))],
    ["a binary message", 1003, (c) => c.binary('{"text":"hi"}')],
    ["text that is not JSON", 1008, (c) => c.text("hello")],
    ["JSON that is not a value of the route's type", 1008, (c) => c.text('{"text":1}')],
    ["JSON of another type", 1008, (c) => c.text('"hello"')],
  ]) {
    const [c, hello] = await enter("fit");
    const [watcher] = await enter("fit");
    send(c);
    const got = await c.read();
    // No callback was called: the room heard nothing but the connection closing
    const heard = await watcher.line(3000);
    await check(`a message that does not fit: ${name} closes the connection with ${code}, and no callback of a message is called`,
      isClose(got, code) && same(heard, { kind: "left", connection: hello.connection, user: null }), [got, heard]);
    await watcher.close();
  }
  for (const [name, fill] of [["in ASCII", "a"], ["in Japanese (bytes are counted, not characters)", "あ"]]) {
    const [c] = await enter("fit");
    const text = textOf(LARGEST, fill);
    c.text(text);
    const got = await c.line();
    // The callback answers a long text with the number of bytes of the text it was given
    await check(`the largest size from a browser: a message of exactly 65,536 bytes ${name} reaches the callback`,
      Buffer.byteLength(text) === LARGEST && same(got, { kind: "count", count: LARGEST - EMPTY }), got);
    await c.close();
  }
}

// Messages from the room. Returns the two connections of the room "sizes"
async function fromTheRoom() {
  const [s1] = await enter("sizes");
  const [s2] = await enter("sizes");
  s1.say({ text: "largest" });
  let [got1, got2] = [await s1.read(), await s2.read()];
  await check("the largest size from the room: a message of exactly 65,536 bytes is sent to the room",
    got1[0] === "text" && Buffer.byteLength(got1[1]) === LARGEST && same(got1, got2), [got1[0], got1[1]?.length, got2[0]]);
  s1.say({ text: "over" });
  got1 = await s1.line();
  let ok;
  [ok, got2] = await quiet(s2);
  const want = "the message is 65537 bytes as JSON, and a message is at most 65536 bytes";
  await check("the largest size from the room: one byte over is sent to no one, and the callback is answered with the sizes",
    same(got1, { kind: "refused", why: `${want} / ${want}` }) && ok, [got1, got2]);
  s1.say({ text: "still here" });
  [got1, got2] = [await s1.line(), await s2.line()];
  await check("the largest size from the room: the connections stay open", got1.text === "still here" && got2.text === "still here", [got1, got2]);
  return [s1, s2];
}

// A handler sends to a room
async function fromAHandler(s1, s2) {
  const [o1] = await enter("elsewhere");
  let sent = await notify("rooms", "sizes", { text: "from a form" });
  let got = [await s1.line(), await s2.line()];
  let [ok, other] = await quiet(o1);
  const notice = { kind: "notice", text: "from a form", saved: 1 };
  await check("a handler's send: the connections of the room receive it, and another room does not",
    same(sent, { result: "sent", actual_bytes: null, max_bytes: null }) && same(got, [notice, notice]) && ok, [sent, got, other]);
  sent = [await notify("rooms", "nobody-here", { text: "kept" }), await notify("rooms", "nobody-here", { text: "kept too" })];
  const [n] = await enter("nobody-here");
  sent.push(await notify("rooms", "nobody-here", { text: "third" }));
  got = await n.line();
  await check("a handler's send: a room with no connection succeeds, and what its callback saved is there",
    sent[0].result === "sent" && sent[1].result === "sent" && same(got, { kind: "notice", text: "third", saved: 3 }), [sent, got]);
  await n.close();
  for (const [name, japanese] of [["in ASCII", false], ["in Japanese", true]]) {
    sent = await notify("rooms", "sizes", { bytes: LARGEST, japanese });
    got = await s1.line();
    await s2.read();
    // The callback passes a long text on as the number of bytes of the text it was given
    await check(`the largest size from a handler: a message of exactly 65,536 bytes ${name} reaches the room's callback`,
      sent.result === "sent" && same(got, { kind: "count", count: LARGEST - EMPTY }), [sent, got]);
    sent = await notify("rooms", "sizes", { bytes: LARGEST + 1, japanese });
    [ok, got] = await quiet(s1);
    await check(`the largest size from a handler: one byte over ${name} is answered with the actual size and the largest, and the room is not called`,
      same(sent, { result: "too large", actual_bytes: LARGEST + 1, max_bytes: LARGEST }) && ok, [sent, got]);
  }
  sent = await notify("nowhere", "sizes", { text: "x" });
  await check("a handler's send with a constant that is not registered as a route is answered with an error", sent.result === "not registered", sent);
  sent = await notify("text", "lobby", { text: "x" });
  await check("a handler's send to a route with no callback for handlers is answered with an error", sent.result === "no callback", sent);
  sent = await notify("rooms", "x".repeat(513), { text: "x" });
  await check("a handler's send to a room name over 512 bytes is answered with an error", sent.result === "room name too long", sent);
  sent = await notify("rooms", "sizes", { text: "fail" });
  [ok, got] = await quiet(s1);
  await check("a handler's send whose callback answers an error is answered with that, and nothing is sent", sent.result === "callback failed" && ok, [sent, got]);
  await o1.close();
}
