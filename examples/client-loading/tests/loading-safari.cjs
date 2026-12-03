// A one-time check on a branch (not part of the repository's tests): the pages of this test site in Safari on macOS,
// driven with safaridriver (`sudo safaridriver --enable` once). It opens the pages that hermet build generated, served by
// hermet dev, and looks at what the loader of {hermet:head} does: load="hover" (pointer, keyboard focus),
// load="visible", load="media (max-width: 600px)", an element from a Server Island, and the library loaded with import().
// Usage, after hermet build: sh ../../scripts/with-hermet-dev.sh 8793 / default node tests/loading-safari.cjs http://127.0.0.1:8793
const http = require("http"), { spawn } = require("child_process");
const UP = new URL((process.argv[2] || "http://127.0.0.1:8793").replace(/\/$/, ""));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

(async () => {
  // In front of hermet dev: the same answers, and a record of what the browser asked for
  let asked = [];
  const proxy = http.createServer((req, res) => {
    asked.push(req.url);
    const up = http.request({ host: UP.hostname, port: UP.port, path: req.url, method: req.method, headers: req.headers }, (r) => { res.writeHead(r.statusCode, r.headers); r.pipe(res); });
    up.on("error", () => { res.writeHead(502); res.end(); });
    req.pipe(up);
  });
  await new Promise((r) => proxy.listen(0, "127.0.0.1", r));
  const B = `http://127.0.0.1:${proxy.address().port}`;

  // The browser: Safari through safaridriver. (With "playwright" as the second argument, Chromium through Playwright:
  // only to try this script where there is no Safari.)
  let d;
  if (process.argv[3] === "playwright") {
    const browser = await require("playwright").chromium.launch(), page = await browser.newPage();
    d = {
      name: `Chromium ${browser.version()} (Playwright; a trial of the script, not the check)`,
      goto: (url) => page.goto(url),
      run: (script, ...args) => page.evaluate(`(function () { ${script} }).apply(null, ${JSON.stringify(args)})`),
      size: (width, height) => page.setViewportSize({ width, height }),
      over: (selector) => page.hover(selector),
      click: async () => { await page.mouse.down(); await page.mouse.up(); },
      away: () => page.mouse.move(5, 5),
      close: () => browser.close(),
    };
  } else {
    const port = 4461, driver = spawn("safaridriver", ["-p", String(port)], { stdio: "inherit" });
    const call = async (method, path, body) => {
      const r = await fetch(`http://127.0.0.1:${port}${path}`, { method, headers: { "content-type": "application/json" }, body: body ? JSON.stringify(body) : undefined });
      const j = await r.json();
      if (!r.ok) throw new Error(`${method} ${path}: ${JSON.stringify(j).slice(0, 400)}`);
      return j.value;
    };
    for (let i = 0; ; i++) { try { await call("GET", "/status"); break; } catch (e) { if (i > 40) throw e; await sleep(250); } }
    const session = await call("POST", "/session", { capabilities: { alwaysMatch: { browserName: "safari" } } });
    const S = `/session/${session.sessionId}`;
    const mouse = (actions) => call("POST", `${S}/actions`, { actions: [{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions }] });
    d = {
      name: `Safari ${session.capabilities.browserVersion} (${session.capabilities.platformName}, safaridriver)`,
      goto: (url) => call("POST", `${S}/url`, { url }),
      run: (script, ...args) => call("POST", `${S}/execute/sync`, { script, args }),
      size: (width, height) => call("POST", `${S}/window/rect`, { x: 20, y: 20, width, height }),
      // The pointer is moved to the middle of the element, by its place in the window
      over: async (selector) => {
        const at = await call("POST", `${S}/execute/sync`, { script: `const r = document.querySelector(arguments[0]).getBoundingClientRect(); return [Math.round(r.left + r.width / 2), Math.round(r.top + r.height / 2)];`, args: [selector] });
        await mouse([{ type: "pointerMove", duration: 200, origin: "viewport", x: at[0], y: at[1] }]);
      },
      click: () => mouse([{ type: "pointerDown", button: 0 }, { type: "pointerUp", button: 0 }]),
      away: () => mouse([{ type: "pointerMove", duration: 100, origin: "viewport", x: 5, y: 5 }]),
      close: async () => { try { await call("DELETE", S); } catch {} driver.kill(); },
    };
  }
  console.log(d.name);
  const run = d.run;

  let ng = 0;
  const check = (name, ok, extra = "") => { if (!ok) ng++; console.log(`${ok ? "OK  " : "NG  "} ${name}${extra ? " | " + extra : ""}`); };
  // What the page has: which Client Islands are defined and started, which files it loaded, what the policy refused
  const STATE = `
    const one = (name) => ({ defined: !!customElements.get(name), states: [...document.querySelectorAll(name)].map((e) => e.dataset.state || "") });
    return {
      reveal: one("x-reveal"), seen: one("x-seen"), narrow: one("x-narrow"), chart: one("x-chart"),
      loaded: performance.getEntriesByType("resource").map((e) => new URL(e.name).pathname).filter((p) => p.startsWith("/assets/")),
      refused: (globalThis.__refused || []).filter((r) => r.startsWith("script-src")), refusedOther: (globalThis.__refused || []).filter((r) => !r.startsWith("script-src")), width: innerWidth, height: innerHeight, scrollY, ready: document.readyState,
      loader: [...document.scripts].some((s) => !s.src && s.textContent.startsWith("(()=>{let p=0")),
      attach: Function.prototype.toString.call(Element.prototype.attachShadow).replace(/\\s+/g, " "),
    };`;
  const state = () => run(STATE);
  const until = async (test, ms = 8000) => { let s; for (const end = Date.now() + ms; ; ) { s = await state(); if (test(s) || Date.now() > end) { note(s); return s; } await sleep(200); } };
  const open = async (path) => {
    asked = [];
    await d.goto(B + path);
    await until((s) => s.ready === "complete");
    await run(`globalThis.__refused = []; document.addEventListener("securitypolicyviolation", (e) => globalThis.__refused.push(e.violatedDirective + " " + e.blockedURI));`);
    await sleep(600);
    return state();
  };
  // What the policy refused that is not a script is printed, not counted: this test site has no image, so its policy has
  // no img-src, and the browser's own request for /favicon.ico is refused
  const others = new Set();
  const note = (s) => { for (const r of s.refusedOther) if (!others.has(r)) { others.add(r); console.log(`     refused, not a script: ${r}`); } };
  const file = (list, name) => list.filter((p) => p.startsWith(`/assets/${name}.`));
  const size = async (width, height) => { await d.size(width, height); await sleep(500); };

  try {
    await size(1200, 800);

    // The page as it arrives, on a wide window
    let s = await open("/");
    console.log(`     window ${s.width} x ${s.height}; asked with the page: ${asked.join(" ")}`);
    check("the page has the loader, and attachShadow is the browser's own function", s.loader && /\[native code\]/.test(s.attach), s.attach.slice(0, 60));
    check("with the page, none of the three files is fetched and none of the elements is defined",
      !s.reveal.defined && !s.seen.defined && !s.narrow.defined && ["reveal", "seen", "narrow"].every((n) => file(s.loaded, n).length === 0 && file(asked, n).length === 0),
      `${s.loaded.join(" ")} | ${asked.join(" ")}`);

    // load="hover": the pointer
    await d.over("x-reveal button");
    s = await until((t) => t.reveal.defined);
    check("hover: when the pointer comes over the element, its JS is loaded and the element starts", s.reveal.defined && s.reveal.states.join() === "ready" && file(s.loaded, "reveal").length === 1, `${JSON.stringify(s.reveal)} ${file(s.loaded, "reveal").join(" ")} asked: ${file(asked, "reveal").join(" ")}`);
    await d.click();
    const shown = await run(`return document.querySelector("x-reveal p").hidden === false;`);
    check("hover: a click after that is handled by the JS", shown === true, String(shown));
    check("hover: the other two files are still not fetched, and the policy refused nothing", !s.seen.defined && !s.narrow.defined && s.refused.length === 0, s.refused.join(" / "));
    await d.away();

    // load="hover": the keyboard focus, on the page read again
    s = await open("/");
    check("focus: on the page read again the element is not defined", !s.reveal.defined, JSON.stringify(s.reveal));
    await run(`document.querySelector("x-reveal button").focus();`);
    s = await until((t) => t.reveal.defined);
    check("focus: when the keyboard focus enters the element, its JS is loaded and the element starts", s.reveal.defined && s.reveal.states.join() === "ready" && s.refused.length === 0, `${JSON.stringify(s.reveal)} ${s.refused.join(" / ")}`);

    // load="visible"
    const far = await run(`return document.querySelector("x-seen").getBoundingClientRect().top + scrollY;`);
    check("visible: at the top of the page the element is far below the screen, and its JS is not loaded", far > s.height + 1000 && !s.seen.defined && file(s.loaded, "seen").length === 0, `${far} ${s.height}`);
    await run(`scrollTo(0, arguments[0]);`, far - s.height - 400);
    await sleep(1000);
    s = await state();
    check("visible: at 400 px from the screen its JS is not loaded", !s.seen.defined && file(s.loaded, "seen").length === 0, `${s.scrollY} ${file(s.loaded, "seen").join(" ")}`);
    await run(`scrollTo(0, arguments[0]);`, far - s.height - 100);
    s = await until((t) => t.seen.defined);
    const top = await run(`return document.querySelector("x-seen").getBoundingClientRect().top;`);
    check("visible: at 100 px from the screen its JS is loaded and the element starts, before it is on screen", s.seen.defined && s.seen.states.join() === "ready" && file(s.loaded, "seen").length === 1 && top > s.height && s.refused.length === 0, `${JSON.stringify(s.seen)} top ${top} height ${s.height} ${s.refused.join(" / ")}`);

    // load="media (max-width: 600px)": the window becomes narrow
    check("media: on a wide window its JS is not loaded", s.width > 600 && !s.narrow.defined && file(s.loaded, "narrow").length === 0, `${s.width}`);
    await size(480, 800);
    s = await until((t) => t.narrow.defined, 5000);
    const matches = await run(`return matchMedia("(max-width: 600px)").matches;`);
    console.log(`     window now ${s.width} px wide; (max-width: 600px) matches: ${matches}`);
    check("media: the window could be made narrow enough for the query", matches === true, `${s.width}`);
    check("media: when the query starts to match, its JS is loaded and the element starts", s.narrow.defined && s.narrow.states.join() === "ready" && file(s.loaded, "narrow").length === 1 && s.refused.length === 0, `${JSON.stringify(s.narrow)} ${s.refused.join(" / ")}`);

    // … and a page read on a narrow window
    s = await open("/");
    s = await until((t) => t.narrow.defined, 5000);
    check("media: on a narrow window its JS is loaded with the page's first reading; the other two are not", s.narrow.defined && s.narrow.states.join() === "ready" && !s.reveal.defined && !s.seen.defined && s.refused.length === 0, `${s.width} ${JSON.stringify(s.narrow)} ${s.refused.join(" / ")}`);
    s = await open("/chart");
    check("media: a page without the element loads none of the three, on a narrow window too", !s.narrow.defined && !s.seen.defined && !s.reveal.defined && s.loader, JSON.stringify([s.narrow, s.seen, s.reveal]));
    await size(1200, 800);

    // The library loaded with import() from a Client Island, and an element that a Server Island returns
    s = await open("/chart");
    s = await until((t) => t.chart.states.join() === "drawn");
    const canvas = await run(`const c = document.querySelector("x-chart canvas"); return c ? c.getBoundingClientRect().width : 0;`);
    check("the Client Island drew the chart with the library it imports (a canvas, 480 px wide), and the policy refused nothing", s.chart.states.join() === "drawn" && canvas === 480 && file(s.loaded, "uplot").length === 1 && s.refused.length === 0, `${JSON.stringify(s.chart)} ${canvas} ${s.refused.join(" / ")}`);
    s = await open("/late");
    s = await until((t) => t.seen.defined && t.chart.states.join() === "drawn");
    check("/late: an element that a Server Island returns on screen is found (visible), and the chart from the other Server Island is drawn", s.seen.defined && s.seen.states.join() === "ready" && s.chart.states.join() === "drawn" && s.refused.length === 0, `${JSON.stringify(s.seen)} ${JSON.stringify(s.chart)} ${s.refused.join(" / ")}`);
  } catch (e) {
    ng++;
    console.log(`NG   the check stopped: ${String(e && e.stack || e).slice(0, 1200)}`);
  } finally {
    await d.close();
    proxy.close();
  }
  console.log(ng === 0 ? "\nAll checks passed" : `\n${ng} failed`);
  process.exit(ng === 0 ? 0 : 1);
})();
