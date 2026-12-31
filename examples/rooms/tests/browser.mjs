// The rooms sample in a browser: the Client Island opens the connection and shows what arrives. Needs Playwright.
// Usage (in examples/rooms, with hermet dev running, after tests/local.mjs or on its own):
//   node tests/browser.mjs http://127.0.0.1:8807
//
//  1. Two windows on one room connect, under the page's policy (connect-src 'self'): no error in the console
//  2. A word sent in one window appears in both, and not in a window on another room
//  3. The bell (the form, sent by the Island): it rings in both windows of the room, and the page is not loaded again
//  4. A window that opens the room later shows the words the room kept and the bell's count
//  5. A connection that ends is opened again by the page, which shows what the room kept
//  6. A window leaves: the other is told
//  7. From the home page, the link leads to a room that connects
//  8. A bell that is not rung (the site answers 503, or cannot be reached): the page says so, and no bell arrives
//  9. The message log is keyboard focusable, named, scrollable with ArrowDown/PageDown, and preserves scroll when scrolled up
import { chromium } from "../../../scripts/playwright.mjs";

const base = (process.argv[2] || "http://127.0.0.1:8807").replace(/\/$/, "");
// Rooms of this run, so that the test finds them empty after tests/local.mjs or a run before
const run = Date.now().toString(36);
const ROOM = `browser-${run}`;
const OTHER = `other-${run}`;
let ng = 0;
function check(name, ok, extra) {
  if (!ok) ng += 1;
  console.log((ok ? "OK  " : "NG  ") + name + (!ok && extra !== undefined ? " | " + extra : ""));
}

(async () => {
  const browser = await chromium.launch();
  const errors = [];
  const open = async (path) => {
    const page = await browser.newPage();
    page.on("pageerror", (e) => errors.push(String(e)));
    page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
    await page.goto(base + path);
    return page;
  };
  const lines = (page) => page.locator("x-room [data-lines] li").allTextContents();
  // The whole text: "Not connected. …" has the same words in it
  const connected = (page) => page.locator("x-room [data-status]", { hasText: /^Connected\.$/ }).waitFor({ timeout: 10000 });
  // Waits for a line that matches, and answers the lines then
  const line = async (page, pattern) => {
    await page.locator("x-room [data-lines] li").filter({ hasText: pattern }).first().waitFor({ timeout: 10000 });
    return lines(page);
  };

  // 1. Two windows on one room, and one on another
  const a = await open(`/rooms/${ROOM}`);
  const b = await open(`/rooms/${ROOM}`);
  const c = await open(`/rooms/${OTHER}`);
  await Promise.all([connected(a), connected(b), connected(c)]);
  check("two windows on one room and one on another connect", true);
  check("the buttons are usable once connected", (await a.locator("x-room button[data-word]:disabled").count()) === 0);
  await line(a, /came in/);
  const policy = (await (await a.request.get(`${base}/rooms/${ROOM}`)).headers())["content-security-policy"] || "";
  check("the page's policy lets it connect to its own site only (connect-src 'self')", /connect-src 'self'(;|$)/.test(policy), policy);

  // 2. A word
  await a.click('x-room button[data-word="thanks"]');
  const inA = await line(a, /: Thanks$/);
  const inB = await line(b, /: Thanks$/);
  const said = inA.find((text) => /: Thanks$/.test(text));
  check("a word sent in one window appears in both, from the same visitor", /^visitor [0-9a-f]{4}: Thanks$/.test(said) && inB.includes(said), `${inA} / ${inB}`);
  await c.waitForTimeout(500);
  check("... and not in the window on another room", !(await lines(c)).some((text) => /Thanks/.test(text)), String(await lines(c)));

  // 3. The bell
  await b.evaluate(() => (window.__kept = true));
  await b.click('x-room form button[type="submit"]');
  await line(a, /^The bell rang$/);
  await line(b, /^The bell rang$/);
  const bells = await a.locator("x-room [data-bells]").textContent();
  check("the bell rings in both windows of the room", /rung 1 time\./.test(bells), bells);
  check("the page that sent the form was not loaded again", (await b.evaluate(() => window.__kept)) === true && new URL(b.url()).pathname === `/rooms/${ROOM}`, b.url());
  check("... and the other room heard no bell", !(await lines(c)).some((text) => /bell/.test(text)) && (await c.locator("x-room [data-bells]").isHidden()));

  // 4. A window that comes later
  const late = await open(`/rooms/${ROOM}`);
  await connected(late);
  const kept = await line(late, /: Thanks$/);
  check("a window that opens the room later shows the word the room kept", kept[0] === said, String(kept));
  check("... and the bell's count", /rung 1 time\./.test(await late.locator("x-room [data-bells]").textContent()));

  // 5. The connection ends, and the page opens it again
  await a.evaluate(() => document.querySelector("x-room").socket.close());
  await a.locator("x-room [data-status]", { hasText: /^Not connected\./ }).waitFor({ timeout: 5000 });
  check("a connection that ended: the buttons are off while the page is not connected", (await a.locator("x-room button[data-word]:disabled").count()) === 5);
  await connected(a);
  // What the room kept takes the place of the lines from before: the kept word is then the first line
  const first = () => a.waitForFunction((text) => (document.querySelector("x-room [data-lines] li") || {}).textContent === text, said, { timeout: 10000 }).then(() => true, () => false);
  check("the page connects again and shows what the room kept", (await first()) && (await a.locator("x-room button[data-word]:disabled").count()) === 0, String(await lines(a)));

  // 6. A window leaves
  const before = (await lines(b)).filter((text) => / left$/.test(text)).length;
  await late.close();
  await b.locator("x-room [data-lines] li").filter({ hasText: / left$/ }).nth(before).waitFor({ timeout: 10000 });
  check("a window leaves: the other is told", true);

  // 7. From the home page
  const home = await open("/");
  await home.click('a[href="/rooms/lobby"]');
  await connected(home);
  check("the home page's link leads to a room that connects", new URL(home.url()).pathname === "/rooms/lobby");

  check("no error in the console (the policy refused nothing)", errors.length === 0, errors.join(" | "));

  // 8. A bell that is not rung. The window is apart from the ones above: a 503 is an error in its console
  const d = await browser.newPage();
  await d.goto(`${base}/rooms/${OTHER}`);
  await connected(d);
  const failed = d.locator("x-room [data-failed]");
  const ring = () => d.click('x-room form button[type="submit"]');
  check("before a bell is sent, the page shows no failure", await failed.isHidden());
  await d.route("**/bell", (route) => route.fulfill({ status: 503, contentType: "text/plain", body: "stopped" }));
  await ring();
  await failed.filter({ hasText: /^The bell was not rung: the site answered 503\.$/ }).waitFor({ timeout: 5000 }).then(() => check("a bell the site answers 503: the page says so", true), () => check("a bell the site answers 503: the page says so", false));
  await d.unroute("**/bell");
  await d.route("**/bell", (route) => route.abort());
  await ring();
  await failed.filter({ hasText: /^The bell was not rung: the site could not be reached\.$/ }).waitFor({ timeout: 5000 }).then(() => check("a bell that does not reach the site: the page says so", true), () => check("a bell that does not reach the site: the page says so", false));
  await d.waitForTimeout(500);
  check("... and no bell arrived in the room", !(await lines(d)).some((text) => /bell/.test(text)) && !(await lines(c)).some((text) => /bell/.test(text)), String(await lines(d)));
  await d.unroute("**/bell");
  await ring();
  await line(d, /^The bell rang$/);
  check("a bell that is rung after that: it arrives, and the failure is no longer shown", (await failed.isHidden()) && new URL(d.url()).pathname === `/rooms/${OTHER}`);

  // 9. Keyboard focus, ARIA attributes, keyboard scrolling, and scroll-position preservation on the message log
  const scrollRoom = `scroll-${run}`;
  const sender = await open(`/rooms/${scrollRoom}`);
  await connected(sender);
  const words = ["hello", "yes", "no", "thanks", "bye"];
  for (let i = 0; i < 18; i++) {
    await sender.click(`x-room button[data-word="${words[i % words.length]}"]`);
  }
  await sender.waitForFunction(() => document.querySelectorAll("x-room [data-lines] li").length >= 18, null, { timeout: 10000 });

  // Open a fresh window so the kept messages arrive via "before" and Tab starts from the top of the page
  const s = await open(`/rooms/${scrollRoom}`);
  await connected(s);
  await s.waitForFunction(() => document.querySelectorAll("x-room [data-lines] li").length >= 18, null, { timeout: 10000 });
  const log = s.locator('x-room [role="log"]');
  const metrics = await log.evaluate((el) => ({
    clientHeight: el.clientHeight,
    scrollHeight: el.scrollHeight,
    scrollTop: el.scrollTop,
    role: el.getAttribute("role"),
    ariaLive: el.getAttribute("aria-live"),
    ariaLabel: el.getAttribute("aria-label"),
    tabIndex: el.getAttribute("tabindex"),
  }));
  check(
    "the message log has role=log, aria-live=polite, aria-label, and tabindex=0",
    metrics.role === "log" && metrics.ariaLive === "polite" && metrics.ariaLabel === "Room messages" && metrics.tabIndex === "0",
    JSON.stringify(metrics),
  );
  check("the message log overflows with more than 15 messages", metrics.scrollHeight > metrics.clientHeight, JSON.stringify(metrics));
  check("initial history load scrolls the message log to the bottom", metrics.scrollTop > 0 && metrics.scrollHeight - metrics.clientHeight - metrics.scrollTop <= 2, JSON.stringify(metrics));

  // Tab from the top of the page to the log container
  let focusedLog = false;
  for (let i = 0; i < 5; i++) {
    await s.keyboard.press("Tab");
    if (await s.evaluate(() => document.activeElement && document.activeElement.matches('x-room [role="log"]'))) {
      focusedLog = true;
      break;
    }
  }
  check("pressing Tab reaches the message log", focusedLog);

  // Scroll to the top so ArrowDown and PageDown have room to scroll down. The position changes at once, and the scrollend
  // of this scroll comes later: it is waited for here, or the check of the next key would take it for its own
  const toTop = () =>
    log.evaluate(
      (el) =>
        new Promise((resolve, reject) => {
          if (el.scrollTop === 0) return resolve(0); // already there: no scroll, and no event
          const timer = setTimeout(() => reject(new Error(`the log did not reach the top (scrollTop ${el.scrollTop})`)), 5000);
          const ended = () => {
            if (el.scrollTop !== 0) return;
            clearTimeout(timer);
            el.removeEventListener("scrollend", ended);
            resolve(0);
          };
          el.addEventListener("scrollend", ended);
          el.scrollTo({ top: 0, behavior: "instant" });
        }),
    );
  // Presses a key and gives where the log was before it and after it: the end of a scroll counts once the log is
  // further down than where this key found it. After 5 seconds without that, the position is what it is
  const scrollByKey = async (key) => {
    const from = await log.evaluate((el) => {
      const start = el.scrollTop;
      el._scrollDone = new Promise((resolve) => {
        const done = () => {
          clearTimeout(timer);
          el.removeEventListener("scrollend", ended);
          resolve(el.scrollTop);
        };
        const ended = () => el.scrollTop > start && done();
        const timer = setTimeout(done, 5000);
        el.addEventListener("scrollend", ended);
      });
      return start;
    });
    await s.keyboard.press(key);
    return { from, to: await log.evaluate((el) => el._scrollDone) };
  };
  await toTop();
  const arrowDown = await scrollByKey("ArrowDown");
  check("ArrowDown scrolls the focused message log", arrowDown.from === 0 && arrowDown.to > 0, `${arrowDown.from} -> ${arrowDown.to}`);

  const pageDown = await scrollByKey("PageDown");
  check("PageDown scrolls the focused message log further", pageDown.from >= arrowDown.to && pageDown.to > pageDown.from, `${pageDown.from} -> ${pageDown.to}`);

  // When scrolled up, a live update from another visitor does not force scrollTop back to the bottom
  await toTop();
  const countBefore = await s.locator("x-room [data-lines] li").count();
  await sender.click('x-room button[data-word="hello"]');
  await s.waitForFunction((prev) => document.querySelectorAll("x-room [data-lines] li").length > prev, countBefore, { timeout: 10000 });
  const scrollAfterUpdate = await log.evaluate((el) => el.scrollTop);
  check("a live message does not jump scrollTop to the bottom while scrolled up", scrollAfterUpdate === 0, String(scrollAfterUpdate));

  await browser.close();
  console.log(ng ? `NG: ${ng}` : "all OK");
  process.exit(ng ? 1 : 0);
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
