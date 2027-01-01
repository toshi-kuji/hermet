// Logging in with a code sent by email, on the sample served by hermet dev (nothing is sent, nothing
// reaches Cloudflare):
//   hermet build --mode local && sh ../../scripts/with-hermet-dev.sh 8801 / local node tests/local.mjs
// (node tests/local.mjs [base URL]; default http://127.0.0.1:8801). hermet dev keeps each email as a file under
// .hermet/dev/local/mail/MAIL/, which this reads for the code. Run it on fresh local storage (--fresh, as the script
// above does).
//  1. A guest who opens the page for members is sent to the login page
//  2. Not an address: 422 with the page and what was typed, no email
//  3. An address: 303 to the code page with the request's cookie, and one email with a code of six digits
//  4. The code form without the cookie, with a wrong code, with something that is not a code: 422, not logged in
//  5. The right code: 303 to the account page with a session; the page shows the address; the code cannot be used again
//  6. From another site: 403
//  7. A new address and one that is a member get the same answer from the first form
//  8. Five answers to one request: the fifth wrong code removes it, and the right code then finds nothing
//  9. `next`: a same-site path is where the browser goes after logging in; another site's URL is not
// 10. Five codes to one address in an hour; the sixth request gets 429 with Retry-After and no email
// 11. Ten wrong codes from one client in an hour; further answers wait for the next hour
// 12. Logging out ends the session
// 13. The local database holds no code
// 14. The scheduled run (hermet dev cron) removes the requests that are over, with their addresses, and keeps one that
//     can still be answered. Needs the hermet executable (HERMET, default: hermet on PATH), as the script above does
// 15. The limits of the two forms per client and per address, with counts written into the local D1
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { baseUrl, client, excludes, hermetDev, includes, mailsIn, retryWithinAnHour, seconds, wait } from "../../../scripts/site-test.mjs";

const base = baseUrl("http://127.0.0.1:8801");
const local = new URL(base).hostname === "127.0.0.1";
const send = client(base);
const SITE = path.join(import.meta.dirname, "..");
const STORAGE = path.join(SITE, ".hermet/dev/local");
// Under a base path (the mode `local` takes LOGIN_BASE_PATH; Issue #625) every path below is the site's own, without it, and the two
// cookies have the name of the base path. A site at the root of the same host has the plain names, and its cookies come
// with every request here: they are not this site's
const BASE = new URL(base).pathname.replace(/\/$/, "");
const suffix = BASE && `-${createHash("sha256").update(BASE).digest("hex").slice(0, 16)}`;
const [LOGIN, SESSION] = [`__Host-hermet-login${suffix}`, `__Host-hermet-session${suffix}`];
const neighbor = BASE ? { "__Host-hermet-login": "of-the-site-at-the-root", "__Host-hermet-session": "of-the-site-at-the-root" } : {};
const HOUR = 3600;
const sha256 = (text) => createHash("sha256").update(text).digest("hex");

/** One request. `cookies` are sent as they are given; `ip` is the client's address. */
const call = async (at, { form, cookies, origin, ip } = {}) => {
  const sent = Object.entries({ ...neighbor, ...cookies }).map(([name, value]) => `${name}=${value}`).join("; ");
  const answer = await send(at, { form, headers: { ...(origin && { origin }), "cf-connecting-ip": ip, cookie: sent || undefined } });
  const { location } = answer.headers;
  if (BASE) {
    for (const name of answer.cookies.keys()) assert.ok(!(name in neighbor), `${at} sets ${name}, a cookie of the site at the root`);
    if (location?.startsWith("/")) {
      assert.ok(location.startsWith(`${BASE}/`), `${at} goes to ${location}, outside ${BASE}/`);
      answer.headers.location = location.slice(BASE.length);
    }
  }
  return answer;
};
const cookieOf = (answer, name) => answer.cookies.get(name)?.value;
const mails = (to) => mailsIn(path.join(STORAGE, "mail/MAIL")).filter((mail) => !to || JSON.stringify(mail.to) === JSON.stringify([{ email: to }]));
const codeOf = (mail) => {
  const found = mail?.text?.match(/^\d{6}$/gm) ?? [];
  return found.length === 1 ? found[0] : null;
};
const other = (code) => String((Number(code) + 1) % 1_000_000).padStart(6, "0");

/** Asks for a code: the answer, the request's cookie, and the code in the newest email. */
async function ask(email, more = {}) {
  const before = mails().length;
  const answer = await call("/login", { form: { email, ...more } });
  return { answer, status: answer.status, cookie: cookieOf(answer, LOGIN), code: codeOf(mails().slice(before).at(-1)) };
}
const answerWith = (cookie, code, more = {}) => call("/login/code", { form: { code }, cookies: cookie && { [LOGIN]: cookie }, ...more });
/** One `hermet dev …` command against the running site. */
const dev = (...args) => hermetDev(SITE, ...args, "--mode", "local");
const sql = (statement) => dev("d1", "DB", statement);

const typedAgain = (answer) => {
  assert.equal(answer.status, 422);
  includes(answer.body, "not the code");
  assert.ok(!answer.cookies.has(SESSION));
};
const noCodeToUse = (answer) => {
  assert.equal(answer.status, 422);
  includes(answer.body, "no code to use");
  assert.ok(!answer.cookies.has(SESSION));
};
const loggedIn = (answer, location = "/account") => {
  assert.deepEqual([answer.status, answer.headers.location], [303, location]);
  assert.ok(cookieOf(answer, SESSION));
};

// The counts are per hour of the clock: a run that crosses the hour would count in two. Wait when the hour is about to turn
const left = HOUR - (seconds() % HOUR);
if (left < 90) {
  console.log(`waiting ${left + 2} s for the hour to turn`);
  await wait((left + 2) * 1000);
}

await test("fresh local storage: no email kept yet", () => assert.equal(mails().length, 0));

// 1. For members only
await test("a guest at /account: sent to the login page with next", async () => {
  const { status, headers } = await call("/account");
  assert.ok([302, 303].includes(status), `${status}`);
  assert.equal(headers.location, "/login?next=/account");
});

// 2. Not an address
await test("not an address: 422 with the page and what was typed, no cookie, no email", async () => {
  const answer = await call("/login", { form: { email: "ada at example" } });
  assert.equal(answer.status, 422);
  includes(answer.body, 'value="ada at example"', "not an email address");
  assert.ok(!answer.cookies.has(LOGIN));
  assert.equal(mails().length, 0);
});
await test("the login page: the hidden field next, empty, and the script that fills it from the query", async () => {
  const { status, body } = await call("/login");
  assert.equal(status, 200);
  includes(body, '<input type="hidden" name="next" value="">', "x-next-field");
});
await test("not an address, with next: the page shown again has it in the hidden field", async () => {
  const { status, body } = await call("/login", { form: { email: "ada at example", next: "/account?from=mail" } });
  assert.equal(status, 422);
  includes(body, '<input type="hidden" name="next" value="/account?from=mail">');
});
await test("not an address, with another site's URL in next: not put back", async () => {
  const { status, body } = await call("/login", { form: { email: "ada at example", next: "https://attacker.example/" } });
  assert.equal(status, 422);
  includes(body, '<input type="hidden" name="next" value="">');
});

// 3. An address (the capitals and the spaces go)
const ada = await ask("  Ada@Example.com ");
await test("an address: 303 to the code page", () => assert.deepEqual([ada.status, ada.answer.headers.location], [303, "/login/code"]));
await test("the request's cookie: 22 characters, HttpOnly, Secure, SameSite=Lax, 10 minutes", () => {
  assert.equal(ada.cookie?.length, 22);
  includes(ada.answer.cookies.get(LOGIN).attributes, "HttpOnly", "Secure", "SameSite=Lax", "Path=/", "Max-Age=600");
});
const [mail = {}] = mails();
await test("one email, from the site's sender to the address in lower case", () => {
  assert.equal(mails().length, 1);
  assert.deepEqual([mail.from, mail.to], [{ email: "login@example.com" }, [{ email: "ada@example.com" }]]);
});
await test("the email: the subject, a code of six digits, plain text only", () => {
  assert.equal(mail.subject, "Your login code");
  assert.notEqual(ada.code, null);
  assert.ok(!("html" in mail));
});
await test("the code page: the form, the same for everyone", async () => {
  const { status, body } = await call("/login/code");
  assert.equal(status, 200);
  includes(body, `action="${BASE}/login/code"`, 'autocomplete="one-time-code"');
  excludes(body, "ada@example.com");
});

// 4. Not logged in
await test("the right code without the request's cookie: 422, no code to use, no session", async () => noCodeToUse(await answerWith(null, ada.code)));
await test("not six digits: 422, typed again (not counted as an answer)", async () => typedAgain(await answerWith(ada.cookie, "12345")));
await test("a wrong code: 422, typed again, no session", async () => typedAgain(await answerWith(ada.cookie, other(ada.code))));

// 5. Logged in
const onePlaceUsed = () => {
  const key = sha256("login:hermet login wrong code from unknown");
  const { status, output } = sql(`SELECT count FROM hermet_limits WHERE period = 3600 AND window = ${Math.floor(seconds() / HOUR)} AND key = '${key}'`);
  assert.equal(status, 0, output);
  assert.match(output, /"count"\s*:\s*1\b/);
};
await test("one client place used before login", onePlaceUsed);
const login = await answerWith(ada.cookie, `${ada.code.slice(0, 3)} ${ada.code.slice(3)}`);
await test("successful login returns its client reservation", onePlaceUsed);
await test("the right code (typed with a space): 303 to the account page with a session", () => loggedIn(login));
await test("the request's cookie is removed", () => {
  assert.equal(cookieOf(login, LOGIN), "");
  includes(login.cookies.get(LOGIN).attributes, "Max-Age=0");
});
await test("the account page: 200, and it shows the address", async () => {
  const { status, body } = await call("/account", { cookies: { [SESSION]: cookieOf(login, SESSION) } });
  assert.equal(status, 200);
  includes(body, "Logged in as <strong>ada@example.com</strong>");
});
await test("the code again: 422, no code to use (used once)", async () => noCodeToUse(await answerWith(ada.cookie, ada.code)));

// 6. From another site
const origin = "https://attacker.example";
await test("the first form from another site: 403, no email", async () => {
  const { status } = await call("/login", { form: { email: "ada@example.com" }, origin });
  assert.deepEqual([status, mails().length], [403, 1]);
});
await test("the second form from another site: 403", async () => assert.equal((await answerWith(ada.cookie, ada.code, { origin })).status, 403));

// 7. The first form says nothing about who is a member
const member = await ask("ada@example.com");
const bob = await ask("bob@example.com"); // new
await test("a member and a new address: the same status, headers and cookie form, and each gets a code", () => {
  const visible = ({ "set-cookie": _, date, ...rest }) => rest;
  assert.deepEqual([member.status, bob.status], [303, 303]);
  assert.deepEqual(visible(member.answer.headers), visible(bob.answer.headers));
  assert.deepEqual([member.cookie.length, bob.cookie.length], [22, 22]);
  assert.notEqual(member.cookie, bob.cookie);
  assert.ok(member.code && bob.code);
});
await test("the new address logs in and is a member", async () => {
  const answer = await answerWith(bob.cookie, bob.code);
  assert.equal(answer.status, 303);
  const { status, body } = await call("/account", { cookies: { [SESSION]: cookieOf(answer, SESSION) ?? "none" } });
  assert.equal(status, 200);
  includes(body, "bob@example.com");
});
// The 2nd wrong code of this run
await test("a code answers its own request only", async () => assert.equal((await answerWith(member.cookie, bob.code)).status, 422));

// 8. Five answers to one request: wrong codes 3 to 7
const carol = await ask("carol@example.com");
await test("four wrong codes: typed again each time", async () => {
  for (let i = 0; i < 4; i++) typedAgain(await answerWith(carol.cookie, other(carol.code)));
});
await test("the fifth wrong code: no code to use any more", async () => noCodeToUse(await answerWith(carol.cookie, other(carol.code))));
await test("the right code after that: 422, not logged in", async () => noCodeToUse(await answerWith(carol.cookie, carol.code)));

// 9. next
await test("next, a same-site path: where the browser goes after logging in", async () => {
  const { cookie, code } = await ask("dave@example.com", { next: "/?from=login" });
  loggedIn(await answerWith(cookie, code), "/?from=login");
});
await test("next, another site's URL: not used", async () => {
  const { cookie, code } = await ask("dave@example.com", { next: "https://attacker.example/" });
  loggedIn(await answerWith(cookie, code), "/account");
});

// 10. Five codes to one address in an hour (ada has had two)
let last;
for (let i = 0; i < 3; i++) {
  last = await ask("ada@example.com");
  await test("a code within the hour's five", () => {
    assert.equal(last.status, 303);
    assert.notEqual(last.code, null);
  });
}
await test("the sixth request for the address: 429 with Retry-After, no cookie, no email", async () => {
  const before = mails().length;
  const answer = await call("/login", { form: { email: "ada@example.com" } });
  assert.equal(answer.status, 429);
  retryWithinAnHour(answer.headers);
  assert.ok(!answer.cookies.has(LOGIN));
  assert.equal(mails().length, before);
});
const again = await answerWith(last.cookie, last.code);
await test("the last code that was sent still logs in", () => loggedIn(again));

// 11. Ten wrong codes from one client in an hour (seven so far; hermet dev has no connecting IP, so every client is one)
const erin = await ask("erin@example.com");
await test("up to the tenth wrong code of the hour: typed again", async () => {
  for (let i = 8; i <= 10; i++) typedAgain(await answerWith(erin.cookie, other(erin.code)));
});
// A different member on the same connection must wait too. Neither refusal spends a try.
const frank = await ask("frank@example.com");
for (const [label, code] of [["wrong", other(frank.code)], ["right", frank.code]]) {
  const answer = await answerWith(frank.cookie, code);
  await test(`${label} code at the client limit: plain text`, () => {
    assert.equal(answer.body, "Too Many Requests");
    assert.match(answer.headers["content-type"], /^text\/plain/);
  });
  await test(`${label} code at the client limit: 429, Retry-After and no session`, () => {
    assert.equal(answer.status, 429);
    retryWithinAnHour(answer.headers);
    assert.ok(!answer.cookies.has(SESSION));
  });
}
await test("the blocked request still has all its tries", () => {
  const { status, output } = sql("SELECT tries FROM hermet_logins WHERE address = 'frank@example.com'");
  assert.equal(status, 0, output);
  assert.match(output, /"tries"\s*:\s*0\b/);
});
// Simulate the clock turning for the full client counter in this fresh, local D1. Keep the request live.
await test("moved the full counter into the previous window", () => {
  const { status, output } = sql("UPDATE hermet_limits SET window = window - 1 WHERE period = 3600 AND count = 10");
  assert.equal(status, 0, output);
});
await test("after the window turns a live code works", async () => loggedIn(await answerWith(frank.cookie, frank.code)));

// 12. Logging out
const session = { [SESSION]: cookieOf(again, SESSION) };
await test("logging out: 303 to the top page", async () => {
  const { status, headers } = await call("/logout", { form: {}, cookies: session });
  assert.deepEqual([status, headers.location], [303, "/"]);
});
await test("the session is over: sent to the login page", async () => {
  const { status, headers } = await call("/account", { cookies: session });
  assert.ok([302, 303].includes(status), `${status}`);
  assert.match(headers.location, /^\/login/);
});

// 13. What the database holds. Every code of this run was sent in an email; none is in the files of the local D1
const codes = mails().map(codeOf).filter(Boolean);
const files = readdirSync(STORAGE, { recursive: true, withFileTypes: true }).filter((entry) => entry.isFile())
  .map((entry) => path.join(entry.parentPath, entry.name)).filter((file) => !path.relative(STORAGE, file).split(path.sep).slice(0, -1).includes("mail"));
const stored = Buffer.concat(files.map((file) => readFileSync(file)));
await test("the local storage was read", () => {
  assert.ok(codes.length >= 10, `${codes.length} codes`);
  assert.ok(stored.includes("hermet_logins"), `${files.length} files`);
});
// A six-digit number can be in a database file by chance (a timestamp holds some): all of them there would not be chance
await test("the codes are not in the database", () => {
  const found = codes.filter((code) => stored.includes(code));
  assert.ok(found.length <= 1, `${found.length} of ${codes.length} found`);
});

// 14. The scheduled run. Two requests are written into the local D1 as the first form writes them: one that ended a
// second ago, one that ends in ten minutes. No code is asked for after that, so only the scheduled run can remove one
/** Which of the two requests the table still holds */
const kept = (table, column) => {
  const { status, output } = sql(`SELECT ${column} AS id FROM ${table} WHERE ${column} IN ('over', 'open') ORDER BY ${column}`);
  assert.equal(status, 0, output);
  return [...new Set([...output.matchAll(/"id"\s*:\s*"(over|open)"/g)].map((match) => match[1]))].sort();
};
const now = seconds();
await test("two requests written into the local D1", () => {
  const { status, output } = sql(`INSERT INTO hermet_logins (id, address, expires, tries, next) VALUES ('over', 'over@example.com', ${now - 1}, 0, NULL), ('open', 'open@example.com', ${now + 600}, 0, NULL);`
    + " INSERT INTO hermet_login_answers (login, kind, mac) VALUES ('over', 'code', 'x'), ('open', 'code', 'x')");
  assert.equal(status, 0, output);
  assert.deepEqual(kept("hermet_logins", "id"), ["open", "over"]);
  assert.deepEqual(kept("hermet_login_answers", "login"), ["open", "over"]);
});
await test("the scheduled run ran", () => {
  const { status, output } = dev("cron");
  assert.equal(status, 0, output);
  includes(output, "Done");
});
await test("the request that is over is gone, with its address; the open one stays", () => assert.deepEqual(kept("hermet_logins", "id"), ["open"]));
await test("so is what answered it", () => assert.deepEqual(kept("hermet_login_answers", "login"), ["open"]));
await test("no row holds the address of the request that is over", () => {
  const { status, output } = sql("SELECT COUNT(*) AS n FROM hermet_logins WHERE address = 'over@example.com'");
  assert.equal(status, 0, output);
  assert.match(output, /"n"\s*:\s*0\b/);
});
for (const [name, statement] of [
  ["sweep answers uses hermet_logins_expires index", `DELETE FROM hermet_login_answers WHERE login IN (SELECT id FROM hermet_logins WHERE expires <= ${now})`],
  ["sweep logins uses hermet_logins_expires index", `DELETE FROM hermet_logins WHERE expires <= ${now}`],
]) {
  await test(name, () => {
    const { status, output } = sql(`EXPLAIN QUERY PLAN ${statement}`);
    assert.equal(status, 0, output);
    includes(output, "SEARCH hermet_logins USING INDEX hermet_logins_expires");
    excludes(output, "SCAN hermet_logins");
  });
}
sql("DELETE FROM hermet_logins WHERE id = 'open'; DELETE FROM hermet_login_answers WHERE login = 'open'");

// 15. The counts are written into the local D1, so this part is for a site on this machine
if (local) {
  // Seed just this simulated guest's hourly count so the 30/minute brake is still open.
  // The thirtieth request can send a code. A new address does not reset the counter.
  let address, ip, sent, refused, before;
  for (let attempt = 0; attempt < 2; attempt++) {
    const hour = Math.floor(seconds() / HOUR);
    ip = `192.0.2.${15 + attempt}`;
    address = `last${attempt}@example.com`;
    await test("local request count seeded", () => {
      const { status, output } = sql(`INSERT INTO hermet_limits(period, window, key, count) VALUES(3600, ${hour}, '${sha256(`route:POST /login ip:${ip}`)}', 29)`);
      assert.equal(status, 0, output);
    });
    sent = await call("/login", { form: { email: address }, ip });
    before = mails().length;
    refused = await call("/login", { form: { email: "another@example.com" }, ip });
    if (hour === Math.floor(seconds() / HOUR)) break;
  }
  await test("the last place sends a code", () => {
    assert.equal(sent.status, 303);
    assert.ok(cookieOf(sent, LOGIN));
    assert.equal(mails(address).length, 1);
  });
  await test("a different address is still limited, with no email", () => {
    assert.equal(refused.status, 429);
    assert.match(refused.headers["retry-after"], /^\d+$/);
    assert.ok(!refused.cookies.has(LOGIN));
    assert.equal(mails().length, before);
  });
  await test("the code form has its own allowance", async () => {
    loggedIn(await answerWith(cookieOf(sent, LOGIN), codeOf(mails(address)[0]), { ip }));
  });

  // Seed the local counts directly. Only the holder and the separate IPv6 network
  // receive mail. Seed both windows so a UTC hour or day rollover cannot change the result.
  const prior = (key, period, count) => {
    const window = Math.floor(seconds() / period);
    const hashed = sha256(`login:${key}`);
    const { status, output } = sql("INSERT OR REPLACE INTO hermet_limits(period, window, key, count) VALUES "
      + `(${period}, ${window}, '${hashed}', ${count}), (${period}, ${window + 1}, '${hashed}', ${count})`);
    assert.equal(status, 0, output);
  };
  const askFrom = (from, email) => call("/login", { form: { email }, ip: from });
  const DAY = 86400;

  const holder = "holder@example.com";
  const place = "192.0.2.81";
  const outstanding = await askFrom(place, holder);
  await test("one outstanding code", () => {
    assert.equal(outstanding.status, 303);
    assert.ok(cookieOf(outstanding, LOGIN));
    assert.equal(mails(holder).length, 1);
  });
  prior(`hermet login wrong code for ${holder}`, HOUR, 10);
  await test("pause new sends to this address", async () => {
    const count = mails().length;
    const { status, headers } = await askFrom("192.0.2.82", holder);
    assert.equal(status, 429);
    assert.match(headers["retry-after"], /^\d+$/);
    assert.equal(mails().length, count);
  });
  await test("the owner can still use the delivered code", async () => {
    loggedIn(await answerWith(cookieOf(outstanding, LOGIN), codeOf(mails(holder)[0]), { ip: place }));
  });

  prior("hermet login code to daily@example.com", DAY, 20);
  await test("daily allowance", async () => {
    const { status, headers } = await askFrom(place, "daily@example.com");
    assert.equal(status, 429);
    assert.match(headers["retry-after"], /^\d+$/);
    assert.equal(mails("daily@example.com").length, 0);
  });
  prior("hermet login code from 2001:db8:1::/64", HOUR, 30);
  await test("one IPv6 network shares a send count", async () => assert.equal((await askFrom("2001:db8:1::7", "one@example.com")).status, 429));
  await test("a separate IPv6 network has its own count", async () => assert.equal((await askFrom("2001:db8:2::7", "two@example.com")).status, 303));
  prior("hermet login code from 192.0.2.83", HOUR, 30);
  await test("a shared IPv4 count applies to another destination", async () => assert.equal((await askFrom("192.0.2.83", "three@example.com")).status, 429));
}
