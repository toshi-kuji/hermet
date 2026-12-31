// The logout form of this test site in a browser: what a visitor sees when a logout could not be confirmed, and that
// the logout can be sent again from that page. Needs Playwright.
// Usage (in examples/websocket-checks, after hermet build --mode default, with hermet dev running on that build):
//   node tests/logout.mjs http://127.0.0.1:8805
//
// tests/members.mjs reads the form's answers (303, where to, the cookie). Here a browser follows them:
//  1. A logout whose marker cannot be written (hermet's test-faults): the browser is on the site's page that says the
//     logout could not be confirmed, the cookie is kept, and the session is still accepted. The button on that page
//     sends the logout again: the browser is on the top page, the cookie is gone, and the session is not accepted
//  2. A logout with an ID the session KV does not show, at a record that keeps no more such ends (429 inside): the
//     same page. Here the session is not accepted at this moment, although the logout failed and the cookie is kept
//     (the page does not say "you are still logged in"). Sent again at once it fails again, on the same page; sent
//     again once the session KV shows the session, it ends the session
import { chromium } from "../../../scripts/playwright.mjs";

const base = (process.argv[2] || "http://127.0.0.1:8805").replace(/\/$/, "");
const run = Date.now().toString(36);
const COOKIE = "__Host-hermet-session";
let ng = 0;
function check(name, ok, extra) {
  if (!ok) ng += 1;
  console.log((ok ? "OK  " : "NG  ") + name + (!ok && extra !== undefined ? " | " + JSON.stringify(extra) : ""));
}

(async () => {
  const browser = await chromium.launch();
  const context = await browser.newContext();
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));

  // The site's APIs, called from a page of the site as its own script would
  const api = (method, path, body) =>
    page.evaluate(
      async ([method, path, body]) => {
        const answer = await fetch(path, { method, headers: body === null ? {} : { "content-type": "application/json" }, body: body === null ? undefined : JSON.stringify(body) });
        return { status: answer.status, text: await answer.text() };
      },
      [method, path, body === undefined ? null : body],
    );
  const whoami = async () => (await api("GET", "/whoami")).text;
  // Every cookie of the browser: asked for by URL, a Secure cookie is left out for http://127.0.0.1
  const sessionCookie = async () => (await context.cookies()).find((c) => c.name === COOKIE);
  const heading = () => page.locator("h1").innerText();
  const at = () => new URL(page.url()).pathname;
  // Presses the page's one button and waits for the page the answer leads to
  const press = async (name, to) => {
    await Promise.all([page.waitForURL(base + to, { timeout: 15000 }), page.getByRole("button", { name, exact: true }).click()]);
  };

  // 1. A marker that cannot be written
  const one = `b1-${run}`;
  await page.goto(base + "/");
  await api("POST", "/login", { user: one });
  check("logged in from the top page", (await whoami()) === `"${one} (paid)"` && !!(await sessionCookie()), await whoami());
  // The fault is a field of this test alone: the page's form has none
  await page.evaluate(() => {
    const field = document.createElement("input");
    field.type = "hidden";
    field.name = "marker_fault";
    field.value = "ended-ref";
    document.querySelector("form").append(field);
  });
  await press("Log out", "/logout-failed");
  const said = await page.locator("main p").first().innerText();
  check(
    "a logout whose marker cannot be written: the browser is on the page that says the logout could not be confirmed, and how to go on",
    (await heading()) === "Logging out could not be confirmed" && /could not be confirmed as complete/.test(said) && /try again/.test(said),
    [await heading(), said],
  );
  check("... the cookie is kept, and the session is still accepted", !!(await sessionCookie()) && (await whoami()) === `"${one} (paid)"`, await whoami());
  check("... the page has the logout button again", (await page.getByRole("button", { name: "Log out again", exact: true }).count()) === 1);
  await press("Log out again", "/");
  check("... pressed, the logout ends the session: the browser is on the top page, the cookie is gone, and the session is not accepted", at() === "/" && !(await sessionCookie()) && (await whoami()) === '"guest"', [at(), await whoami()]);

  // 2. An ID the session KV does not show, at a record that keeps no more such ends
  const two = `b2-${run}`;
  await api("POST", "/login", { user: two });
  const mine = await sessionCookie();
  // 64 other sessions of the user's, each logged out where the session KV does not show it (not from the browser:
  // each has a cookie of its own). The cookies are the site's own: one it did not issue would reach no record
  const send = (path, body, cookie) => fetch(base + path, { method: "POST", headers: { Origin: base, "content-type": "application/json", ...(cookie ? { Cookie: cookie } : {}) }, body: JSON.stringify(body) });
  const answers = [];
  for (let i = 0; i < 64; i += 1) {
    const other = ((await send("/login", { user: two })).headers.get("set-cookie") || "").split(";")[0];
    await send("/forget", {}, other);
    answers.push(other.startsWith(COOKIE + "=") ? (await send("/logout", { with: true }, other)).status : "no cookie");
  }
  check("(64 logouts of the user's other sessions, which the session KV does not show, are answered 200: the user's record keeps no more)", answers.every((status) => status === 200), answers);
  // The session KV does not show the session here: as at a location a login made elsewhere has not reached yet
  await api("POST", "/forget", {});
  await press("Log out", "/logout-failed");
  check("a logout the record cannot keep: the browser is on the same page", (await heading()) === "Logging out could not be confirmed", await heading());
  check(
    "... the cookie is kept, and the session is not accepted here at this moment (the session KV does not show it): the logout failed, and the visitor is not logged in as far as a page can tell",
    !!(await sessionCookie()) && (await whoami()) === '"guest"',
    await whoami(),
  );
  // Sent again at once: the answer is a 303 to the page the browser is on
  const [again] = await Promise.all([page.waitForResponse((r) => r.request().method() === "POST" && new URL(r.url()).pathname === "/logout-form"), page.getByRole("button", { name: "Log out again", exact: true }).click()]);
  await page.waitForLoadState("load");
  check("... sent again at once, it fails again: the same page, the cookie kept", again.status() === 303 && at() === "/logout-failed" && (await heading()) === "Logging out could not be confirmed" && !!(await sessionCookie()), [again.status(), at()]);
  // A little later the session KV shows the session
  await api("POST", "/remember", {});
  check("(the session KV shows the session: it is accepted, so the failed logouts had not ended it)", (await whoami()) === `"${two} (paid)"`, await whoami());
  await press("Log out again", "/");
  check("... sent again then, the logout ends the session: the top page, the cookie gone, the session not accepted", at() === "/" && !(await sessionCookie()) && (await whoami()) === '"guest"', [at(), await whoami()]);

  check("no error in the console", errors.length === 0, errors);
  await browser.close();
  console.log(ng ? `NG: ${ng}` : "all OK");
  process.exit(ng ? 1 : 0);
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
