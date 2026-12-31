// The site `hermet new --template todo` writes, in Chromium against hermet dev (Issue #415), under the policy the page
// is served with: the list of tasks is a Client Island, and its two actions work.
//  - the page says that the list is kept in memory, and the list starts empty
//  - adding a task: what is typed becomes an item of the list, as text (a task written as HTML stays text), and the
//    field is emptied. A task of spaces alone adds nothing
//  - marking a task done: its checkbox is checked, and the CSS of the component strikes that task through, and no other
//  - reloading the page clears the list
//  - a task of 80 letters without a space is wrapped: the page is no wider than a narrow screen
//  - the page raises no error (a refusal by the policy is one)
//  - before the component's script has run, nothing is sent: the field and the button are disabled in the HTML, and
//    the script enables them when it listens to the form. Checked with the script held back and then let through, with
//    the script refused, and with JavaScript turned off. No request carries a task in its URL
// Exits with status 1 if a check fails.
//
// Usage, in a site made with `hermet new . --template todo`, after hermet build:
//   sh <repository>/scripts/with-hermet-dev.sh 8815 / default node <repository>/crates/hermet-cli/tests/todo/browser.mjs http://127.0.0.1:8815
import { chromium } from "../../../../scripts/playwright.mjs";

const base = process.argv[2];
if (!base) { console.error("usage: node browser.mjs <base URL>"); process.exit(2); }

let failed = 0;
const check = (name, ok, detail) => { console.log(`${ok ? "OK " : "NG "} ${name}${detail === undefined ? "" : "  " + JSON.stringify(detail)}`); if (!ok) failed++; };

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  const errors = [];
  page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
  page.on("pageerror", (e) => errors.push(String(e)));
  const res = await page.goto(base + "/");
  const policy = res.headers()["content-security-policy"] || "";
  check("/ answers 200, with a policy that allows scripts by hash alone", res.status() === 200 && /script-src[^;]*'sha256-/.test(policy) && !policy.includes("'unsafe-inline'"), { status: res.status(), policy });
  check("the page says the list is kept in memory and that a reload clears it", (await page.locator("main").innerText()).includes("reloading the page clears it"));

  await page.waitForFunction(() => customElements.get("x-todo") !== undefined && "ready" in document.querySelector("x-todo").dataset, null, { timeout: 10000 }).catch(() => {});
  const tasks = () => page.evaluate(() => [...document.querySelectorAll("x-todo ul li")].map((li) => {
    const style = getComputedStyle(li.querySelector("span"));
    return { text: li.querySelector("span").textContent, done: li.querySelector("input").checked, line: style.textDecorationLine, color: style.color, opacity: style.opacity, children: li.querySelector("span").childElementCount };
  }));
  const statusText = () => page.evaluate(() => document.querySelector('x-todo [role="status"]').textContent);
  check("the Client Island is defined, and the list starts empty", (await page.evaluate(() => customElements.get("x-todo") !== undefined)) && (await tasks()).length === 0, await tasks());

  // Adding: by the button, and by Enter in the field
  const field = page.locator("x-todo input[name=task]");
  await field.fill("Buy milk");
  await page.locator("x-todo button").click();
  const statusAfterFirst = await statusText();
  await field.fill("<b>Write</b> the report");
  await field.press("Enter");
  const statusAfterSecond = await statusText();
  let list = await tasks();
  check("a task that is added is an item of the list, in the order added, not done", list.length === 2 && list[0].text === "Buy milk" && list[1].text === "<b>Write</b> the report" && list.every((t) => !t.done && t.line === "none"), list);
  check("what is typed is written as text, not as HTML", list.length === 2 && list[1].children === 0, list);
  check("the polite status region announces each added task with updated count", statusAfterFirst === "Added Buy milk. 1 task." && statusAfterSecond === "Added <b>Write</b> the report. 2 tasks.", { statusAfterFirst, statusAfterSecond });
  check("the field is emptied after a task is added, and the page did not move", (await field.inputValue()) === "" && new URL(page.url()).search === "", { value: await field.inputValue(), url: page.url() });
  await field.fill("   ");
  await field.press("Enter");
  check("a task of spaces alone adds nothing and does not change the status region", (await tasks()).length === 2 && (await statusText()) === statusAfterSecond, { tasks: await tasks(), status: await statusText() });

  // Repeated identical task names still update the status text via the list count
  await field.fill("Buy milk");
  await field.press("Enter");
  const statusAfterRepeat = await statusText();
  check("repeating an identical task name still changes the status announcement", statusAfterRepeat === "Added Buy milk. 3 tasks.", { statusAfterRepeat });

  // Marking done: the checkbox of the task
  await page.locator("x-todo ul li").nth(0).locator("input").check();
  list = await tasks();
  check("a task that is marked done is checked, struck through, and uses light-mode --todo-muted without opacity dimming", list[0].done && list[0].line === "line-through" && list[0].color === "rgb(89, 99, 110)" && list[0].opacity === "1" && !list[1].done && list[1].line === "none", list);
  check("toggling a checkbox does not alter the live status region", (await statusText()) === statusAfterRepeat, { status: await statusText() });
  await page.emulateMedia({ colorScheme: "dark" });
  list = await tasks();
  check("in dark mode, a checked task uses dark-mode --todo-muted without opacity dimming", list[0].done && list[0].color === "rgb(145, 152, 161)" && list[0].opacity === "1", list);
  await page.emulateMedia({ colorScheme: "light" });
  await page.locator("x-todo ul li").nth(0).locator("input").uncheck();
  list = await tasks();
  check("and it is as before when the mark is taken away", !list[0].done && list[0].line === "none", list);

  await page.reload();
  await page.waitForFunction(() => customElements.get("x-todo") !== undefined, null, { timeout: 10000 }).catch(() => {});
  check("reloading the page clears the list", (await tasks()).length === 0, await tasks());

  // A long task without a space, on a narrow screen
  await page.setViewportSize({ width: 320, height: 640 });
  await page.waitForFunction(() => "ready" in document.querySelector("x-todo").dataset, null, { timeout: 10000 }).catch(() => {});
  await field.fill("W".repeat(80));
  await field.press("Enter");
  const wide = await page.evaluate(() => ({ tasks: document.querySelectorAll("x-todo ul li").length, page: document.documentElement.scrollWidth, screen: document.documentElement.clientWidth }));
  check("a task of 80 letters without a space is wrapped, and the page is no wider than the screen", wide.tasks === 1 && wide.page <= wide.screen, wide);
  check("the page raises no error", errors.length === 0, errors);
  await page.close();

  // Before the script of the component has run. `sent` is every request of a page whose URL has a query
  const controls = (p) => p.evaluate(() => ({ field: document.querySelector("x-todo input[name=task]").disabled, button: document.querySelector("x-todo button").disabled }));
  // What a visitor can do with a form: type a task and press Enter, and press the button. A disabled field takes neither
  const attempt = async (p) => {
    const input = p.locator("x-todo input[name=task]");
    if (await input.isEnabled()) { await input.fill("Buy milk"); await input.press("Enter"); } else { await input.click({ force: true }); await p.keyboard.type("Buy milk"); await p.keyboard.press("Enter"); }
    await p.locator("x-todo button").click({ force: true }).catch(() => {});
    await p.waitForTimeout(500);
  };
  const open = async (context) => {
    const p = await context.newPage();
    const sent = [];
    p.on("request", (r) => { if (new URL(r.url()).search !== "") sent.push(r.url()); });
    return { p, sent };
  };

  // The script held back, then let through
  {
    const context = await browser.newContext();
    const { p, sent } = await open(context);
    let release;
    const held = new Promise((resolve) => { release = resolve; });
    let scripts = 0;
    await p.route("**/*.js", async (route) => { scripts++; await held; await route.continue(); });
    // A module script holds DOMContentLoaded back, so the page is waited for by its element
    await p.goto(base + "/", { waitUntil: "commit" });
    await p.waitForSelector("x-todo button", { state: "attached" });
    await p.waitForTimeout(300);
    const before = await controls(p);
    await attempt(p);
    check("while the script is held back, the field and the button are disabled, and typing a task sends nothing", scripts === 1 && before.field && before.button && sent.length === 0 && new URL(p.url()).search === "" && (await p.locator("x-todo ul li").count()) === 0, { scripts, before, sent, url: p.url() });
    release();
    await p.waitForFunction(() => "ready" in document.querySelector("x-todo").dataset, null, { timeout: 10000 }).catch(() => {});
    const after = await controls(p);
    await attempt(p);
    check("when the script has run, they are enabled, and the task is added in the page", !after.field && !after.button && sent.length === 0 && new URL(p.url()).search === "" && (await p.locator("x-todo ul li").count()) === 1, { after, sent, url: p.url(), tasks: await p.locator("x-todo ul li").count() });
    await context.close();
  }

  // The script refused, and JavaScript turned off: the form stays disabled
  for (const [name, options, refuse] of [["the script is refused", {}, true], ["JavaScript is turned off", { javaScriptEnabled: false }, false]]) {
    const context = await browser.newContext(options);
    const { p, sent } = await open(context);
    if (refuse) await p.route("**/*.js", (route) => route.abort());
    await p.goto(base + "/");
    const state = await controls(p);
    await attempt(p);
    check(`when ${name}, the field and the button stay disabled, and typing a task sends nothing`, state.field && state.button && sent.length === 0 && new URL(p.url()).search === "", { state, sent, url: p.url() });
    await context.close();
  }

  await browser.close();
  console.log(failed ? `${failed} check(s) failed` : "all checks passed");
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
