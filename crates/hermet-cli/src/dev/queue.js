// hermet dev: the stand-in for Cloudflare Queues. One Worker holds every queue of the mode, in memory.
//
// A binding that sends (bindings::queue() in cloudflare.rs) is workerd's own queue binding, served by this Worker:
// workerd posts each send here (POST /message, POST /batch), and the binding's props say which queue it is.
// A queue the site receives from (triggers::queue(NAME)) is delivered to the site's own queue handler, through an
// entrypoint of entry.js that only this Worker is bound to.
//
// What is the same as on Cloudflare: a batch holds up to max_batch_size messages; each message is acknowledged or
// retried on its own; a message is delivered max_retries + 1 times at most, and then goes to the consumer's dead
// letter queue, or is dropped when it has none; the limits of a send (128 KB a message, 100 messages and 256 KB a batch).
// What is not: nothing is waited for. A batch starts as soon as a message is there (max_batch_timeout is not waited
// for), a retry is delivered again at once (the consumer's retry_delay is said in the log, not waited for), and a delay
// asked for with a send is not waited for. Batches are handled one at a time, whatever the consumer's max_concurrency
// (one at a time is within any of its values). The messages are kept in memory and are gone when hermet dev stops or
// starts the site again. A message serialized with v8
// (contentType "v8") is refused: JSON, text and bytes are delivered.
//
// A message for a queue this site has no consumer for (a queue another Worker receives from, or a dead letter queue
// nobody reads here) is kept, up to KEPT of them, and said so.
//
// Bindings: SITE (the entrypoint HermetDevQueue of the site), CONSUMERS ({ "<queue>": { consumer, maxBatchSize,
// maxRetries, deadLetterQueue, retryDelay } }).
// POST /put with props { admin: true } (the admin door, for hermet dev queue): { consumer, body } puts one JSON message
// into the consumer's queue and answers when it is finished: { queue, id, deliveries, end }.

const MAX_MESSAGE_BYTES = 128_000;
const MAX_BATCH_MESSAGES = 100;
const MAX_BATCH_BYTES = 256_000;
const KEPT = 1000;
// A batch starts this long after its first message, so that what one handler sends is delivered together
const LINGER_MS = 20;

const queues = new Map(); // queue -> { items, head, bytes }
const watched = new Map(); // id -> { deliveries, end, done, resolve } of a message put by hermet dev queue, until it is read
let draining = false;

function queueState(queue) {
  let state = queues.get(queue);
  if (!state) queues.set(queue, (state = { items: [], head: 0, bytes: 0 }));
  return state;
}

function compact(state) {
  if (state.head === state.items.length) {
    state.items = [];
    state.head = 0;
  } else if (state.head >= 1024 && state.head * 2 >= state.items.length) {
    state.items = state.items.slice(state.head);
    state.head = 0;
  }
}

function queueLength(queue) {
  const state = queues.get(queue);
  return state ? state.items.length - state.head : 0;
}

function peekOldest(queue) {
  const state = queues.get(queue);
  return state && state.head < state.items.length ? state.items[state.head] : undefined;
}

function enqueue(queue, message) {
  const state = queueState(queue);
  state.items.push(message);
  state.bytes += size(message.body);
  return state;
}

function dequeueOne(queue) {
  const state = queues.get(queue);
  if (!state || state.head >= state.items.length) return undefined;
  const message = state.items[state.head];
  state.items[state.head] = undefined;
  state.head++;
  state.bytes -= size(message.body);
  compact(state);
  return message;
}

function dequeueBatch(queue, max) {
  const state = queues.get(queue);
  if (!state || state.head >= state.items.length || max <= 0) return [];
  const count = Math.min(max, state.items.length - state.head);
  const batch = new Array(count);
  for (let i = 0; i < count; i++) {
    const message = state.items[state.head];
    state.items[state.head] = undefined;
    state.head++;
    state.bytes -= size(message.body);
    batch[i] = message;
  }
  compact(state);
  return batch;
}

const newId = () => crypto.randomUUID().replaceAll("-", "");

function base64(bytes) {
  let text = "";
  for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
  return btoa(text);
}

// The size of what base64 text stands for
const size = (b64) => Math.floor((b64.length * 3) / 4) - (b64.endsWith("==") ? 2 : b64.endsWith("=") ? 1 : 0);

// `from`: the message this one continues in a dead letter queue (it keeps its id and the time it was sent)
function put(env, queue, format, body, delay, from) {
  const message = { id: from?.id ?? newId(), timestamp: from?.timestamp ?? Date.now(), attempts: 0, format, body };
  enqueue(queue, message);
  if (delay > 0) console.log(`hermet dev: queue ${queue}: a delay of ${delay} s was asked for; it is not waited for here`);
  if (!env.CONSUMERS[queue]) {
    if (queueLength(queue) > KEPT) dequeueOne(queue);
    console.log(`hermet dev: queue ${queue}: message ${message.id} kept (this site has no consumer for the queue; ${queueLength(queue)} kept)`);
  }
  return message;
}

function refuse(status, why) {
  console.error(`hermet dev: a send to a queue was refused: ${why}`);
  return new Response(why + "\n", { status });
}

// What Cloudflare decides for each message of a delivered batch: the first of ack() and retry() called on a message
// holds; a message with neither follows ackAll() or retryAll(), whichever was called first; with none of them, it is
// acknowledged when the handler returned and retried when it threw.
function finished(answer, id) {
  const own = answer.calls?.[id] ?? answer.all;
  if (own) return own === "ack";
  return answer.outcome === "ok";
}

async function deliver(env, queue, consumer) {
  const batch = dequeueBatch(queue, consumer.maxBatchSize);
  for (const message of batch) message.attempts++;
  let answer;
  try {
    const response = await env.SITE.fetch("http://site/queue", { method: "POST", body: JSON.stringify({ queue, messages: batch }) });
    answer = await response.json();
  } catch (error) {
    console.error(`hermet dev: queue ${queue}: the delivery failed:`, error);
    answer = { outcome: "exception" };
  }
  if (answer.outcome === "no queue handler") {
    console.error(`hermet dev: queue ${queue}: the site's Worker has no queue handler (#[event(queue)] calling hermet::queue): the batch counts as failed`);
  }
  const tries = consumer.maxRetries + 1;
  for (const message of batch) {
    const said = `hermet dev: queue ${queue} (${consumer.consumer}): message ${message.id}, delivery ${message.attempts} of ${tries}`;
    // A message put by hermet dev queue is followed until it leaves this queue (it keeps its id in a dead letter queue)
    const watch = watched.get(message.id);
    const end = (how) => {
      if (!watch) return;
      watch.end = how;
      watched.delete(message.id);
      watch.resolve();
    };
    if (watch) watch.deliveries = message.attempts;
    if (finished(answer, message.id)) {
      console.log(`${said}: done`);
      end("done");
    } else if (message.attempts < tries) {
      console.log(consumer.retryDelay > 0 ? `${said}: retried (retry_delay ${consumer.retryDelay} s is not waited for here)` : `${said}: retried`);
      enqueue(queue, message);
    } else if (consumer.deadLetterQueue) {
      console.log(`${said}: not done; moved to the dead letter queue ${consumer.deadLetterQueue}`);
      end("dead letter queue " + consumer.deadLetterQueue);
      put(env, consumer.deadLetterQueue, message.format, message.body, 0, message);
    } else {
      console.log(`${said}: not done; dropped (the consumer has no dead letter queue)`);
      end("dropped");
    }
  }
}

// One delivery loop at a time. A send that arrives while it runs only adds its message: the loop finds it.
async function drain(env) {
  if (draining) return;
  draining = true;
  try {
    await scheduler.wait(LINGER_MS);
    for (;;) {
      const queue = Object.keys(env.CONSUMERS).find((name) => queueLength(name) > 0);
      if (!queue) break;
      await deliver(env, queue, env.CONSUMERS[queue]);
    }
  } finally {
    draining = false;
  }
}

export default {
  async fetch(request, env, ctx) {
    const { pathname } = new URL(request.url);
    if (request.method !== "POST") return new Response("not found\n", { status: 404 });

    if (ctx.props?.admin === true) {
      if (pathname !== "/put") return new Response("not found\n", { status: 404 });
      const { consumer, body } = await request.json();
      const queue = Object.keys(env.CONSUMERS).find((name) => env.CONSUMERS[name].consumer === consumer);
      if (!queue) return new Response("no such consumer\n", { status: 404 });
      const message = put(env, queue, "json", base64(new TextEncoder().encode(JSON.stringify(body))), 0);
      let resolve;
      const done = new Promise((r) => {
        resolve = r;
      });
      const watch = { deliveries: 0, end: null, done, resolve };
      watched.set(message.id, watch);
      const ownsDrain = !draining;
      ctx.waitUntil(drain(env));
      if (ownsDrain) {
        await watch.done;
      } else {
        // Looked at from this request's own timer: the loop that finishes the message may run in another request
        while (watch.end === null) await Promise.race([watch.done, scheduler.wait(20)]);
      }
      return Response.json({ queue, id: message.id, deliveries: watch.deliveries, end: watch.end });
    }

    const queue = ctx.props?.queue;
    if (typeof queue !== "string") return new Response("not found\n", { status: 404 });
    const delay = Number(request.headers.get("x-msg-delay-secs") ?? 0);
    if (pathname === "/message") {
      const format = request.headers.get("x-msg-fmt") ?? "v8";
      const bytes = new Uint8Array(await request.arrayBuffer());
      if (format === "v8") return refuse(400, `queue ${queue}: hermet dev delivers JSON, text and bytes; a message serialized with v8 is not delivered here`);
      if (bytes.length > MAX_MESSAGE_BYTES) return refuse(413, `queue ${queue}: message length of ${bytes.length} bytes exceeds limit of ${MAX_MESSAGE_BYTES}`);
      put(env, queue, format, base64(bytes), delay);
    } else if (pathname === "/batch") {
      const { messages } = await request.json();
      // Before the sizes: size() reads a body as base64, which says nothing of a message that is refused anyway
      if (messages.some((m) => (m.contentType ?? "v8") === "v8")) return refuse(400, `queue ${queue}: hermet dev delivers JSON, text and bytes; a message serialized with v8 is not delivered here`);
      const total = messages.reduce((sum, m) => sum + size(m.body), 0);
      const largest = Math.max(0, ...messages.map((m) => size(m.body)));
      if (messages.length > MAX_BATCH_MESSAGES) return refuse(413, `queue ${queue}: batch message count of ${messages.length} exceeds limit of ${MAX_BATCH_MESSAGES}`);
      if (largest > MAX_MESSAGE_BYTES) return refuse(413, `queue ${queue}: message in batch of ${largest} bytes exceeds limit of ${MAX_MESSAGE_BYTES}`);
      if (total > MAX_BATCH_BYTES) return refuse(413, `queue ${queue}: batch size of ${total} bytes exceeds limit of ${MAX_BATCH_BYTES}`);
      for (const m of messages) put(env, queue, m.contentType, m.body, m.delaySecs ?? delay);
    } else if (pathname !== "/metrics") {
      return new Response("not found\n", { status: 404 });
    }
    ctx.waitUntil(drain(env));
    const state = queues.get(queue);
    const metrics = {
      backlogCount: queueLength(queue),
      backlogBytes: state?.bytes ?? 0,
      oldestMessageTimestamp: peekOldest(queue)?.timestamp ?? 0,
    };
    return Response.json(pathname === "/metrics" ? metrics : { metadata: { metrics } });
  },
};
