// hermet dev: the hermet CLI's own door to the local D1 stand-ins, on a port of its own (127.0.0.1 only). Every request
// must carry the token the CLI made for this run: a page open in a browser can send a request to a local port, but it
// cannot know the token, and a request with this header is not one a page can send without being asked first (CORS).
// POST /d1/<BINDING>/query | /d1/<BINDING>/apply | /ready (tells the front that requests may now reach the site)
// POST /closing (tells the front to close the connections that stay open: a new build takes this workerd's place)
// POST /whoami: answers "hermet dev\n" (how the CLI tells this door from another program on the same port)
// POST /cron (body: a cron expression, or empty): runs the site's scheduled job once, as that cron trigger would
// POST /queue (body: { consumer, body }): puts one JSON message into the queue of that consumer, and answers when the
//   message is finished (done, moved to the dead letter queue, or dropped): { queue, id, deliveries, end }
// POST /email?from=…&to=… (the message's bytes): hands one incoming email to the site's handler, and answers what became
//   of it (HermetDevEmail in entry.js)
// POST /d1/<BINDING>/file (SQL text): every statement of it, or none
// GET, PUT, DELETE /r2/<BINDING>/object?key=… and GET /r2/<BINDING>/list?prefix=…: passed to the R2 stand-in's own way in
// GET, PUT, DELETE /kv/<BINDING>/<key> and GET /kv/<BINDING>/ (list): passed to the KV stand-in as the binding would send them
export default {
  async fetch(request, env) {
    if (request.headers.get("x-hermet-dev-token") !== env.TOKEN) return new Response("forbidden\n", { status: 403 });
    const url = new URL(request.url);
    if (request.method === "POST" && (url.pathname === "/ready" || url.pathname === "/closing")) {
      return env.FRONT.fetch("http://front/__hermet_dev" + url.pathname, { method: "POST", headers: { "x-hermet-dev-token": env.TOKEN } });
    }
    if (request.method === "POST" && url.pathname === "/whoami") return new Response("hermet dev\n");
    if (request.method === "POST" && url.pathname === "/cron") {
      const crons = env.CRONS;
      const asked = (await request.text()).trim();
      const refuse = (why) => new Response(why + "\n", { status: 400 });
      if (crons.length === 0) return refuse("this mode has no cron triggers (Worker::triggers in cloudflare.rs)");
      if (asked && !crons.includes(asked)) return refuse(`${JSON.stringify(asked)} is not a cron trigger of this mode (${crons.map((c) => JSON.stringify(c)).join(", ")})`);
      if (!asked && crons.length > 1) return refuse(`this mode has ${crons.length} cron triggers (${crons.map((c) => JSON.stringify(c)).join(", ")}): name one with --cron`);
      const cron = asked || crons[0];
      return env.CRON.fetch("http://site/cron", { method: "POST", body: JSON.stringify({ cron }) });
    }
    if (request.method === "POST" && url.pathname === "/queue") {
      const consumers = env.CONSUMERS;
      const asked = await request.json();
      const refuse = (why) => new Response(why + "\n", { status: 400 });
      if (consumers.length === 0) return refuse("this mode receives from no queue (triggers::queue in cloudflare.rs)");
      if (!consumers.includes(asked.consumer)) return refuse(`${JSON.stringify(asked.consumer)} is not a consumer of this mode (${consumers.join(", ")})`);
      return env.QUEUES.fetch("http://queues/put", { method: "POST", body: JSON.stringify(asked) });
    }
    if (request.method === "POST" && url.pathname === "/email") {
      return env.INCOMING.fetch("http://site/email" + url.search, { method: "POST", body: await request.arrayBuffer() });
    }
    const kv = /^\/kv\/([A-Za-z0-9_]+)(\/.*)$/.exec(url.pathname);
    if (kv) {
        const namespace = env["KV_" + kv[1]];
        if (!namespace) return new Response("not found\n", { status: 404 });
        const body = request.method === "PUT" ? await request.arrayBuffer() : undefined;
        const answer = await namespace.fetch("http://kv" + kv[2] + url.search, { method: request.method, body });
        if (request.method !== "GET" || kv[2] !== "/" || !answer.ok) return answer;
        // A list carries each metadata as JSON text (what the binding wants): show it as the value it is
        const list = await answer.json();
        return Response.json({ ...list, keys: list.keys.map((k) => (k.metadata === undefined ? k : { ...k, metadata: JSON.parse(k.metadata) })) });
    }
    const r2 = /^\/r2\/([A-Za-z0-9_]+)\/(object|list)$/.exec(url.pathname);
    if (r2) {
      const bucket = env["R2_" + r2[1]];
      if (!bucket) return new Response("not found\n", { status: 404 });
      const body = request.method === "PUT" ? await request.arrayBuffer() : undefined;
      const type = request.headers.get("x-object-content-type");
      return bucket.fetch("http://r2/__hermet_dev/" + r2[2] + url.search, { method: request.method, body, headers: type ? { "content-type": type } : {} });
    }
    const m = /^\/d1\/([A-Za-z0-9_]+)(\/query|\/apply|\/file)$/.exec(new URL(request.url).pathname);
    const database = m && env["D1_" + m[1]];
    if (!database || request.method !== "POST") return new Response("not found\n", { status: 404 });
    return database.fetch("http://d1" + m[2], { method: "POST", body: await request.text() });
  },
};
