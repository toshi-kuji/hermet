// Run with node crates/hermet-cli/tests/email.mjs. Load the local binding with the same EmailMessage as workerd.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = (name) => readFileSync(new URL("../src/dev/" + name, import.meta.url), "utf8");
const moduleUrl = (source) => "data:text/javascript;base64," + Buffer.from(source).toString("base64");
const source = read("email.js").replace("cloudflare-internal:email", moduleUrl(read("email_message.js")));
const { default: email } = await import(moduleUrl(source));

let stored;
const mail = email({
  NAME: "MAIL",
  STORE: { async fetch(_, { body }) { stored = JSON.parse(body); return { ok: true }; } },
});
const subject = '件名 "test" \\n\n\r\t\u001b\u007f\u0085\u009b\u2028\u2029\u202e\u2069';
const log = console.log;
const lines = [];
try {
  console.log = (line) => lines.push(line);
  await mail.send({ from: "a@example.com", to: "b@example.com", subject, text: "body" });
} finally {
  console.log = log;
}
assert.equal(stored.subject, subject);
assert.equal(lines.length, 1);
const displayed = lines[0].split(", subject ")[1].split(" -> mail/")[0];
assert.doesNotMatch(displayed, /[\u0000-\u001f\u007f-\u009f\u2028\u2029\u202e\u2069]/);
assert.equal(JSON.parse(displayed), subject);
