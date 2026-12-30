// Run with node crates/hermet-cli/tests/incoming_email.mjs. The message hermet dev email hands to the site's handler.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const source = readFileSync(new URL("../src/dev/incoming_email.js", import.meta.url));
const { headersOf, incomingEmail } = await import("data:text/javascript;base64," + source.toString("base64"));
const bytes = (text) => new TextEncoder().encode(text);

// Headers: a value over several lines is one, a name that is there twice has both, the body is not read for them
for (const end of ["\r\n", "\n"]) {
  const headers = headersOf(bytes(["Message-ID: <1@example.com>", "Subject: one", "\ttwo", " three", "Received: a", "Received: b", "bad name: x", "no colon", "", "Body: not a header", ""].join(end)));
  assert.equal(headers.get("message-id"), "<1@example.com>");
  assert.equal(headers.get("subject"), "one\ttwo three");
  assert.equal(headers.get("received"), "a, b");
  assert.equal(headers.get("body"), null);
  assert.equal([...headers].length, 3);
}
assert.equal([...headersOf(bytes(""))].length, 0);
assert.equal(headersOf(bytes("Subject: no body")).get("subject"), "no body");

const text = "Message-ID: <1@example.com>\r\nSubject: x\r\n\r\n" + "0123456789abcdef".repeat(10_000) + "\0\u00e9";
const make = (raw = text) => incomingEmail({ from: "a@example.com", to: "inbox+tag@example.org", bytes: bytes(raw) });
const answer = (from, to, raw = "raw") => ({ from, to, raw });

// The message as it was given, and nothing done with it
{
  const { message, done } = make();
  assert.deepEqual([message.from, message.to, message.rawSize, message.canBeForwarded], ["a@example.com", "inbox+tag@example.org", bytes(text).length, true]);
  assert.deepEqual(new Uint8Array(await new Response(message.raw).arrayBuffer()), bytes(text));
  assert.throws(() => new Response(message.raw));
  assert.deepEqual(done(), { rejected: null, forwarded: [], reply: null });
}
// Rejected, forwarded
{
  const { message, done } = make();
  message.setReject("No such address");
  await message.forward("b@example.net", new Headers({ "X-From": "inbox" }));
  await assert.rejects(message.forward("c@example.net", new Headers({ Subject: "changed" })), /X-/);
  assert.deepEqual(done(), { rejected: "No such address", forwarded: ["b@example.net"], reply: null });
}
// Answered: once, to the sender, from the domain the message came to, and only with a Message-ID
{
  await assert.rejects(make().message.reply(answer("inbox@example.org", "b@example.com")), /to the sender/);
  await assert.rejects(make().message.reply(answer("inbox@example.net", "a@example.com")), /domain/);
  const { message, done } = make();
  await message.reply(answer("inbox@Example.org", "A@example.com", new Response("from a stream").body));
  await assert.rejects(message.reply(answer("inbox@example.org", "a@example.com")), /once/);
  assert.deepEqual(done().reply, { from: "inbox@Example.org", to: "A@example.com", raw: "from a stream" });
  await assert.rejects(make("Subject: x\r\n\r\n").message.reply(answer("inbox@example.org", "a@example.com")), /Message-ID/);
}
// A reply that was refused is the one reply: a correct one after it is refused too
{
  const { message, done } = make();
  await assert.rejects(message.reply(answer("inbox@example.net", "a@example.com")), /domain/);
  await assert.rejects(message.reply(answer("inbox@example.org", "a@example.com")), /once/);
  assert.equal(done().reply, null);
}
// References: 100 entries are answered, 101 are not
for (const [count, end] of [[100, "\r\n"], [100, "\n"], [101, "\r\n"], [101, "\n"]]) {
  const references = Array.from({ length: count }, (_, i) => `<${i}@example.com>`).join(end + " ");
  const { message, done } = make(["Message-ID: <1@example.com>", "References: " + references, "", "text"].join(end));
  const reply = message.reply(answer("inbox@example.org", "a@example.com"));
  if (count > 100) await assert.rejects(reply, /more than 100 entries in References/);
  else await reply;
  assert.equal(done().reply !== null, count === 100);
}
// The first line is empty: no headers, and what follows is the body, whatever it looks like
for (const end of ["\r\n", "\n"]) {
  const raw = end + ["Message-ID: <body@example.org>", "Subject: body text"].join(end);
  const { message, done } = make(raw);
  assert.deepEqual([...message.headers], []);
  assert.deepEqual(new Uint8Array(await new Response(message.raw).arrayBuffer()), bytes(raw));
  await assert.rejects(message.reply(answer("inbox@example.org", "a@example.com")), /no Message-ID/);
  assert.equal(done().reply, null);
}
