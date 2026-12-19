// The site `hermet new --template todo` writes, in Chromium against hermet dev (Issue #415), under the policy the page
// is served with: the list of tasks is a Client Island, and its two actions work.
//  - the page says that the list is kept in memory, and the list starts empty
//  - adding a task: what is typed becomes an item of the list, as text (a task written as HTML stays text), and the
//    field is emptied. A task of spaces alone adds nothing
//  - marking a task done: its checkbox is checked, and the CSS of the component strikes that task through, and no other
//  - reloading the page clears the list
//  - the page raises no error (a refusal by the policy is one)
// Exits with status 1 if a check fails.
//
// Usage, in a site made with `hermet new . --template todo`, after hermet build:
//   sh <repository>/scripts/with-hermet-dev.sh 8815 / default node <repository>/crates/hermet-cli/tests/todo/browser.cjs http://127.0.0.1:8815
const { chromium } = require("playwright");

const base = process.argv[2];
if (!base) { console.error("usage: node browser.cjs <base URL>"); process.exit(2); }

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
  const tasks = () => page.evaluate(() => [...document.querySelectorAll("x-todo ul li")].map((li) => ({ text: li.querySelector("span").textContent, done: li.querySelector("input").checked, line: getComputedStyle(li.querySelector("span")).textDecorationLine, children: li.querySelector("span").childElementCount })));
  check("the Client Island is defined, and the list starts empty", (await page.evaluate(() => customElements.get("x-todo") !== undefined)) && (await tasks()).length === 0, await tasks());

  // Adding: by the button, and by Enter in the field
  const field = page.locator("x-todo input[name=task]");
  await field.fill("Buy milk");
  await page.locator("x-todo button").click();
  await field.fill("<b>Write</b> the report");
  await field.press("Enter");
  let list = await tasks();
  check("a task that is added is an item of the list, in the order added, not done", list.length === 2 && list[0].text === "Buy milk" && list[1].text === "<b>Write</b> the report" && list.every((t) => !t.done && t.line === "none"), list);
  check("what is typed is written as text, not as HTML", list.length === 2 && list[1].children === 0, list);
  check("the field is emptied after a task is added, and the page did not move", (await field.inputValue()) === "" && new URL(page.url()).search === "", { value: await field.inputValue(), url: page.url() });
  await field.fill("   ");
  await field.press("Enter");
  check("a task of spaces alone adds nothing", (await tasks()).length === 2, await tasks());

  // Marking done: the checkbox of the task
  await page.locator("x-todo ul li").nth(0).locator("input").check();
  list = await tasks();
  check("a task that is marked done is checked and struck through, and the other is not", list[0].done && list[0].line === "line-through" && !list[1].done && list[1].line === "none", list);
  await page.locator("x-todo ul li").nth(0).locator("input").uncheck();
  list = await tasks();
  check("and it is as before when the mark is taken away", !list[0].done && list[0].line === "none", list);

  await page.reload();
  await page.waitForFunction(() => customElements.get("x-todo") !== undefined, null, { timeout: 10000 }).catch(() => {});
  check("reloading the page clears the list", (await tasks()).length === 0, await tasks());
  check("the page raises no error", errors.length === 0, errors);

  await browser.close();
  console.log(failed ? `${failed} check(s) failed` : "all checks passed");
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
