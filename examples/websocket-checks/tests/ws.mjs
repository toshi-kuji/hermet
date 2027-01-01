// A WebSocket client on a plain socket, so that a test chooses each header of a handshake and each frame it sends. Used
// by the tests of this site, and by those of examples/rooms, examples/languages and examples/languages-checks.
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import net from "node:net";
import { test } from "node:test";
import { inspect, isDeepStrictEqual as same } from "node:util";

export { same };

/** One check, as a test of node:test: whether it holds, and what was seen, shown when it does not. */
export const check = (name, ok, seen) => test(name, () => assert.ok(ok, `seen: ${inspect(seen, { depth: 6, breakLength: 160 }).slice(0, 2000)}`));

/** What `read` gives when nothing came in time, when the connection is gone, and for a Close with this code. */
export const isNone = (got) => same(got, ["none"]);
export const isGone = (got) => same(got, ["gone"]);
export const isClose = (got, code) => Array.isArray(got) && got[0] === "close" && got[1] === code;

const TEXT = 0x1, BINARY = 0x2, CLOSE = 0x8, PING = 0x9, PONG = 0xa;

export class Client {
  static #open = new Set();
  #socket;
  #buffer = Buffer.alloc(0);
  #ended = false;
  #wake = () => {};
  /** The status of the handshake's answer (0 when there was none), and its head. With 101 the connection is open. */
  status = 0;
  head = "";

  /**
   * Sends a handshake to `ws://host/path`. `origin`: null sends none. `headers`: more lines, as "Name: value".
   * `upgrade: false`: a plain GET.
   */
  static async connect(host, path, { origin = `http://${host}`, headers = [], upgrade = true, timeout = 20_000 } = {}) {
    const client = new Client();
    await client.#handshake(host, [
      `GET ${path} HTTP/1.1`,
      `Host: ${host}`,
      ...(upgrade ? ["Upgrade: websocket", "Connection: Upgrade", "Sec-WebSocket-Version: 13", `Sec-WebSocket-Key: ${randomBytes(16).toString("base64")}`] : []),
      ...(origin === null ? [] : [`Origin: ${origin}`]),
      ...headers,
    ], timeout);
    return client;
  }

  /** Cuts every connection that is still open, so that a server that stops has nothing to wait for. */
  static cutAll() {
    for (const client of Client.#open) client.cut();
  }

  async #handshake(host, lines, timeout) {
    const [name, port] = host.split(":");
    this.#socket = net.connect({ host: name, port: Number(port), allowHalfOpen: true });
    Client.#open.add(this);
    const ended = () => {
      this.#ended = true;
      this.#wake();
    };
    this.#socket.on("data", (data) => {
      this.#buffer = Buffer.concat([this.#buffer, data]);
      this.#wake();
    }).on("end", ended).on("error", ended).on("close", ended);
    this.#socket.write(lines.join("\r\n") + "\r\n\r\n");
    const until = Date.now() + timeout;
    let end;
    while ((end = this.#buffer.indexOf("\r\n\r\n")) < 0 && !this.#ended) {
      if (!(await this.#more(until))) {
        this.cut();
        throw new Error(`no answer to the handshake in ${timeout} ms: ${lines[0]}`);
      }
    }
    if (end >= 0) {
      this.head = this.#buffer.subarray(0, end).toString("latin1");
      this.#buffer = this.#buffer.subarray(end + 4);
      this.status = Number(this.head.split(" ", 2)[1]);
    }
    if (this.status !== 101) this.cut();
  }

  /** Waits for more data, or the end of the connection. False when `until` came first. */
  #more(until) {
    return new Promise((resolve) => {
      const timer = setTimeout(() => done(false), Math.max(0, until - Date.now()));
      const done = (came) => {
        clearTimeout(timer);
        this.#wake = () => {};
        resolve(came);
      };
      this.#wake = () => done(true);
    });
  }

  /** The value of a header of the handshake's answer. */
  header(name) {
    const line = this.head.split("\r\n").find((line) => line.toLowerCase().startsWith(name.toLowerCase() + ":"));
    return line?.slice(name.length + 1).trim();
  }

  /** Ends the connection without a Close frame. */
  cut() {
    this.#socket.destroy();
    this.#ended = true;
    Client.#open.delete(this);
  }

  frame(opcode, payload) {
    if (this.#socket.destroyed) return;
    const mask = randomBytes(4);
    const n = payload.length;
    const head = Buffer.alloc(n < 126 ? 2 : n < 65536 ? 4 : 10);
    head[0] = 0x80 | opcode;
    if (n < 126) head[1] = 0x80 | n;
    else if (n < 65536) {
      head[1] = 0x80 | 126;
      head.writeUInt16BE(n, 2);
    } else {
      head[1] = 0x80 | 127;
      head.writeBigUInt64BE(BigInt(n), 2);
    }
    this.#socket.write(Buffer.concat([head, mask, payload.map((byte, i) => byte ^ mask[i % 4])]));
  }
  text(text) {
    this.frame(TEXT, Buffer.from(text));
  }
  binary(payload) {
    this.frame(BINARY, Buffer.from(payload));
  }
  /** Sends a value as JSON text. */
  say(value) {
    this.text(JSON.stringify(value));
  }

  /** The next frame, when the whole of it has arrived. */
  #frame() {
    const data = this.#buffer;
    if (data.length < 2) return;
    let [at, n] = [2, data[1] & 0x7f];
    if (n === 126) {
      if (data.length < 4) return;
      [at, n] = [4, data.readUInt16BE(2)];
    } else if (n === 127) {
      if (data.length < 10) return;
      [at, n] = [10, Number(data.readBigUInt64BE(2))];
    }
    if (data.length < at + n) return;
    this.#buffer = data.subarray(at + n);
    return { last: Boolean(data[0] & 0x80), opcode: data[0] & 0x0f, payload: data.subarray(at, at + n) };
  }

  /**
   * The next message: ["text", string], ["binary", Buffer], ["close", code, reason], ["none"] when nothing came within
   * `wait` milliseconds, or ["gone"]. A Close is answered as a browser does, unless `answerClose` is false.
   */
  async read(wait = 10_000, { answerClose = true } = {}) {
    const until = Date.now() + wait;
    const parts = [];
    let kind;
    for (;;) {
      const frame = this.#frame();
      if (!frame) {
        if (this.#ended) return ["gone"];
        if (!(await this.#more(until))) return ["none"];
        continue;
      }
      const { last, opcode, payload } = frame;
      if (opcode === CLOSE) {
        if (answerClose) this.frame(CLOSE, payload.subarray(0, 2));
        return ["close", payload.length >= 2 ? payload.readUInt16BE(0) : 1005, payload.subarray(2).toString()];
      }
      if (opcode === PING) this.frame(PONG, payload);
      if (opcode === PING || opcode === PONG) continue;
      kind ??= opcode;
      parts.push(payload);
      if (last) return kind === TEXT ? ["text", Buffer.concat(parts).toString()] : ["binary", Buffer.concat(parts)];
    }
  }

  /** The next message as JSON, or as `read` gives it when it is not text. */
  async line(wait) {
    const got = await this.read(wait);
    return got[0] === "text" ? JSON.parse(got[1]) : got;
  }

  async close(code = 1000) {
    const payload = Buffer.alloc(2);
    payload.writeUInt16BE(code);
    this.frame(CLOSE, payload);
    await this.read(2000);
    this.cut();
  }
}

/** Whether nothing arrives at the client for a while, and what did. */
export async function quiet(client, wait = 700) {
  const got = await client.read(wait);
  return [isNone(got), got];
}
