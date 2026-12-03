// What does a browser do with a statically generated page under each Cache-Control value (Issue #58)?
// Nothing here is part of Hermet: a server written by hand answers like Static Assets does (a strong ETag,
// 304 for If-None-Match), and each browser is driven through WebDriver.
//
//   node check.cjs chrome|firefox|safari
//
// TLS_KEY and TLS_CERT (files): serve over HTTPS, with a certificate the browser trusts. Without them: HTTP.
// TUNNEL=1: serve over HTTP and reach the pages through a Cloudflare quick tunnel (HTTPS, a certificate every browser trusts).
// LIVE=https://…: also go Back and Forward on that site as it is served today.
const http = require('http'), https = require('https'), fs = require('fs'), crypto = require('crypto'), { spawn } = require('child_process');
const sleep = ms => new Promise(r => setTimeout(r, ms));

const variants = {
  'today': 'private, no-store',
  'no-cache': 'no-cache',
  'revalidate': 'public, max-age=0, must-revalidate',
  'control': null, // no Cache-Control at all: does this browser, driven like this, use its back-forward cache at all?
};
const version = new Map();   // "variant/run" -> the deploy the pages are at
const log = [];              // every request for a page: { path, kind: '200' | '304' }

function body(page, v) {
  const other = page === 'a' ? 'b' : 'a';
  return `<!doctype html><meta charset="utf-8"><title>${page} v${v}</title>` +
    `<script>window.__shows = []; addEventListener('pageshow', e => __shows.push(e.persisted));</script>` +
    `<p>page ${page}, deploy <span id="v">${v}</span></p><a id="go" href="${other}">to ${other}</a> <input id="t">\n` +
    `<!-- ${'x'.repeat(20000)} -->\n`;
}
function handle(q, s) {
  const m = new URL(q.url, 'http://x').pathname.match(/^\/([\w-]+)\/(\d+)\/([ab])$/);
  if (!m || !(m[1] in variants)) { s.writeHead(404, { 'cache-control': 'no-store' }); return s.end(); }
  const html = body(m[3], version.get(`${m[1]}/${m[2]}`) || 1);
  const etag = `"${crypto.createHash('md5').update(html).digest('hex')}"`;
  const headers = { 'content-type': 'text/html; charset=utf-8', etag, 'x-content-type-options': 'nosniff' };
  if (variants[m[1]]) headers['cache-control'] = variants[m[1]];
  const asked = (q.headers['if-none-match'] || '').replace(/^W\//, '');
  if (asked === etag) { log.push({ path: q.url, kind: '304' }); s.writeHead(304, headers); return s.end(); }
  log.push({ path: q.url, kind: '200' });
  s.writeHead(200, headers); s.end(html);
}

// For trying the steps where no WebDriver fits the browser: Playwright's Chromium, with its back-forward cache left on
async function playwright() {
  const pw = require('playwright');
  const br = await pw.chromium.launch({ ignoreDefaultArgs: ['--disable-back-forward-cache'], args: ['--enable-features=BackForwardCache'] });
  const p = await (await br.newContext({ ignoreHTTPSErrors: true })).newPage();
  const js = (script, ...a) => p.evaluate(`(function(){${script}})()`);
  return {
    label: `chromium ${br.version()} (Playwright)`, js,
    goto: url => p.goto(url), back: () => p.goBack({ waitUntil: 'commit' }).catch(() => {}), forward: () => p.goForward({ waitUntil: 'commit' }).catch(() => {}),
    click: css => p.click(css),
    until: async (script, what) => {
      for (let i = 0; i < 60; i++) { try { if (await js(script)) { await sleep(1200); return; } } catch {} await sleep(250); }
      throw new Error(`waited in vain for ${what}`);
    },
    quit: () => br.close(),
  };
}

async function driver(name) {
  if (name === 'playwright') return playwright();
  const port = 4470;
  const [cmd, args, caps] = {
    safari: ['safaridriver', ['-p', String(port)], { browserName: 'safari' }],
    chrome: [process.env.CHROMEDRIVER || 'chromedriver', [`--port=${port}`], { browserName: 'chrome', 'goog:chromeOptions': { args: (process.env.CHROME_ARGS || '').split(' ').filter(Boolean), ...(process.env.CHROME_BIN ? { binary: process.env.CHROME_BIN } : {}) } }],
    // The certificate's CA is in the system's store; Firefox reads it from there with this setting
    firefox: [process.env.GECKODRIVER || 'geckodriver', ['--port', String(port)], { browserName: 'firefox', 'moz:firefoxOptions': { prefs: { 'security.enterprise_roots.enabled': true }, args: (process.env.FIREFOX_ARGS || '').split(' ').filter(Boolean) } }],
  }[name];
  const d = spawn(cmd, args, { stdio: 'inherit' });
  const call = async (method, path, data) => {
    const r = await fetch(`http://127.0.0.1:${port}${path}`, { method, headers: { 'content-type': 'application/json' }, body: data ? JSON.stringify(data) : undefined });
    const j = await r.json(); if (!r.ok) throw new Error(`${method} ${path}: ${JSON.stringify(j).slice(0, 400)}`); return j.value;
  };
  for (let i = 0; ; i++) { try { await call('GET', '/status'); break; } catch (e) { if (i > 60) throw e; await sleep(250); } }
  const s = await call('POST', '/session', { capabilities: { alwaysMatch: caps } });
  const id = s.sessionId, at = `/session/${id}`;
  const js = (script, ...a) => call('POST', `${at}/execute/sync`, { script, args: a });
  return {
    label: `${s.capabilities.browserName} ${s.capabilities.browserVersion} (${s.capabilities.platformName})`,
    js,
    goto: url => call('POST', `${at}/url`, { url }),
    back: () => call('POST', `${at}/back`, {}),
    forward: () => call('POST', `${at}/forward`, {}),
    click: async css => { const e = await call('POST', `${at}/element`, { using: 'css selector', value: css }); await call('POST', `${at}/element/${Object.values(e)[0]}/click`, {}); },
    // Wait until the page shown is the one expected (by a script that says so), then let it settle
    until: async (script, what) => {
      for (let i = 0; i < 60; i++) { try { if (await js(script)) { await sleep(1200); return; } } catch {} await sleep(250); }
      throw new Error(`waited in vain for ${what}`);
    },
    quit: async () => { try { await call('DELETE', at); } catch {} d.kill(); },
  };
}

// What the page says about how it got here
const READ = `const n = performance.getEntriesByType('navigation')[0];
  return { mark: window.__mark || null, shows: window.__shows || null, v: (document.getElementById('v') || {}).textContent || null,
    typed: (document.getElementById('t') || {}).value || '', nav: n ? n.type : null, transfer: n ? n.transferSize : null, bodySize: n ? n.encodedBodySize : null };`;

async function local(b, base, name, run) {
  const dir = `${base}/${name}/${run}`, key = `${name}/${run}`, rows = [];
  const is = page => `return document.title.startsWith('${page} v') && location.pathname.endsWith('/${page}')`;
  const reqs = page => { const mine = log.filter(l => l.path === `/${name}/${run}/${page}`).map(l => l.kind); log.length = 0; return mine.join('+') || 'no request'; };
  const step = async (what, page) => {
    await b.until(is(page), `${page} (${what})`);
    const r = await b.js(READ);
    rows.push({ what, page, restored: r.mark === page ? 'kept (back-forward cache)' : 'loaded again', shows: JSON.stringify(r.shows), deploy: r.v, typed: r.typed ? 'kept' : '-', request: reqs(page) });
    await b.js(`window.__mark = '${page}'; if (!document.getElementById('t').value) document.getElementById('t').value = 'typed';`);
  };
  await b.goto(`${dir}/a`); await step('first visit', 'a');
  await b.click('#go'); await step('link to b', 'b');
  await b.back(); await step('Back', 'a');
  await b.forward(); await step('Forward', 'b');
  await b.click('#go'); await step('link to a again', 'a');
  version.set(key, 2);                                    // a deploy: both pages change
  await b.back(); await step('Back, after a deploy', 'b');
  await b.click('#go'); await step('link to a, after a deploy', 'a');
  await b.goto(`${dir}/b`); await step('address of b, after a deploy', 'b');
  return rows;
}

async function live(b, site) {
  const rows = [];
  const read = async what => {
    await sleep(2500);
    const r = await b.js(READ + '');
    rows.push({ what, url: await b.js('return location.pathname'), restored: r.mark ? 'kept (back-forward cache)' : 'loaded again', nav: r.nav, transfer: r.transfer, bodySize: r.bodySize });
    await b.js(`window.__mark = 'set'`);
  };
  await b.goto(site + '/'); await read('first visit');
  await b.click('a[href="/guide"]'); await read('link to /guide');
  await b.back(); await read('Back');
  await b.forward(); await read('Forward');
  return rows;
}

(async () => {
  const name = process.argv[2], tls = process.env.TLS_KEY && process.env.TLS_CERT;
  const srv = tls ? https.createServer({ key: fs.readFileSync(process.env.TLS_KEY), cert: fs.readFileSync(process.env.TLS_CERT) }, handle) : http.createServer(handle);
  await new Promise(r => srv.listen(0, '127.0.0.1', r));
  let base = `${tls ? 'https' : 'http'}://localhost:${srv.address().port}`, tunnel = null;
  if (process.env.TUNNEL) {
    tunnel = spawn('cloudflared', ['tunnel', '--no-autoupdate', '--url', `http://127.0.0.1:${srv.address().port}`], { stdio: ['ignore', 'pipe', 'pipe'] });
    let out = ''; tunnel.stdout.on('data', d => out += d); tunnel.stderr.on('data', d => out += d);
    for (let i = 0; i < 120 && !/https:\/\/[a-z0-9-]+\.trycloudflare\.com/.test(out); i++) await sleep(500);
    const m = out.match(/https:\/\/[a-z0-9-]+\.trycloudflare\.com/);
    if (!m) { console.log(out); throw new Error('no tunnel'); }
    base = m[0];
    for (let i = 0; ; i++) { try { const r = await fetch(`${base}/control/0/a`); if (r.ok) { console.log(`through ${base}: ${[...r.headers].filter(([k]) => /cache|etag|encoding|cf-/.test(k)).map(h => h.join(': ')).join(' | ')}`); break; } } catch {} if (i > 60) throw new Error('the tunnel does not answer'); await sleep(1000); }
    log.length = 0;
  }
  const repeat = Number(process.env.REPEAT || 1);
  const b = await driver(name);
  let failed = false;
  try {
    console.log(`\n===== ${b.label}, pages over ${tunnel ? 'HTTPS (a Cloudflare quick tunnel)' : tls ? 'HTTPS' : 'HTTP'}`);
    for (const v of Object.keys(variants)) {
      for (let run = 1; run <= repeat; run++) {
        console.log(`\n--- Cache-Control: ${variants[v] || '(none)'}   [${v}, run ${run}]`);
        try {
          for (const r of await local(b, base, v, run)) console.log(`  ${r.what.padEnd(30)} ${r.page}  ${r.restored.padEnd(26)} pageshow.persisted ${r.shows.padEnd(13)} shows deploy ${r.deploy}  typed text ${r.typed.padEnd(4)}  request: ${r.request}`);
        } catch (e) { failed = true; console.log(`  STOPPED: ${e.message}`); }
      }
    }
    if (process.env.LIVE) {
      for (let run = 1; run <= repeat; run++) {
        console.log(`\n--- ${process.env.LIVE} as it is served today   [run ${run}]`);
        try {
          for (const r of await live(b, process.env.LIVE)) console.log(`  ${r.what.padEnd(16)} ${r.url.padEnd(8)} ${r.restored.padEnd(26)} navigation ${String(r.nav).padEnd(13)} transferSize ${r.transfer}  encodedBodySize ${r.bodySize}`);
        } catch (e) { failed = true; console.log(`  STOPPED: ${e.message}`); }
      }
    }
  } finally { await b.quit(); srv.close(); if (tunnel) tunnel.kill(); }
  process.exit(failed ? 1 : 0);
})();
