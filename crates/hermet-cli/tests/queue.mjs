// Run with node crates/hermet-cli/tests/queue.mjs. Unit tests and scaling benchmark for hermet dev's queue stand-in.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { performance } from "node:perf_hooks";

const source = readFileSync(new URL("../src/dev/queue.js", import.meta.url), "utf8");
let moduleSeq = 0;
const loadQueue = () =>
  import("data:text/javascript;base64," + Buffer.from(`${source}\n// instance ${++moduleSeq}\n`).toString("base64"));

const encodeB64 = (text) => Buffer.from(text, "utf8").toString("base64");
const decodeB64 = (b64) => Buffer.from(b64, "base64").toString("utf8");

async function withHarness(fn) {
  const { default: worker } = await loadQueue();
  const origScheduler = globalThis.scheduler;
  const origLog = console.log;
  const origError = console.error;
  const logs = [];
  const errors = [];
  const waits = [];
  let waitMode = "manual"; // "manual" | "immediate"
  const pendingWaits = [];

  globalThis.scheduler = {
    wait(ms) {
      waits.push(ms);
      if (waitMode === "immediate") return Promise.resolve();
      return new Promise((resolve) => pendingWaits.push(resolve));
    },
  };
  console.log = (...args) => logs.push(args.join(" "));
  console.error = (...args) => errors.push(args.join(" "));

  const releaseAllWaits = () => {
    while (pendingWaits.length > 0) pendingWaits.shift()();
  };
  const releaseNextWait = () => {
    const next = pendingWaits.shift();
    if (next) next();
  };
  const setWaitMode = (mode) => {
    waitMode = mode;
  };

  try {
    return await fn({ worker, logs, errors, waits, pendingWaits, releaseAllWaits, releaseNextWait, setWaitMode });
  } finally {
    globalThis.scheduler = origScheduler;
    console.log = origLog;
    console.error = origError;
  }
}

function makeCtx(props, pending) {
  return {
    props,
    waitUntil(promise) {
      pending.push(Promise.resolve(promise));
    },
  };
}

async function flushPending(pending) {
  for (let i = 0; i < pending.length; i++) await pending[i];
  pending.length = 0;
}

// 1. POST /message, POST /batch, POST /metrics: exact backlogCount, backlogBytes, oldestMessageTimestamp
await withHarness(async ({ worker, releaseAllWaits }) => {
  const delivered = [];
  const pending = [];
  const env = {
    CONSUMERS: {
      jobs: { consumer: "jobs", maxBatchSize: 2, maxRetries: 0, deadLetterQueue: null, retryDelay: 0 },
    },
    SITE: {
      async fetch(_, { body }) {
        const payload = JSON.parse(body);
        delivered.push(payload);
        return Response.json({ outcome: "ok", calls: {}, all: "ack" });
      },
    },
  };

  // Empty queue metrics before any send
  {
    const res = await worker.fetch(new Request("http://queues/metrics", { method: "POST" }), env, makeCtx({ queue: "jobs" }, pending));
    assert.equal(res.status, 200);
    assert.deepEqual(await res.json(), { backlogCount: 0, backlogBytes: 0, oldestMessageTimestamp: 0 });
  }

  // Send one message via POST /message
  const msg1 = JSON.stringify({ step: 1 });
  const r1 = await worker.fetch(
    new Request("http://queues/message", {
      method: "POST",
      headers: { "x-msg-fmt": "json" },
      body: msg1,
    }),
    env,
    makeCtx({ queue: "jobs" }, pending),
  );
  assert.equal(r1.status, 200);
  const m1 = (await r1.json()).metadata.metrics;
  assert.equal(m1.backlogCount, 1);
  assert.equal(m1.backlogBytes, Buffer.byteLength(msg1));
  assert.ok(m1.oldestMessageTimestamp > 0);

  // Send two messages via POST /batch
  const msg2 = "second";
  const msg3 = "third-message";
  const r2 = await worker.fetch(
    new Request("http://queues/batch", {
      method: "POST",
      body: JSON.stringify({
        messages: [
          { contentType: "text", body: encodeB64(msg2) },
          { contentType: "text", body: encodeB64(msg3) },
        ],
      }),
    }),
    env,
    makeCtx({ queue: "jobs" }, pending),
  );
  assert.equal(r2.status, 200);
  const m2 = (await r2.json()).metadata.metrics;
  const expectedBytes = Buffer.byteLength(msg1) + Buffer.byteLength(msg2) + Buffer.byteLength(msg3);
  assert.equal(m2.backlogCount, 3);
  assert.equal(m2.backlogBytes, expectedBytes);
  assert.equal(m2.oldestMessageTimestamp, m1.oldestMessageTimestamp);

  // POST /metrics reflects the same totals
  const r3 = await worker.fetch(new Request("http://queues/metrics", { method: "POST" }), env, makeCtx({ queue: "jobs" }, pending));
  assert.deepEqual(await r3.json(), m2);

  // Release LINGER_MS wait and drain
  releaseAllWaits();
  await flushPending(pending);

  assert.equal(delivered.length, 2);
  assert.deepEqual(
    delivered.map((b) => b.messages.map((m) => decodeB64(m.body))),
    [[msg1, msg2], [msg3]],
  );
  assert.deepEqual(
    delivered.flatMap((b) => b.messages.map((m) => m.attempts)),
    [1, 1, 1],
  );

  // After drain, metrics return all zeros
  const r4 = await worker.fetch(new Request("http://queues/metrics", { method: "POST" }), env, makeCtx({ queue: "jobs" }, pending));
  assert.deepEqual(await r4.json(), { backlogCount: 0, backlogBytes: 0, oldestMessageTimestamp: 0 });
});

// 2. Retries and dead letter queue transfer preserve exact backlogBytes, counts, and timestamps
await withHarness(async ({ worker, releaseAllWaits }) => {
  const seen = [];
  const pending = [];
  const env = {
    CONSUMERS: {
      main: { consumer: "main", maxBatchSize: 10, maxRetries: 2, deadLetterQueue: "dlq", retryDelay: 0 },
    },
    SITE: {
      async fetch(_, { body }) {
        const { queue, messages } = JSON.parse(body);
        seen.push({ queue, messages });
        const calls = {};
        for (const m of messages) {
          const text = decodeB64(m.body);
          if (text === "ok") calls[m.id] = "ack";
          else if (text === "flaky") calls[m.id] = m.attempts >= 2 ? "ack" : "retry";
          else calls[m.id] = "retry";
        }
        return Response.json({ outcome: "ok", calls, all: null });
      },
    },
  };

  await worker.fetch(
    new Request("http://queues/batch", {
      method: "POST",
      body: JSON.stringify({
        messages: [
          { contentType: "text", body: encodeB64("ok") },
          { contentType: "text", body: encodeB64("flaky") },
          { contentType: "text", body: encodeB64("always-fail") },
        ],
      }),
    }),
    env,
    makeCtx({ queue: "main" }, pending),
  );

  releaseAllWaits();
  await flushPending(pending);

  // 3 deliveries total: [ok, flaky, always-fail], [flaky, always-fail], [always-fail]
  assert.equal(seen.length, 3);
  assert.deepEqual(
    seen.map((s) => s.messages.map((m) => [decodeB64(m.body), m.attempts])),
    [
      [["ok", 1], ["flaky", 1], ["always-fail", 1]],
      [["flaky", 2], ["always-fail", 2]],
      [["always-fail", 3]],
    ],
  );

  // Main queue is empty; unconsumed DLQ holds "always-fail" with exact byte count and original timestamp
  const mainMetrics = await (
    await worker.fetch(new Request("http://queues/metrics", { method: "POST" }), env, makeCtx({ queue: "main" }, pending))
  ).json();
  assert.deepEqual(mainMetrics, { backlogCount: 0, backlogBytes: 0, oldestMessageTimestamp: 0 });

  const dlqMetrics = await (
    await worker.fetch(new Request("http://queues/metrics", { method: "POST" }), env, makeCtx({ queue: "dlq" }, pending))
  ).json();
  assert.equal(dlqMetrics.backlogCount, 1);
  assert.equal(dlqMetrics.backlogBytes, Buffer.byteLength("always-fail"));
  assert.equal(dlqMetrics.oldestMessageTimestamp, seen[0].messages[2].timestamp);
});

// 3. Unconsumed queue KEPT (1000) eviction past the 1024 compaction threshold
await withHarness(async ({ worker }) => {
  const pending = [];
  const env = { CONSUMERS: {}, SITE: { async fetch() { throw new Error("should not deliver"); } } };
  const totalSent = 2500;
  const payloads = [];
  const expectedTimestamps = [];
  const origNow = Date.now;
  let clock = 1_700_000_000_000;
  Date.now = () => ++clock;
  try {
    for (let i = 0; i < totalSent; i++) {
      const text = `msg-${i}-${"x".repeat(i % 17)}`;
      payloads.push(text);
      expectedTimestamps.push(clock + 1);
      const res = await worker.fetch(
        new Request("http://queues/message", {
          method: "POST",
          headers: { "x-msg-fmt": "text" },
          body: text,
        }),
        env,
        makeCtx({ queue: "unconsumed" }, pending),
      );
      assert.equal(res.status, 200);
      if (i === 999 || i === 1000 || i === 2024 || i === totalSent - 1) {
        const metrics = (await res.json()).metadata.metrics;
        const keptStart = Math.max(0, i + 1 - 1000);
        const keptSlice = payloads.slice(keptStart, i + 1);
        const expectedBytes = keptSlice.reduce((sum, s) => sum + Buffer.byteLength(s), 0);
        assert.equal(metrics.backlogCount, keptSlice.length);
        assert.equal(metrics.backlogBytes, expectedBytes);
        assert.equal(metrics.oldestMessageTimestamp, expectedTimestamps[keptStart]);
      }
    }
  } finally {
    Date.now = origNow;
  }
});

// 4. Admin POST /put: single LINGER_MS wait when owning drain, and safe resolution when another request owns drain
await withHarness(async ({ worker, waits, releaseNextWait, pendingWaits }) => {
  const pending = [];
  let releaseDelivery;
  const env = {
    CONSUMERS: {
      jobs: { consumer: "jobs", maxBatchSize: 1, maxRetries: 0, deadLetterQueue: null, retryDelay: 0 },
    },
    SITE: {
      async fetch(_, { body }) {
        const { messages } = JSON.parse(body);
        const text = JSON.parse(decodeB64(messages[0].body));
        if (text.hold) {
          await new Promise((r) => {
            releaseDelivery = r;
          });
        }
        return Response.json({ outcome: "ok", calls: {}, all: "ack" });
      },
    },
  };

  // Case A: POST /put owns drain -> only 1 scheduler.wait(20) (LINGER_MS), zero polling waits
  const p1 = worker.fetch(
    new Request("http://queues/put", {
      method: "POST",
      body: JSON.stringify({ consumer: "jobs", body: { id: 1 } }),
    }),
    env,
    makeCtx({ admin: true }, pending),
  );
  // Let request.json() finish so drain() reaches scheduler.wait(LINGER_MS)
  await new Promise((r) => setImmediate(r));
  assert.deepEqual(waits, [20]);
  releaseNextWait();
  const res1 = await p1;
  assert.equal(res1.status, 200);
  const body1 = await res1.json();
  assert.equal(body1.queue, "jobs");
  assert.equal(body1.deliveries, 1);
  assert.equal(body1.end, "done");
  await flushPending(pending);
  assert.deepEqual(waits, [20], "POST /put owning drain must not do any 20ms polling waits");

  // Case B: Another request owns drain -> concurrent POST /put still resolves via Promise.race
  waits.length = 0;
  const pHold = worker.fetch(
    new Request("http://queues/put", {
      method: "POST",
      body: JSON.stringify({ consumer: "jobs", body: { hold: true } }),
    }),
    env,
    makeCtx({ admin: true }, pending),
  );
  await new Promise((r) => setImmediate(r));
  assert.deepEqual(waits, [20]);
  // Release LINGER_MS so pHold is now mid-delivery inside SITE.fetch
  releaseNextWait();
  await new Promise((r) => setImmediate(r));
  assert.equal(typeof releaseDelivery, "function");

  // Second POST /put arrives while draining === true (ownsDrain === false)
  const pSecond = worker.fetch(
    new Request("http://queues/put", {
      method: "POST",
      body: JSON.stringify({ consumer: "jobs", body: { id: 2 } }),
    }),
    env,
    makeCtx({ admin: true }, pending),
  );
  await new Promise((r) => setImmediate(r));
  // It registered a 20ms timer for workerd IoContext safety
  assert.equal(waits.length, 2);
  assert.equal(pendingWaits.length, 1);

  // Finish the first delivery; drain loop delivers the second message and resolves pSecond
  // WITHOUT needing the 20ms timer to fire
  releaseDelivery();
  const [resHold, resSecond] = await Promise.all([pHold, pSecond]);
  assert.equal((await resHold.json()).end, "done");
  assert.equal((await resSecond.json()).end, "done");
  await flushPending(pending);
});

// 4b. Admin POST /put with retries ending in dead letter queue or dropped
await withHarness(async ({ worker, waits, releaseNextWait }) => {
  const pending = [];
  const env = {
    CONSUMERS: {
      withDlq: { consumer: "withDlq", maxBatchSize: 10, maxRetries: 1, deadLetterQueue: "dlq", retryDelay: 0 },
      noDlq: { consumer: "noDlq", maxBatchSize: 10, maxRetries: 1, deadLetterQueue: null, retryDelay: 0 },
    },
    SITE: {
      async fetch() {
        return Response.json({ outcome: "exception" });
      },
    },
  };

  const pDlq = worker.fetch(
    new Request("http://queues/put", {
      method: "POST",
      body: JSON.stringify({ consumer: "withDlq", body: { fail: true } }),
    }),
    env,
    makeCtx({ admin: true }, pending),
  );
  await new Promise((r) => setImmediate(r));
  assert.deepEqual(waits, [20]);
  releaseNextWait();
  const dlqBody = await (await pDlq).json();
  assert.equal(dlqBody.deliveries, 2);
  assert.equal(dlqBody.end, "dead letter queue dlq");
  await flushPending(pending);
  assert.deepEqual(waits, [20]);

  waits.length = 0;
  const pDrop = worker.fetch(
    new Request("http://queues/put", {
      method: "POST",
      body: JSON.stringify({ consumer: "noDlq", body: { fail: true } }),
    }),
    env,
    makeCtx({ admin: true }, pending),
  );
  await new Promise((r) => setImmediate(r));
  assert.deepEqual(waits, [20]);
  releaseNextWait();
  const dropBody = await (await pDrop).json();
  assert.equal(dropBody.deliveries, 2);
  assert.equal(dropBody.end, "dropped");
  await flushPending(pending);
  assert.deepEqual(waits, [20]);
});

// 5. Scaling benchmark: 1,000 and 5,000 messages enqueue + drain with zero polling overhead
async function runScale(count) {
  return withHarness(async ({ worker, waits, releaseAllWaits }) => {
    const pending = [];
    let deliveredCount = 0;
    const env = {
      CONSUMERS: {
        jobs: { consumer: "jobs", maxBatchSize: 10, maxRetries: 0, deadLetterQueue: null, retryDelay: 0 },
      },
      SITE: {
        async fetch(_, { body }) {
          const { messages } = JSON.parse(body);
          deliveredCount += messages.length;
          return Response.json({ outcome: "ok", calls: {}, all: "ack" });
        },
      },
    };
    const payload = JSON.stringify({ n: 1, text: "hello world" });
    const payloadBytes = Buffer.byteLength(payload);
    const t0 = performance.now();
    for (let i = 0; i < count; i++) {
      const res = await worker.fetch(
        new Request("http://queues/message", {
          method: "POST",
          headers: { "x-msg-fmt": "json" },
          body: payload,
        }),
        env,
        makeCtx({ queue: "jobs" }, pending),
      );
      if (i === count - 1) {
        const metrics = (await res.json()).metadata.metrics;
        assert.equal(metrics.backlogCount, count);
        assert.equal(metrics.backlogBytes, count * payloadBytes);
      }
    }
    const tEnq = performance.now();
    releaseAllWaits();
    await flushPending(pending);
    const t1 = performance.now();
    assert.equal(deliveredCount, count);
    const drainWaitCalls = waits.length;
    assert.equal(drainWaitCalls, 1);
    const after = await (
      await worker.fetch(new Request("http://queues/metrics", { method: "POST" }), env, makeCtx({ queue: "jobs" }, pending))
    ).json();
    assert.deepEqual(after, { backlogCount: 0, backlogBytes: 0, oldestMessageTimestamp: 0 });
    return {
      count,
      totalMs: +(t1 - t0).toFixed(2),
      enqueueMs: +(tEnq - t0).toFixed(2),
      drainMs: +(t1 - tEnq).toFixed(2),
      waitCalls: drainWaitCalls,
    };
  });
}

const s1000 = await runScale(1000);
const s5000 = await runScale(5000);
if (process.env.HERMET_QUEUE_BENCH === "1") {
  console.log("queue.js scale:", { s1000, s5000 });
}
