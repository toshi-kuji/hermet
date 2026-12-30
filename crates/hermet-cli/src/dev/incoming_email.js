// hermet dev email: one incoming message as the site's email handler gets it, and what the handler did with it.
// entry.js hands it to the built Worker. Nothing here is sent anywhere.
//
// What it follows of Cloudflare's Email Routing (its documentation, 2026-12): the envelope's from and to, the headers,
// `raw` as a stream that can be read once and that does not say its length (R2 refuses one, there as here, until
// FixedLengthStream gives it), rawSize, setReject, forward with X- headers only, and one reply for each message: from
// an address of the domain the message came to, to its sender, and only to a message with a Message-ID and at most 100
// entries in References. A reply that is refused counts as the one reply.
// What it cannot know, and so accepts: whether a destination address is verified, and the sender's DMARC result.

const PIECE = 64 * 1024;
const REFERENCES = 100;

// The header block of a message: up to the first empty line, with a value that goes on over several lines as one
export function headersOf(bytes) {
  const headers = new Headers();
  // The block ends at the first empty line, which can be the very first one: then there are no headers. Looked for in
  // the bytes, so a large message is not decoded for it
  let end = bytes.length;
  for (let line = 0, next; line < bytes.length; line = next + 1) {
    if (bytes[line] === 10 || (bytes[line] === 13 && bytes[line + 1] === 10)) {
      end = line;
      break;
    }
    next = bytes.indexOf(10, line);
    if (next < 0) break;
  }
  const text = new TextDecoder().decode(bytes.subarray(0, end)).replace(/\r?\n(?=[ \t])/g, "");
  for (const line of text.split(/\r?\n/)) {
    const colon = line.indexOf(":");
    if (colon < 1) continue;
    try {
      headers.append(line.slice(0, colon).trim(), line.slice(colon + 1).trim());
    } catch {
      // Not a header name or value: left out, and still in raw
    }
  }
  return headers;
}

const domain = (address) => address.slice(address.lastIndexOf("@") + 1).toLowerCase();

// { message, done }: the object the handler gets, and a function that says what it did:
// { rejected: "<reason>" | null, forwarded: ["<address>", …], reply: { from, to, raw } | null }
export function incomingEmail({ from, to, bytes }) {
  const headers = headersOf(bytes);
  const did = { rejected: null, forwarded: [], reply: null };
  let answered = false;
  let at = 0;
  const raw = new ReadableStream({
    pull(controller) {
      if (at >= bytes.length) return controller.close();
      controller.enqueue(bytes.slice(at, at + PIECE));
      at += PIECE;
    },
  });
  const message = {
    from,
    to,
    headers,
    raw,
    rawSize: bytes.length,
    canBeForwarded: true,
    setReject(reason) {
      did.rejected = String(reason);
    },
    async forward(address, more) {
      for (const [name] of new Headers(more ?? undefined)) {
        if (!name.startsWith("x-")) throw new Error(`forward: only headers that start with X- can be added (${name})`);
      }
      did.forwarded.push(String(address));
      return { messageId: headers.get("message-id") ?? "" };
    },
    async reply(answer) {
      if (answered) throw new Error("reply: a message can be answered once, and a reply that failed counts");
      answered = true;
      if (!headers.get("message-id")) throw new Error("reply: the message has no Message-ID, so it cannot be answered");
      if ((headers.get("references")?.match(/<[^<>]*>/g) ?? []).length > REFERENCES) throw new Error(`reply: the message has more than ${REFERENCES} entries in References, so it cannot be answered`);
      if (String(answer.to).toLowerCase() !== from.toLowerCase()) throw new Error(`reply: the answer goes to the sender (${from}) only, not to ${answer.to}`);
      if (domain(String(answer.from)) !== domain(to)) throw new Error(`reply: the answer comes from the domain the message was sent to (${domain(to)}), not from ${answer.from}`);
      did.reply = { from: String(answer.from), to: String(answer.to), raw: "" };
      did.reply.raw = typeof answer.raw === "string" ? answer.raw : await new Response(answer.raw).text();
      return { messageId: `<${crypto.randomUUID()}@hermet-dev.invalid>` };
    },
  };
  return { message, done: () => did };
}
