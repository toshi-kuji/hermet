// Run with Playwright and Chromium: node examples/guide/tests/offline.mjs
// A local server lets us change the response while the same worker controls the page.
import assert from "node:assert/strict";
import { once } from "node:events";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { chromium } from "../../../scripts/playwright.mjs";

const pwa = (file) => readFileSync(`${import.meta.dirname}/../render/pwa/${file}`, "utf8");
const register = pwa("sw-register.js");
const source = pwa("sw.js");
const pages = ["/guide", "/other"];
let version = "one";
let blockScript = false;
let status = 200;
let content = "installed";

const server = createServer((req, res) => {
  const path = new URL(req.url, "http://localhost").pathname;
  res.setHeader("Cache-Control", "no-store");
  res.setHeader("Content-Type", "text/html");
  const login = () => res.writeHead(302, { Location: "/login" }).end();
  if (path === "/") return res.end(`<!doctype html><script>${register}</script>`);
  if (path === "/login") return res.end("sign in");
  // The same guide under /blog/, as the render program writes it there (the paths of the PWA with the base path)
  if (path === "/blog/") return res.end(`<!doctype html><script>${register.replaceAll('"/', '"/blog/')}</script>`);
  if (path === "/blog/sw.js") {
    res.setHeader("Content-Type", "text/javascript");
    return res.end(source.replace("__HERMET_GUIDE_SW_VERSION__", "blog-one").replace("__HERMET_GUIDE_SW_PAGES__", '["/blog/guide"]'));
  }
  if (path === "/blog/guide") return res.end("blog");
  if (path === "/sw.js") {
    if (blockScript) return login();
    res.setHeader("Content-Type", "text/javascript");
    return res.end(source.replace("__HERMET_GUIDE_SW_VERSION__", version)
      .replace("__HERMET_GUIDE_SW_PAGES__", JSON.stringify(pages)));
  }
  if (!pages.includes(path)) return res.writeHead(404).end();
  if (status === 302) return login();
  res.writeHead(status).end(`${content} ${req.url}`);
});

async function update(page) {
  return page.evaluate(async () => {
    const registration = await navigator.serviceWorker.ready;
    // update() can resolve before the new worker finishes saving the pages.
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error("worker update timed out")), 30000);
      const finish = (state) => {
        clearTimeout(timer);
        resolve(state);
      };
      const found = () => {
        const worker = registration.installing;
        const check = () => {
          if (["activated", "redundant"].includes(worker.state)) finish(worker.state);
        };
        worker.addEventListener("statechange", check);
        check();
      };
      registration.addEventListener("updatefound", found, { once: true });
      registration.update().catch(() => {
        registration.removeEventListener("updatefound", found);
        finish("script unavailable");
      });
    });
  });
}

(async () => {
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH });
  try {
    server.listen(0, "127.0.0.1");
    await once(server, "listening");
    const base = `http://127.0.0.1:${server.address().port}`;
    const page = await browser.newPage();
    const visit = async (path, code, body) => {
      const response = await page.goto(base + path);
      assert.equal(response.status(), code);
      assert.equal(await page.locator("body").innerText(), body);
    };
    const caches = () => page.evaluate(() => window.caches.keys());
    // What was at the root before: the site that was migrated from, and this guide when its caches had no scope in their name
    await page.goto(base + "/login");
    await page.evaluate(() => Promise.all(["pages-v1", "static-v1", "hermet-guide-0123456789abcdef", "of another program"].map((name) => window.caches.open(name))));
    await page.goto(base);
    await page.waitForFunction(() => !!navigator.serviceWorker.controller);
    await page.waitForFunction(async () => (await window.caches.keys()).length === 2);
    assert.deepEqual((await caches()).sort(), ["hermet-guide / one", "of another program"]);
    await page.evaluate(() => window.caches.delete("of another program"));
    assert.deepEqual(await caches(), ["hermet-guide / one"]);

    content = "current";
    await visit("/guide?q=1", 200, "current /guide?q=1");
    status = 302;
    await visit("/guide", 200, "sign in");
    assert.equal(page.url(), base + "/login");
    for (const code of [401, 403, 404, 500]) {
      status = code;
      await visit("/guide", code, "current /guide");
    }
    console.log("OK current page, query, login redirect and HTTP errors");

    // Both the worker script and the pages it saves must be available to update.
    version = "two";
    blockScript = true;
    status = 302;
    assert.equal(await update(page), "script unavailable");
    blockScript = false;
    assert.equal(await update(page), "redundant");
    assert.deepEqual(await caches(), ["hermet-guide / one"]);
    console.log("OK failed updates preserve the installed version");

    await page.context().setOffline(true);
    await visit("/guide?q=2", 200, "installed /guide");
    await visit("/other", 200, "installed /other");
    console.log("OK offline snapshot, including an unopened page");

    await page.context().setOffline(false);
    status = 200;
    assert.equal(await update(page), "activated");
    assert.deepEqual(await caches(), ["hermet-guide / two"]);
    await page.context().setOffline(true);
    await visit("/guide", 200, "current /guide");
    console.log("OK restored access allows a new offline snapshot");

    // A guide under /blog/ on the same host leaves every cache of the root alone, and the root leaves those of /blog/
    await page.context().setOffline(false);
    await page.evaluate(() => Promise.all(["pages-v1", "static-v1", "hermet-guide /blog/ old"].map((name) => window.caches.open(name))));
    await page.goto(base + "/blog/");
    await page.waitForFunction(() => navigator.serviceWorker.controller?.scriptURL.endsWith("/blog/sw.js"));
    await page.waitForFunction(async () => !(await window.caches.keys()).includes("hermet-guide /blog/ old"));
    assert.deepEqual((await caches()).sort(), ["hermet-guide / two", "hermet-guide /blog/ blog-one", "pages-v1", "static-v1"]);
    version = "three";
    await page.goto(base + "/");
    assert.equal(await update(page), "activated");
    assert.deepEqual((await caches()).sort(), ["hermet-guide / three", "hermet-guide /blog/ blog-one"]);
    console.log("OK two guides on one host keep their caches apart");
  } finally {
    await browser.close();
    server.close();
  }
})().catch((error) => { console.error(error); process.exitCode = 1; });
