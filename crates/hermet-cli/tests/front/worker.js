export default { async fetch(request) { const u = new URL(request.url); return new Response(`WORKER ${request.method} ${u.pathname}${u.search}`, { headers: { "x-from": "worker" } }); } };
