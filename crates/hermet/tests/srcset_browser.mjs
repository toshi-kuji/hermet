// The candidate a browser chooses from a srcset that a template wrote (#242): at several pixel densities and viewport widths,
// also for URLs with characters that could be read as a separator or a descriptor. The browser must ask for that file and
// for no other candidate.
//
// Usage: HERMET_SRCSET_OUT=/path/cases.json cargo test -p hermet --test srcset
//        node crates/hermet/tests/srcset_browser.mjs /path/cases.json
import assert from "node:assert/strict";
import fs from "node:fs";
import * as playwright from "../../../scripts/playwright.mjs";
const browserName = process.env.HERMET_BROWSER || "chromium";
if (!["chromium", "webkit", "firefox"].includes(browserName)) { console.error(`HERMET_BROWSER must be chromium, webkit, or firefox: ${browserName}`); process.exit(2); }
const browserType = playwright[browserName];

const cases = JSON.parse(fs.readFileSync(process.argv[2], "utf8"));
const ORIGIN = "https://srcset.example";
const PIXEL = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "base64");

// The candidate expected for each image. The photo's list is by width (640w, 1280w) with sizes="100vw"
const SCREENS = [
  { width: 600, density: 1, logo: "1x", photo: "small", format: "webp" },
  { width: 1200, density: 1, logo: "1x", photo: "large", format: "webp" },
  { width: 600, density: 2, logo: "2x", photo: "large", format: "webp-2x" },
  { width: 400, density: 3, logo: "3x", photo: "large", format: "webp-2x" },
];

(async () => {
  const browser = await browserType.launch();
  let checked = 0;
  for (const screen of SCREENS) {
    const context = await browser.newContext({ viewport: { width: screen.width, height: 800 }, deviceScaleFactor: screen.density });
    const page = await context.newPage();
    let html = "";
    let asked = [];
    await page.route("**/*", (route) => {
      if (route.request().resourceType() === "document") return route.fulfill({ contentType: "text/html; charset=utf-8", body: html });
      asked.push(route.request().url());
      return route.fulfill({ contentType: "image/png", body: PIXEL });
    });
    for (const c of cases) {
      html = `<!doctype html><link rel="icon" href="data:,"><title>srcset</title>${c.html}`;
      asked = [];
      await page.goto(ORIGIN + "/", { waitUntil: "load" });
      const chosen = await page.evaluate(() => Object.fromEntries(["logo", "photo", "format"].map((id) => [id, document.getElementById(id).currentSrc])));
      const url = (file) => new URL(c.urls[file], ORIGIN).href;
      const expected = { logo: url(screen.logo), photo: url(screen.photo), format: url(screen.format) };
      const at = `${c.path} at ${screen.width}px, ${screen.density}x`;
      assert.deepEqual(chosen, expected, at);
      assert.deepEqual([...new Set(asked)].sort(), Object.values(expected).sort(), `${at}: the files the browser asked for`);
      checked += 3;
    }
    await context.close();
  }
  console.log(`${browserName} ${browser.version()}: ${checked} images, each the expected candidate`);
  await browser.close();
})().catch((e) => { console.error(e); process.exit(1); });
