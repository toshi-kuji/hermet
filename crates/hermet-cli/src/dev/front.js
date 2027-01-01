// hermet dev: what Cloudflare does before a request reaches the Worker (Static Assets, with the default settings:
// html_handling auto-trailing-slash, not_found_handling none). Public files (the build's .hermet/public) are answered
// here; everything else goes to the site's Worker. Written to follow the asset worker of the Wrangler version Hermet
// is tested with (workers-shared/asset-worker), and compared with wrangler dev on the same files.
// FILES: { "<file path, decoded>": { "type": "<Content-Type>" | null } }
// HEADERS: the rules of _headers, [{ "pattern": "<path with * or :name>", "actions": [[name, value | null], ...] }]
// REDIRECTS: the text of _redirects ("" without one)
// BASE_PATH: the base path of the site ("/blog"), only for a site that has one. The site and its files are under it, as
// behind the route "<host>/blog/*" on Cloudflare. FILES has the files without it, and _headers and _redirects are written
// with it. /blog alone goes to /blog/ with its query, which is what the Redirect Rule or the site that is there does in
// production, and any other path is a 404 that says where the site is.
//
// In order: _redirects, then the file for the URL (a page's index.html answers its folder's URL; other spellings of
// the same page get a 307 to it), then the Worker. _headers rules are added to every answer given here.
// What is not here: ETag and If-None-Match (a file is always sent in full), and Cloudflare's own handling in
// production, which is what decides there.
//
// Nothing is answered until the hermet CLI says the site is ready (POST /__hermet_dev/ready with the run's token, sent
// through the admin door once the migration files are applied): a request that arrived while the tables were being
// made would get a page of a half-made database, and the Shared Renderer's cache stand-in would keep that page.
let ready = false;

// Only requests for this machine's own names are answered (HOSTS adds the names given with --allow-host). hermet dev
// listens on 127.0.0.1, which limits who can connect and not the name a request is for: a page on another site whose
// host name is made to resolve to 127.0.0.1 would reach the local site under its own name, and for the browser its
// requests would be same-origin. The name is the one in the request's URL (the Host header), without the port.
const LOCAL_HOSTS = ["localhost", "127.0.0.1", "[::1]"];
const hostAllowed = (hostname, env) => LOCAL_HOSTS.includes(hostname) || env.HOSTS.includes(hostname);

// _redirects (the file among the public files; its text is the binding REDIRECTS). Read and applied by the rules of the
// Wrangler version Hermet is tested with (workers-shared: parseRedirects, and the asset worker's handleRedirects):
// - a line is `<from> <to> [status]`; # starts a comment; status is 200, 301, 302 (default), 303, 307 or 308
// - <from> is a path (not a URL with a host); with * (once, :splat in <to>) or :name it is a dynamic rule. Rules before
//   the first dynamic rule that have neither are static rules (looked up by the exact path, before the dynamic ones)
// - at most 2000 static and 100 dynamic rules, 2000 characters a line; a line that breaks a rule is left out and reported
// - a rule is applied before public files and before the site, for every method; 200 serves another public file's
//   content under this URL (a 404 when there is no such file)
// What is not here: Cloudflare's own reading of the file in production, which is what decides there.
// Kept as that Wrangler does it, odd as some of it is (each is a case of tests/front, with Wrangler's own answer):
// a rule whose pattern cannot be made (two *, or :id next to :id2) matches nothing; a line refused for its 200 status
// still takes its path, so a later rule for the same path is a second rule; https://host?query gets a / at its end.
// Unlike Wrangler, a rule that matches nothing for its pattern is listed at start instead of passed over in silence.
const pathOf = (path, search, hash) => {
  if (!path.startsWith("/")) path = "/" + path;
  const url = new URL("//" + path, "relative://");
  return url.pathname + (search ? url.search : "") + (hash ? url.hash : "");
};
const HOST_URL = /^https:\/\/+(?<host>[^/]+)\/?(?<path>.*)/;
const hasHost = (token) => Boolean(HOST_URL.exec(token)?.groups?.host);

function parseRedirects(text) {
  const lines = text.split("\n");
  const rules = [];
  const invalid = [];
  const seen = new Set();
  let statics = 0;
  let dynamics = 0;
  let mayBeStatic = true;
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i].trim();
    const at = `line ${i + 1}`;
    if (line.length === 0 || line.startsWith("#")) continue;
    if (line.length > 2000) {
      invalid.push(`${at}: longer than 2000 characters`);
      continue;
    }
    const tokens = line.replace(/\s+#.*$/, "").split(/\s+/);
    if (tokens.length < 2 || tokens.length > 3) {
      invalid.push(`${at}: expected <from> <to> [status], got ${tokens.length} parts`);
      continue;
    }
    const [fromText, toText, statusText = "302"] = tokens;
    if (hasHost(fromText)) {
      invalid.push(`${at}: <from> must be a path, not a URL with a host (${fromText})`);
      continue;
    }
    let from;
    try {
      from = pathOf(fromText, false, false);
    } catch {
      invalid.push(`${at}: cannot read <from> (${fromText})`);
      continue;
    }
    if (mayBeStatic && !/\*/.test(from) && !/:[A-Za-z]\w*/.test(from)) {
      statics += 1;
      if (statics > 2000) {
        invalid.push(`${at}: more than 2000 static rules`);
        continue;
      }
    } else {
      dynamics += 1;
      mayBeStatic = false;
      if (dynamics > 100) {
        invalid.push(`${at}: more than 100 dynamic rules; this line and the ${lines.length - i - 1} after it are left out`);
        break;
      }
    }
    let to;
    const host = HOST_URL.exec(toText);
    try {
      if (host?.groups?.host) to = `https://${host.groups.host}${pathOf(host.groups.path, true, true)}`;
      else if (toText.startsWith("/")) to = pathOf(toText, true, true);
    } catch {}
    if (to === undefined) {
      invalid.push(`${at}: <to> must be a path or an https:// URL (${toText})`);
      continue;
    }
    const status = Number(statusText);
    if (![200, 301, 302, 303, 307, 308].includes(status)) {
      invalid.push(`${at}: the status must be 200, 301, 302, 303, 307 or 308 (${statusText})`);
      continue;
    }
    if (!hasHost(to) && (from.endsWith("/*") || from.endsWith("/")) && /\/index(.html)?$/.test(to)) {
      invalid.push(`${at}: the rule would redirect to itself for ever (to /index or /index.html)`);
      continue;
    }
    if (seen.has(from)) {
      invalid.push(`${at}: a second rule for ${from}`);
      continue;
    }
    seen.add(from);
    if (status === 200 && hasHost(to)) {
      invalid.push(`${at}: a 200 rule can only name a path (${to})`);
      continue;
    }
    rules.push({ from, to, status });
  }
  const staticRules = new Map();
  const dynamicRules = [];
  const unusable = [];
  let stillStatic = true;
  for (const rule of rules) {
    if (stillStatic && !/\*/.test(rule.from) && !/:[A-Za-z]\w*/.test(rule.from)) {
      staticRules.set(rule.from, rule);
      continue;
    }
    if (/\*/.test(rule.from) || /:[A-Za-z]\w*/.test(rule.from)) stillStatic = false;
    try {
      dynamicRules.push({ pattern: ruleRegExp(rule.from), to: rule.to, status: rule.status });
    } catch {
      unusable.push(`${rule.from}: the pattern cannot be used (more than one *, or a :name that begins another :name), so the rule matches nothing`);
    }
  }
  return { staticRules, dynamicRules, count: rules.length - unusable.length, invalid: invalid.concat(unusable) };
}

// The rule for a path, with the placeholders of a dynamic rule filled in
function redirectFor(rules, pathname) {
  const fixed = rules.staticRules.get(pathname);
  if (fixed) return fixed;
  for (const rule of rules.dynamicRules) {
    const found = rule.pattern.exec(pathname);
    if (!found) continue;
    const external = /^(?:\w+:\/\/|\/\/[^/\\\s?#])/.test(rule.to.trim());
    let to = rule.to;
    for (const [name, value] of Object.entries(found.groups || {})) to = to.replaceAll(":" + name, value);
    to = to.trim();
    if (!external) {
      const cut = to.search(/[?#]/);
      to = (cut === -1 ? to : to.slice(0, cut)).replace(/[/\\]+/g, "/") + (cut === -1 ? "" : to.slice(cut));
    }
    return { to, status: rule.status };
  }
  return undefined;
}

let redirects;

const decodePath = (pathname) => pathname.split("/").map((part) => { try { return decodeURIComponent(part); } catch { return part; } }).join("/").replace(/\/+/g, "/");
const encodePath = (pathname) => pathname.split("/").map((part) => { try { return encodeURIComponent(part); } catch { return part; } }).join("/");

// Which file answers a (decoded) path, or where the path's page really is: { file } | { redirect } | null.
// html_handling auto-trailing-slash: /a/index.html answers /a/, /a.html answers /a, and the other spellings redirect.
function intentFor(files, pathname, skipRedirects = false) {
  const exists = (path) => Object.hasOwn(files, path);
  // A redirect to `destination` only when nothing is at `destination` itself and it would be answered by `file`
  const redirect = (file, destination) => {
    if (skipRedirects || exists(destination)) return null;
    const there = intentFor(files, destination, true);
    return there?.file !== undefined && there.file === file && exists(file) ? { redirect: destination } : null;
  };
  const exact = exists(pathname);
  let found = null;
  if (pathname.endsWith("/index")) {
    if (exact) return { file: pathname };
    if ((found = redirect(`${pathname}.html`, pathname.slice(0, -5)))) return found;
    if ((found = redirect(`${pathname.slice(0, -6)}.html`, pathname.slice(0, -6)))) return found;
  } else if (pathname.endsWith("/index.html")) {
    if ((found = redirect(pathname, pathname.slice(0, -10)))) return found;
    if ((found = redirect(`${pathname.slice(0, -11)}.html`, pathname.slice(0, -11)))) return found;
  } else if (pathname.endsWith("/")) {
    if (exists(`${pathname}index.html`)) return { file: `${pathname}index.html` };
    if ((found = redirect(`${pathname.slice(0, -1)}.html`, pathname.slice(0, -1)))) return found;
  } else if (pathname.endsWith(".html")) {
    if ((found = redirect(pathname, pathname.slice(0, -5)))) return found;
    if ((found = redirect(`${pathname.slice(0, -5)}/index.html`, `${pathname.slice(0, -5)}/`))) return found;
  }
  if (exact) return { file: pathname };
  if (exists(`${pathname}.html`)) return { file: `${pathname}.html` };
  return redirect(`${pathname}/index.html`, `${pathname}/`);
}

// The pattern of a _headers or _redirects rule as a regular expression: * is any run (splat), :name one path segment
function ruleRegExp(rule) {
  let pattern = rule.split("*").map((part) => part.replace(/[-/\\^$*+?.()|[\]{}]/g, "\\$&")).join("(?<splat>.*)");
  for (const m of pattern.matchAll(/:([A-Za-z]\w*)/g)) pattern = pattern.split(m[0]).join(`(?<${m[1]}>[^/]+)`);
  return new RegExp("^" + pattern + "$");
}

let headerRules;
const headerRulesOf = (env) => env.HEADERS.flatMap((rule) => { try { return [{ pattern: ruleRegExp(rule.pattern), actions: rule.actions }]; } catch { return []; } });
// The _headers patterns that cannot be made into a rule (they match nothing, as in Wrangler)
const unusableHeaders = (env) => env.HEADERS.flatMap((rule) => { try { ruleRegExp(rule.pattern); return []; } catch { return [`${rule.pattern}: the pattern cannot be used (more than one *, or a :name that begins another :name), so the rule matches nothing`]; } });
// Adds what _headers says for the request's path: every matching rule in file order. The first value a file's rules
// give a header replaces what the answer had; later values are added to it; a removal drops the header.
function withHeaders(env, url, response) {
  headerRules ??= headerRulesOf(env);
  const headers = new Headers(response.headers);
  const set = new Set();
  for (const rule of headerRules) {
    const found = rule.pattern.exec(url.pathname);
    if (!found) continue;
    for (const [name, value] of rule.actions) if (value === null) headers.delete(name);
    for (const [name, raw] of rule.actions) {
      if (raw === null) continue;
      let value = raw;
      for (const [key, part] of Object.entries(found.groups || {})) value = value.replaceAll(":" + key, part);
      if (set.has(name.toLowerCase())) headers.append(name, value);
      else {
        headers.set(name, value);
        set.add(name.toLowerCase());
      }
    }
  }
  return new Response(response.body, { status: response.status, headers });
}

// The applications of Cloudflare Access the site names ([{ team, aud }, …]), asked of its Worker once, at the ready call.
let accessApps = [];

// The request as the site's Worker gets it. A token of Cloudflare Access is never the browser's to send: it is taken off,
// so the site has no one from Access until hermet dev is started with --access-email. Then the stand-in (access.js) signs
// one, for every application of the team named first in the manifest (a token has one team).
async function toSite(request, env) {
  const passed = new Request(request, { redirect: "manual" });
  passed.headers.delete("cf-access-jwt-assertion");
  if (env.ACCESS && accessApps.length > 0) {
    const team = accessApps[0].team;
    const auds = accessApps.filter((app) => app.team === team).map((app) => app.aud);
    const token = await env.ACCESS.fetch("http://access/", { method: "POST", body: JSON.stringify({ team, auds }) });
    passed.headers.set("cf-access-jwt-assertion", await token.text());
  }
  return passed;
}

// While hermet dev watches the site's files (the binding WATCH), a new build takes the place of this workerd. Two things
// are for that, and neither is there without WATCH:
// - The open page shows the new build by itself. Each page a browser opens gets a script that opens a WebSocket to
//   EVENTS, where this run says its name, and loads the page again when the name is not the one the page was made by.
//   Not Server-Sent Events: a browser opens six HTTP/1.1 connections to a host at most, for all its windows together,
//   and one that stays open takes its place from the site's own requests. WebSockets are not among the six. The page's Content-Security-Policy is given the hash of that script; nothing else of it changes
// - The connections that stay open are closed when the hermet CLI says so (POST /__hermet_dev/closing with the run's
//   token), before it tells workerd to stop: those of EVENTS, and the site's WebSockets. workerd waits for every
//   connection when it stops, so one that no one ends would hold the next build back until workerd is killed. A request
//   that is being answered is not touched: workerd finishes it
const EVENTS = "/__hermet_dev/events";
let closing = false;
// A connection is looked after by the request that opened it, and workerd lets no other request end it: each one looks
// whether it has to
const CLOSING_LOOK_MS = 20;

// The name of this run, and the script with it. A page listens only while it is visible, and one that becomes visible again
// asks at once. When the connection ends (workerd is being replaced, or hermet dev has stopped) the script asks for the name
// with fetch, less and less often, and opens the next WebSocket once there is an answer: a browser makes a page wait longer
// and longer after WebSockets that could not be opened
let reload;
async function reloadScript() {
  if (!reload) {
    const run = crypto.randomUUID();
    const script = `(()=>{const at="${EVENTS}",seen=(run)=>run==="${run}"||location.reload();let socket,timer,wait;const shown=()=>document.visibilityState==="visible";const again=()=>{timer=setTimeout(ask,wait);wait=Math.min(wait*1.5,2000)};const ask=()=>{if(shown())fetch(at,{cache:"no-store"}).then((r)=>r.status===200?r.text():Promise.reject()).then((run)=>{if(seen(run)===true)listen()},again)};const listen=()=>{clearTimeout(timer);if(socket){socket.onclose=null;socket.close();socket=null}if(!shown())return;socket=new WebSocket(location.origin.replace(/^http/,"ws")+at);socket.onmessage=(e)=>{wait=20;seen(e.data)};socket.onclose=again};const start=()=>{wait=20;listen()};document.addEventListener("visibilitychange",start);start()})()`;
    const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(script)));
    reload = { run, script, source: `'sha256-${btoa(String.fromCharCode(...hash))}'` };
  }
  return reload;
}

// A Content-Security-Policy that also allows the reload script and its connection. A list of policies (the header given
// twice) is separated by commas, and each has to allow them
function allowReload(header, source) {
  return header.split(",").map((policy) => {
    const directives = policy.split(";").map((d) => d.trim().split(/\s+/)).filter(([name]) => name);
    const allow = (names, value, covered) => {
      const at = names.map((name) => directives.find((d) => d[0].toLowerCase() === name)).find(Boolean);
      // No directive for it: everything is allowed
      if (!at || at.slice(1).some(covered)) return;
      const sources = at.slice(1).filter((v) => v.toLowerCase() !== "'none'").concat(value);
      if (at[0].toLowerCase() === "default-src") directives.push([names[0] === "script-src-elem" ? "script-src" : names[0], ...sources]);
      else at.splice(1, at.length, ...sources);
    };
    // 'unsafe-inline' allows the script only while the list has no hash and no nonce
    const inline = (v, _, all) => v.toLowerCase() === "'unsafe-inline'" && !all.some((other) => /^'(sha\d+|nonce)-/i.test(other));
    allow(["script-src-elem", "script-src", "default-src"], source, inline);
    allow(["connect-src", "default-src"], "'self'", (v) => v === "'self'" || v === "*");
    return directives.map((d) => d.join(" ")).join("; ");
  }).join(", ");
}

// Only a page the browser opens as a document (in a tab, by a link, a reload or a GET form). Not the answer to a form
// sent with POST, which a reload would send again, and not HTML that a script asks for (a Server Island)
const opensPage = (request) => request.method === "GET" && (request.headers.has("sec-fetch-dest") ? request.headers.get("sec-fetch-dest") === "document" : (request.headers.get("accept") ?? "").includes("text/html"));

async function withReload(request, response) {
  const html = /^text\/html\b/i.test(response.headers.get("content-type") ?? "");
  if (!html || !response.body || !opensPage(request) || response.headers.has("content-disposition")) return response;
  const { script, source } = await reloadScript();
  const page = new Response(response.body, response);
  // These are of the page without the script
  for (const name of ["content-length", "etag", "last-modified"]) page.headers.delete(name);
  const policy = page.headers.get("content-security-policy");
  if (policy) page.headers.set("content-security-policy", allowReload(policy, source));
  return new HTMLRewriter().onDocument({ end(end) { end.append(`<script>${script}</script>`, { html: true }); } }).transform(page);
}

// EVENTS: the name of this run, to a WebSocket (once the run is ready: a page that loads again before would get one that
// says so) or to a plain request
async function events(request) {
  const { run } = await reloadScript();
  const headers = { "content-type": "text/plain; charset=utf-8", "cache-control": "no-store" };
  if (request.headers.get("upgrade")?.toLowerCase() !== "websocket") {
    // 204, not 503: a browser writes an answer with an error status into the console
    return ready && !closing ? new Response(run, { headers }) : new Response(null, { status: 204 });
  }
  const [browser, here] = Object.values(new WebSocketPair());
  here.accept();
  let said = false;
  const look = () => {
    if (closing) {
      clearInterval(timer);
      here.close(1012, SERVES_NEW);
    } else if (ready && !said) {
      said = true;
      here.send(run);
    }
  };
  const timer = setInterval(look, CLOSING_LOOK_MS);
  here.addEventListener("close", () => { clearInterval(timer); try { here.close(); } catch {} });
  here.addEventListener("error", () => clearInterval(timer));
  look();
  return new Response(null, { status: 101, webSocket: browser });
}

// What a WebSocket closed for a new build is told. 1012 is the code for a service that restarts
const SERVES_NEW = "hermet dev serves a new build";

// The site's answer to a WebSocket handshake, with the messages passed on here, so that the connection can be closed
function passedOn(response) {
  const [browser, here] = Object.values(new WebSocketPair());
  const site = response.webSocket;
  let timer;
  const close = (socket, code, reason) => {
    try {
      // 1005 and 1006 are what a socket says when there was no code; they are never sent
      if (code === 1005) socket.close();
      else socket.close(code === 1006 ? 1011 : code, reason);
    } catch {}
  };
  const pass = (from, to) => {
    from.addEventListener("message", (e) => { try { to.send(e.data); } catch {} });
    from.addEventListener("close", (e) => { clearInterval(timer); close(to, e.code, e.reason); close(from, e.code, e.reason); });
    from.addEventListener("error", () => { clearInterval(timer); close(to, 1011); });
  };
  pass(site, here);
  pass(here, site);
  site.accept();
  here.accept();
  timer = setInterval(() => {
    if (!closing) return;
    clearInterval(timer);
    close(here, 1012, SERVES_NEW);
    close(site, 1012, SERVES_NEW);
  }, CLOSING_LOOK_MS);
  return new Response(null, { status: 101, webSocket: browser, headers: response.headers });
}

export default {
  async fetch(request, env) {
    if (!env.WATCH) return answer(request, env);
    const url = new URL(request.url);
    if (request.method === "POST" && url.pathname === "/__hermet_dev/closing" && request.headers.get("x-hermet-dev-token") === env.TOKEN) {
      closing = true;
      return new Response("ok\n");
    }
    if (request.method === "GET" && url.pathname === EVENTS && hostAllowed(url.hostname, env)) return events(request);
    const response = await answer(request, env);
    return response.webSocket ? passedOn(response) : withReload(request, response);
  },
};

async function answer(request, env) {
  const url = new URL(request.url);
  if (request.method === "POST" && url.pathname === "/__hermet_dev/ready" && request.headers.get("x-hermet-dev-token") === env.TOKEN) {
    accessApps = await (await env.SITE_ACCESS.fetch("http://site/")).json();
    ready = true;
    redirects ??= parseRedirects(env.REDIRECTS);
    return Response.json({ redirects: { rules: redirects.count, invalid: redirects.invalid }, headers: { invalid: unusableHeaders(env) }, access: accessApps });
  }
  // After the ready call (which carries the run's token and comes through the admin door, not by a host name) and
  // before anything of the site or its files is reached
  if (!hostAllowed(url.hostname, env)) {
    return new Response(`hermet dev answers requests for localhost, 127.0.0.1 and [::1] only, and this one is for ${url.hostname}.\nTo open the local site under that name, start it with: hermet dev --allow-host ${url.hostname}\n`, { status: 403, headers: { "content-type": "text/plain; charset=utf-8", "cache-control": "no-store" } });
  }
  if (!ready) {
    return new Response("hermet dev is starting (the local database is being set up). Try again in a moment.\n", { status: 503, headers: { "retry-after": "1", "cache-control": "no-store" } });
  }
  const base = env.BASE_PATH ?? "";
  if (base && url.pathname === base) return new Response(null, { status: 307, headers: { location: `${base}/${url.search}` } });
  if (base && !url.pathname.startsWith(`${base}/`)) {
    return new Response(`This site is under ${base}/ (base_path in cloudflare.rs), and ${url.pathname} is not. In production the site at the root of the host answers it.\nOpen ${url.origin}${base}/\n`, { status: 404, headers: { "content-type": "text/plain; charset=utf-8", "cache-control": "no-store" } });
  }
  return publicFile(request, env, url, async () => env.SITE.fetch(await toSite(request, env)));
}

// What Static Assets answers for a URL: _redirects, then the file, and what `missing` gives for a URL with neither
async function publicFile(request, env, url, missing) {
  redirects ??= parseRedirects(env.REDIRECTS);
  const base = env.BASE_PATH ?? "";
  let pathname = url.pathname;
  let proxied = false;
  const rule = redirectFor(redirects, pathname);
  if (rule && rule.status === 200) {
    pathname = new URL(rule.to, request.url).pathname;
    proxied = true;
  } else if (rule) {
    const to = new URL(rule.to, request.url);
    const location = to.origin === url.origin ? `${to.pathname}${to.search || url.search}${to.hash}` : `${to.href.slice(0, to.href.length - (to.search.length + to.hash.length))}${to.search || url.search}${to.hash}`;
    return withHeaders(env, url, new Response(null, { status: rule.status, headers: { location } }));
  }
  if (base && !pathname.startsWith(`${base}/`)) return withHeaders(env, url, new Response(null, { status: 404 }));
  const decoded = decodePath(pathname.slice(base.length));
  const intent = intentFor(env.FILES, decoded);
  if (!intent) {
    // A 200 rule that names no file is a 404 here; anything else is the site's
    if (proxied) return withHeaders(env, url, new Response(null, { status: 404 }));
    return missing();
  }
  if (request.method !== "GET" && request.method !== "HEAD") return withHeaders(env, url, new Response(null, { status: 405 }));
  const destination = base + encodePath(intent.redirect ?? decoded);
  if ((destination !== pathname && intent.file !== undefined) || intent.redirect !== undefined) {
    return withHeaders(env, url, new Response(null, { status: 307, headers: { location: destination + url.search } }));
  }
  const found = await env.PUBLIC.fetch("http://public" + encodePath(intent.file), { method: request.method });
  if (!found.ok) return withHeaders(env, url, new Response(null, { status: 500 }));
  const headers = new Headers();
  const type = env.FILES[intent.file].type;
  if (type) headers.set("content-type", type);
  const length = found.headers.get("content-length");
  if (length) headers.set("content-length", length);
  if (!request.headers.has("authorization") && !request.headers.has("range")) headers.set("cache-control", "public, max-age=0, must-revalidate");
  return withHeaders(env, url, new Response(request.method === "HEAD" ? null : found.body, { headers }));
}

// The binding of the public files (bindings::assets()): the site's Worker asks by the public URL, with the base path. What
// has no file is a 404, and does not go back to the Worker.
export const Assets = {
  fetch: (request, env) => publicFile(request, env, new URL(request.url), async () => new Response(null, { status: 404 })),
};
