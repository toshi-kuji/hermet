// The Trusted Types policy of a site with a Service Worker (`trusted-types hermet-sw`) is Hermet's from the moment the
// page's head is parsed: no script of the site can create a policy of that name first and decide what it lets through.
//
// The registration script (src/service_worker/register.js) is served in a page with the policy a Hermet page has, with
// a module script after it, as a Client Island's is. A module runs before `load`, which is when the Service Worker is
// registered. The module tries to create a policy named hermet-sw:
//   - it must be refused (the name is taken), in a page with navigator.serviceWorker and in one without it;
//   - Hermet's own policy passes /sw.js and nothing else, and the registration made at load succeeds: the Service
//     Worker becomes active, with /sw.js as its script and / as its scope, and the page reports no error or warning
//     (the script's own .catch writes a warning when register() is refused).
// Before 2026-12-06 the policy was created inside the load listener, and only with navigator.serviceWorker: the module
// got the name, and Hermet's createPolicy then threw.
//
// Usage: node crates/hermet-build/tests/sw_policy_browser.mjs   (Playwright's Chromium; NODE_PATH names where it is)
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { chromium } from "../../../scripts/playwright.mjs";

const script = fs.readFileSync(path.join(import.meta.dirname, "../src/service_worker/register.js"), "utf8").trim().replace("__HERMET_SW_SCOPE__", '"/"');
// What the module does stands for a script written so that the build's search for the API's names does not see them
const MODULE = `
  const tt = window["trusted" + "Types"];
  try { tt.createPolicy("hermet-sw", { createHTML: (s) => s }); window.taken = "created"; }
  catch (e) { window.taken = "refused"; }
`;
const page = (extra) => `<!doctype html><html><head><meta charset="utf-8"><title>t</title>${extra}<script>${script}</script><script type="module">${MODULE}</script></head><body><p>x</p></body></html>`;
// A page without navigator.serviceWorker: the property is taken away before Hermet's script is evaluated
const WITHOUT = `<script>delete Navigator.prototype.serviceWorker</script>`;
const CSP = "default-src 'none'; script-src 'unsafe-inline'; require-trusted-types-for 'script'; trusted-types hermet-sw; worker-src 'self'";

const registered = [];
const server = http.createServer((req, res) => {
  if (req.url === "/sw.js") {
    registered.push(req.headers["service-worker"] || "fetched");
    res.writeHead(200, { "content-type": "text/javascript", "cache-control": "no-cache" });
    return res.end("// empty");
  }
  res.writeHead(200, { "content-type": "text/html; charset=utf-8", "content-security-policy": CSP });
  res.end(page(req.url.startsWith("/without") ? WITHOUT : ""));
});

server.listen(0, "127.0.0.1", async () => {
  const base = `http://127.0.0.1:${server.address().port}`;
  const browser = await chromium.launch();
  const results = [];
  const check = (name, ok, detail) => { results.push(ok); console.log(`${ok ? "OK  " : "NG  "} ${name}${ok ? "" : "  " + JSON.stringify(detail)}`); };
  try {
    {
      const p = await (await browser.newContext()).newPage();
      const said = [];
      p.on("pageerror", (e) => said.push("pageerror: " + e.message));
      p.on("console", (m) => { if (m.type() === "warning" || m.type() === "error") said.push(m.type() + ": " + m.text()); });
      await p.goto(base + "/with", { waitUntil: "load" });
      const taken = await p.evaluate(() => window.taken);
      check("a module of the site cannot create the policy hermet-sw: the name is Hermet's before it runs", taken === "refused", { taken });
      const html = await p.evaluate(() => { try { document.body.innerHTML = "<b>y</b>"; return "assigned"; } catch { return "refused"; } });
      check("a string is still refused by innerHTML", html === "refused", { html });
      // A request for /sw.js alone would only show that the browser began: the registration is done when the Service
      // Worker is active. In a fresh context nothing was registered before, so the active one is this page's
      const reg = await p.evaluate(() => Promise.race([
        navigator.serviceWorker.ready.then((r) => ({ script: new URL(r.active.scriptURL).pathname, scope: new URL(r.scope).pathname })),
        new Promise((done) => setTimeout(() => done({ timeout: true }), 10000)),
      ]));
      check("the Service Worker is registered at load, through Hermet's policy: active, /sw.js, scope /", reg.script === "/sw.js" && reg.scope === "/" && registered.length > 0, { reg, registered });
      // No exception left uncaught, and no warning from the script's .catch. The two refusals this test asks for (the
      // module's createPolicy and the innerHTML above) are caught in the page; Chromium reports each as a console
      // error of the policy all the same, and those are expected
      const failed = said.filter((line) => line.startsWith("pageerror") || line.includes("Service Worker registration failed"));
      const refusals = said.filter((line) => !failed.includes(line));
      check("no uncaught error in the page, and no warning that the registration failed", failed.length === 0 && refusals.every((line) => /TrustedTypePolicy|TrustedHTML/.test(line)), { said });
    }
    {
      const p = await (await browser.newContext()).newPage();
      await p.goto(base + "/without", { waitUntil: "load" });
      const state = await p.evaluate(() => ({ taken: window.taken, sw: "serviceWorker" in navigator }));
      check("without navigator.serviceWorker the name is taken all the same", state.sw === false && state.taken === "refused", state);
    }
  } finally {
    await browser.close();
    server.close();
  }
  console.log(`${results.length} checks, ${results.filter((ok) => !ok).length} NG`);
  process.exit(results.every(Boolean) ? 0 : 1);
});
