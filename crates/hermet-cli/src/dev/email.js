// hermet dev: the stand-in for a binding that sends email (Cloudflare Email Service). Nothing is sent. Each message is
// logged and kept as a file under .hermet/dev/<mode>/mail/<BINDING>/, so that a person or a test can read what the
// site would have sent.
//
// workerd has no such binding of its own. This module is the binding itself (a wrapped binding): the site's code calls
// env.MAIL.send(...) on the object made here, in the site's own isolate, so an error keeps its `code`.
//
// What the stand-in refuses, as Cloudflare does and with the same code:
// - an argument of the wrong shape (no recipient in to, cc or bcc; an address object without email or name; from or
//   subject missing): a TypeError without a code
// - from, to, cc, bcc or replyTo that is not an address, and a message with neither text nor html: E_VALIDATION_ERROR
// - more than 50 recipients in to, cc and bcc together: E_TOO_MANY_RECIPIENTS
// - a recipient outside the binding's destination_address or allowed_destination_addresses: E_RECIPIENT_NOT_ALLOWED
// - a sender outside the binding's allowed_sender_addresses: E_SENDER_NOT_VERIFIED
// What it cannot know, and so accepts: what depends on the account (verified destination addresses, onboarded sending
// domains, the plan, suppressed addresses, rate and daily limits), and the rules for custom headers and attachments.
//
// innerBindings: NAME (the binding's name), RULES (the binding's restrictions, as written in the configuration),
// STORE (the disk service of the mail folder). EmailMessage is the stand-in in email_message.js.

import { EmailMessage } from "cloudflare-internal:email";

// JSON quoting already escapes C0, quotes and backslashes. Escape only the remaining controls in the log
// (as in hermet_syntax::display_text). The saved record keeps the subject as received.
function loggedSubject(subject) {
  return JSON.stringify(subject).replace(/[\u007f-\u009f\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]/g,
    (c) => "\\u" + c.charCodeAt(0).toString(16).padStart(4, "0"));
}

function coded(code, message) {
  const error = new Error(message);
  error.code = code;
  return error;
}

// One bare address, by the rule of the configuration's own check (is_address in hermet-config): something before one
// @, a host with a dot that neither starts nor ends with one, no whitespace, control characters, or < > , ; "
function isAddress(text) {
  return typeof text === "string" && /^[^\s@<>,;"\u0000-\u001f\u007f-\u009f]+@[^\s@<>,;"\u0000-\u001f\u007f-\u009f.][^\s@<>,;"\u0000-\u001f\u007f-\u009f]*\.[^\s@<>,;"\u0000-\u001f\u007f-\u009f.]+$/.test(text);
}

// string | { email, name } -> { email, name? }; a wrong shape is a TypeError, as the binding's own argument check gives
function address(value, field) {
  if (typeof value === "string") return { email: value };
  if (value && typeof value === "object" && typeof value.email === "string" && typeof value.name === "string") return { email: value.email, name: value.name };
  throw new TypeError(`Incorrect type for the '${field}' field: an address is a string or an object with 'email' and 'name'.`);
}

function addresses(value, field) {
  if (value === undefined || value === null) return [];
  return (Array.isArray(value) ? value : [value]).map((v) => address(v, field));
}

function attachment(a) {
  const content = a?.content;
  const bytes = typeof content === "string" ? content.length : (content?.byteLength ?? 0);
  return { filename: a?.filename, type: a?.type, disposition: a?.disposition, contentId: a?.contentId, encoding: typeof content === "string" ? "base64" : "binary", length: bytes };
}

let count = 0;

export default function (env) {
  const name = env.NAME;
  const rules = env.RULES || {};
  const same = (a, b) => a.toLowerCase() === b.toLowerCase();

  async function keep(id, record) {
    const file = `${Date.now()}-${String(++count).padStart(4, "0")}-${id.slice(1, 9)}.json`;
    const answer = await env.STORE.fetch(`http://mail/${name}/${file}`, { method: "PUT", body: JSON.stringify(record, null, 2) + "\n" });
    if (!answer.ok) throw new Error(`hermet dev: cannot keep the message under mail/${name}/ (${answer.status})`);
    return file;
  }

  return {
    async send(message) {
      if (!message || typeof message !== "object") throw new TypeError("Failed to execute 'send' on 'SendEmail': parameter 1 is not of type 'EmailMessage' or a message object.");
      const id = `<${crypto.randomUUID()}@hermet-dev.invalid>`;

      // The older form: an EmailMessage (cloudflare:email) that carries raw MIME text. The envelope is checked, and the
      // text is kept as it is (a stream is not read)
      if (message instanceof EmailMessage) {
        const to = message.to || rules.destination_address || "";
        if (!isAddress(message.from) || !isAddress(to)) throw coded("E_VALIDATION_ERROR", "the sender or the recipient is not an email address");
        check(message.from, [to]);
        const record = { messageId: id, binding: name, sent: false, from: { email: message.from }, to: [{ email: to }] };
        if (typeof message.raw === "string") record.raw = message.raw;
        const file = await keep(id, record);
        console.log(`hermet dev: email through ${name} (not sent): raw MIME message from ${message.from} to ${to} -> mail/${name}/${file}`);
        return { messageId: id };
      }

      if (message.from === undefined || message.from === null) throw new TypeError("Missing the 'from' field of the message.");
      if (typeof message.subject !== "string") throw new TypeError("Incorrect type for the 'subject' field: the provided value is not of type 'string'.");
      const from = address(message.from, "from");
      const to = addresses(message.to, "to");
      const cc = addresses(message.cc, "cc");
      const bcc = addresses(message.bcc, "bcc");
      const replyTo = message.replyTo === undefined || message.replyTo === null ? undefined : address(message.replyTo, "replyTo");
      const everyone = [...to, ...cc, ...bcc];
      if (everyone.length === 0) throw new TypeError("The message has no recipient: set 'to', 'cc' or 'bcc'.");
      for (const a of [from, ...everyone, ...(replyTo ? [replyTo] : [])]) {
        if (!isAddress(a.email)) throw coded("E_VALIDATION_ERROR", `${JSON.stringify(a.email)} is not an email address`);
      }
      const text = typeof message.text === "string" ? message.text : undefined;
      const html = typeof message.html === "string" ? message.html : undefined;
      if (!text && !html) throw coded("E_VALIDATION_ERROR", "the message has neither text nor html");
      if (everyone.length > 50) throw coded("E_TOO_MANY_RECIPIENTS", "more than 50 recipients in to, cc and bcc");
      check(from.email, everyone.map((a) => a.email));

      const record = { messageId: id, binding: name, sent: false, from, to, subject: message.subject };
      if (cc.length) record.cc = cc;
      if (bcc.length) record.bcc = bcc;
      if (replyTo) record.replyTo = replyTo;
      if (message.headers && typeof message.headers === "object") record.headers = { ...message.headers };
      if (text !== undefined) record.text = text;
      if (html !== undefined) record.html = html;
      if (Array.isArray(message.attachments) && message.attachments.length) record.attachments = message.attachments.map(attachment);
      const file = await keep(id, record);
      console.log(`hermet dev: email through ${name} (not sent): from ${from.email} to ${everyone.map((a) => a.email).join(", ")}, subject ${loggedSubject(record.subject)} -> mail/${name}/${file}`);
      return { messageId: id };
    },
  };

  // The binding's restrictions
  function check(sender, recipients) {
    const senders = rules.allowed_sender_addresses;
    if (Array.isArray(senders) && senders.length && !senders.some((s) => same(s, sender))) {
      throw coded("E_SENDER_NOT_VERIFIED", `the sender ${sender} is not in the allowed_sender_addresses of ${name}`);
    }
    // Each restriction that is set holds by itself: with destination_address, that one address only, whatever the
    // allowlist adds; with an allowlist, its addresses only
    const only = rules.destination_address;
    const list = Array.isArray(rules.allowed_destination_addresses) && rules.allowed_destination_addresses.length ? rules.allowed_destination_addresses : null;
    const outside = recipients.find((r) => (only && !same(only, r)) || (list && !list.some((a) => same(a, r))));
    if (outside !== undefined) throw coded("E_RECIPIENT_NOT_ALLOWED", `the recipient ${outside} is not allowed by ${name} (destination_address, allowed_destination_addresses)`);
  }
}
