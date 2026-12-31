// The cache and the purges of a page in languages (Issue #302, part 5), on hermet dev (nothing
// reaches Cloudflare). In this folder:
//   hermet build && sh ../../scripts/with-hermet-dev.sh 8813 /checks/up default node tests/local.mjs 8813
// HERMET names the hermet executable (default: hermet on PATH), for hermet dev queue.
//
// The Gate says what the Shared Renderer's cache answered (hermet dev's stand-in for it here) in x-hermet-shared-renderer-cache:
// MISS or HIT. A page shows the note's text it was rendered with, so a cached copy is seen to keep an old text.
//  1. A note is cached in each language, one entry each, with one policy for all
//  2. A 404 cached in a language with no text yet is gone after a translation is added and every language is purged
//  3. A purge of the Japanese copy alone: the Japanese copy has its new text, and the English copy is still a HIT with
//     its old text, though the English text changed too
//  4. A page kept across deploys is purged the same way, in one language or in every language
//     1 to 4 also follow the hreflang links of the note, from the languages its load says (ctx.set_available_languages,
//     Issue #515): none while it is in English alone, both languages and x-default on each copy once the Japanese text
//     is added and every language purged, and none again once it is removed and every language purged
//  5. A page at its path only is one entry: its language paths are 404s that are never cached
//  6. A queue's consumer writes and purges as the form does (hermet dev queue), for a page and a page kept across
//     deploys: in every language, and in Japanese alone
//  7. A form that takes the language (context::Form<Lang>, Issue #302 part 6): each page writes the field
//     {hermet:lang-field} in its language, in its form, in a part its load renders and in a Server Island; a name that is
//     accepted goes to the thanks page in the form's language; one that is not shows the page again (422) in that
//     language, with the reasons in it, and its Island in it; a field that is missing, empty, sent twice or not a
//     language of the site is a 400
//  8. A page a form shows again whose second Island takes another language type than the form's: 500, and neither of
//     its Islands is called, the first one included
//  9. {hermet:lang-field} written where no language is known (a form without the language, an API): written as nothing.
//     The page a form shows again with it is a 500; a redirect and an API's answer are left as they are; a Server Island
//     that writes it fails and keeps its placeholder
// 10. The login by a code sent by email (Issue #302 part 6-b), on a site with a prefix on every language. A guest is sent
//     to the login page in the language of the page they opened (from a page at its path only, and from a form for
//     members without a page known, the default language's). With `with_locale`: the page shown again for an address or
//     a code, the email, the code page and the page after the login are in the language of the form sent (the code
//     form's for the last), and `next` is kept as it was sent, in its language or at its path only. A field of the
//     language that is missing, sent twice or not a language of the site is a 400 before an email is sent or a code is
//     counted: the limits of the address and of the request are left as they were. Without `with_locale`: the login page
//     is in the language of its URL, and the rest in the default language. hermet dev keeps each email as a file under
//     .hermet/dev/default/mail/MAIL/
import assert from "node:assert/strict";
import path from "node:path";
import { test } from "node:test";
import { client, count, excludes, hermetDev, includes, mailsIn } from "../../../scripts/site-test.mjs";

const B = `http://127.0.0.1:${process.argv[2] ?? 8813}`;
const SITE = path.join(import.meta.dirname, "..");
const request = client(B);

/** A GET: the status, what the Shared Renderer's cache answered, and the note's text. */
async function cached(at) {
  const { status, headers, body } = await request(at);
  return [status, headers["x-hermet-shared-renderer-cache"] ?? "", body.match(/<p class="note">([^<]*)<\/p>/)?.[1]];
}
/** What the Shared Renderer's cache answered, and the page's hreflang links as [language, path]. */
async function languages(at) {
  const { headers, body } = await request(at);
  const links = body.split("</head>")[0].matchAll(/<link rel="alternate" hreflang="([^"]*)" href="https:\/\/languages-checks\.example([^"]*)">/g);
  return [headers["x-hermet-shared-renderer-cache"] ?? "", [...links].map((link) => [link[1], link[2]])];
}
const isCached = (name, at, ...answers) => test(name, async () => {
  for (const answer of answers) assert.deepEqual(await cached(at), answer);
});
const names = (name, at, cache, links) => test(name, async () => assert.deepEqual(await languages(at), [cache, links]));

/** The form: writes a note's text and purges its pages in that language (one), in every language (every), or none. */
const written = (name, id, lang, text, purge) => test(`${name} (303)`, async () => {
  assert.equal((await request("/checks/notes", { form: { id, lang, text, purge } })).status, 303);
});
/** hermet dev queue: the consumer writes a note's text and purges as the form does. */
const queued = (name, id, lang, text, purge) => test(`queue: ${name} (exit 0)`, () => {
  const { status, output } = hermetDev(SITE, "queue", "TRANSLATED", JSON.stringify({ id: String(id), lang, text, purge }));
  assert.equal(status, 0, output);
  assert.ok(output.startsWith("Done: TRANSLATED finished the message"), output);
});

// A note's text is the same at /checks/notes/{id} and /checks/kept/{id}: each round takes a note of its own
for (const [page, id] of [["notes", 1], ["kept", 3]]) {
  const [en, ja] = [`/en/checks/${page}/${id}`, `/ja/checks/${page}/${id}`];
  // 1. Cached in each language
  await written(`${page}: the English text is written`, id, "en", "one", "every");
  await isCached(`${en}: 200 MISS, then HIT`, en, [200, "MISS", "one"], [200, "HIT", "one"]);
  await names(`${en}: in English alone, so no hreflang`, en, "HIT", []);
  // 2. No Japanese text yet: a 404, cached as one. A translation added, every language purged: the 404 goes
  await test(`${ja}: 404 MISS, then a cached 404 (HIT)`, async () => {
    for (const cache of ["MISS", "HIT"]) assert.deepEqual((await cached(ja)).slice(0, 2), [404, cache]);
  });
  await written(`${page}: the Japanese text is added, every language purged`, id, "ja", "一", "every");
  await isCached(`${ja}: the cached 404 is gone: 200 MISS with the text`, ja, [200, "MISS", "一"]);
  await isCached(`${en}: purged too: MISS`, en, [200, "MISS", "one"]);
  await test(`${ja} and ${en}: HIT again`, async () => {
    for (const at of [ja, en]) assert.equal((await cached(at))[1], "HIT", at);
  });
  const both = [["en", en], ["ja", ja], ["x-default", en]];
  await test(`${en} and ${ja}: each names both languages, in the cached copy`, async () => {
    for (const at of [en, ja]) assert.deepEqual(await languages(at), ["HIT", both]);
  });
  // 3. The English text changes with no purge, then the Japanese one with a purge of Japanese alone
  await written(`${page}: the English text changes, nothing purged`, id, "en", "two", "none");
  await written(`${page}: the Japanese text changes, Japanese purged alone`, id, "ja", "二", "one");
  await isCached(`${ja}: MISS with its new text`, ja, [200, "MISS", "二"]);
  await isCached(`${en}: still a HIT, with its old text (the purge of Japanese left it)`, en, [200, "HIT", "one"]);
  // Every language purged: the English copy gets its new text
  await written(`${page}: the English text is written again, every language purged`, id, "en", "two", "every");
  await isCached(`${en}: MISS with its new text`, en, [200, "MISS", "two"]);
  await isCached(`${ja}: MISS too, with its text`, ja, [200, "MISS", "二"]);
  // The Japanese text is removed. Without a purge the English copy still names it; with every language purged it does not
  await written(`${page}: the Japanese text is removed, nothing purged`, id, "ja", "", "none");
  await names(`${en}: a HIT that still names both languages`, en, "HIT", both);
  await written(`${page}: the Japanese text is removed, every language purged`, id, "ja", "", "every");
  await names(`${en}: MISS, and no hreflang`, en, "MISS", []);
  await test(`${ja}: a 404`, async () => assert.equal((await cached(ja))[0], 404));
}

// 5. At its path only: one entry, and no entry at a language's path
const plain = "/checks/plain/1";
await written("plain: the text is written", 1, "plain", "plain one", "one");
await isCached(`${plain}: 200 MISS, then HIT`, plain, [200, "MISS", "plain one"], [200, "HIT", "plain one"]);
for (const at of [`/en${plain}`, `/ja${plain}`]) {
  await test(`${at}: 404, and never cached`, async () => {
    for (let i = 0; i < 2; i++) {
      const [status, cache] = await cached(at);
      assert.equal(status, 404);
      assert.notEqual(cache, "HIT");
    }
  });
}
await written("plain: the text changes, nothing purged", 1, "plain", "plain two", "none");
await isCached(`${plain}: still a HIT with its old text`, plain, [200, "HIT", "plain one"]);
await written("plain: its one URL purged", 1, "plain", "plain two", "one");
await isCached(`${plain}: MISS with the new text`, plain, [200, "MISS", "plain two"]);

// 6. The queue's consumer, as the form, for a page and a page kept across deploys (notes 2 and 4): a Japanese text
//    added, every language purged; then a Japanese text changed, Japanese purged alone; then every language again
for (const [page, id] of [["notes", 2], ["kept", 4]]) {
  const [en, ja] = [`/en/checks/${page}/${id}`, `/ja/checks/${page}/${id}`];
  await written(`${page} ${id}: the English text is written`, id, "en", "one", "every");
  await cached(en);
  await cached(ja);
  await test(`${en} a HIT and ${ja} a cached 404`, async () => {
    assert.equal((await cached(en))[1], "HIT");
    assert.deepEqual((await cached(ja)).slice(0, 2), [404, "HIT"]);
  });
  await queued("the Japanese text is added, every language purged", id, "ja", "一", "every");
  await isCached(`${ja}: the cached 404 is gone: 200 MISS with the text`, ja, [200, "MISS", "一"]);
  await isCached(`${en}: purged too: MISS`, en, [200, "MISS", "one"]);
  await test(`${ja} and ${en}: HIT again`, async () => {
    for (const at of [ja, en]) assert.equal((await cached(at))[1], "HIT", at);
  });
  await written(`${page} ${id}: the English text changes, nothing purged`, id, "en", "two", "none");
  await queued("the Japanese text changes, Japanese purged alone", id, "ja", "二", "one");
  await isCached(`${ja}: MISS with its new text`, ja, [200, "MISS", "二"]);
  await isCached(`${en}: still a HIT, with its old text (the purge of Japanese left it)`, en, [200, "HIT", "one"]);
  await queued("the English text is written again, every language purged", id, "en", "three", "every");
  await isCached(`${en}: MISS with its new text`, en, [200, "MISS", "three"]);
  await isCached(`${ja}: MISS too, with its text`, ja, [200, "MISS", "二"]);
}

// What the forms below send and get
const field = (tag) => `<input type="hidden" name="hermet-lang" value="${tag}">`;
/** The pairs of a form as they are sent: a name can be there twice, and one whose value is null has no "=". */
const encoded = (pairs) => pairs.map(([name, value]) => (value === null ? name : `${name}=${encodeURIComponent(value)}`)).join("&");
const sendForm = (at, pairs, { cookies, referer } = {}) => request(at, {
  body: encoded(pairs),
  headers: { origin: B, "content-type": "application/x-www-form-urlencoded", cookie: cookies, referer: referer && B + referer },
});
const goesTo = ({ status, headers }, to) => assert.deepEqual([status, headers.location], [303, to]);
const refused = ({ status, headers }) => assert.deepEqual([status, headers.location], [400, undefined]);

// 7. The form in the language of its page
const contact = (...pairs) => sendForm("/checks/contact", pairs);
/** The page is written in `tag`: <html lang>, the field in the form, the part and the Island, and the Island's language. */
function inLanguage(body, tag, other) {
  includes(body, `<html lang="${tag}"`, `<p class="where">${tag}</p>`);
  assert.equal(count(body, field(tag)), 3);
  excludes(body, field(other));
}
for (const [tag, other] of [["en", "ja"], ["ja", "en"]]) {
  await test(`/${tag}/checks/contact: the field in ${tag} in the form, the part and the Island`, async () => {
    const { status, body } = await request(`/${tag}/checks/contact`);
    assert.equal(status, 200);
    inLanguage(body, tag, other);
  });
}
await test("ja, accepted: 303 to the Japanese thanks page", async () => goesTo(await contact(["hermet-lang", "ja"], ["name", "Aki"]), "/ja/checks/thanks"));
await test("/ja/checks/thanks: in Japanese", async () => includes((await request("/ja/checks/thanks")).body, "送信しました"));
await test("en, accepted: 303 to the English thanks page", async () => goesTo(await contact(["name", "Aki"], ["hermet-lang", "en"]), "/en/checks/thanks"));
await test("ja, no name: 422 in Japanese, with the Japanese reason", async () => {
  const { status, body } = await contact(["hermet-lang", "ja"], ["name", ""]);
  assert.equal(status, 422);
  inLanguage(body, "ja", "en");
  includes(body, "お名前を入力してください。");
});
await test("ja, a name too long: 422 with the Japanese reason and what was sent", async () => {
  const { status, body } = await contact(["hermet-lang", "ja"], ["name", "あ".repeat(21)]);
  assert.equal(status, 422);
  includes(body, "20文字以内で入力してください。", "あ".repeat(21));
});
await test("en, no name: 422 in English, with Hermet's English reason", async () => {
  const { status, body } = await contact(["hermet-lang", "en"], ["name", ""]);
  assert.equal(status, 422);
  inLanguage(body, "en", "ja");
  includes(body, "This field is required.");
});
const AKI = ["name", "Aki"];
for (const [why, ...pairs] of [
  ["missing", AKI],
  ["empty", ["hermet-lang", ""], AKI],
  ["empty, without =", ["hermet-lang", null], AKI],
  ["twice", ["hermet-lang", "ja"], ["hermet-lang", "ja"], AKI],
  ["twice, two languages", ["hermet-lang", "ja"], AKI, ["hermet-lang", "en"]],
  ["not a language of the site", ["hermet-lang", "fr"], AKI],
  ["not as Hermet writes it", ["hermet-lang", "JA"], AKI],
  ["a URL's prefix", ["hermet-lang", "/ja"], AKI],
]) {
  await test(`the field ${why}: 400, and the handler is not called`, async () => refused(await contact(...pairs)));
}

// 8. An Island of another language type on a page a form shows again
const noIsland = (name) => test(`/checks/island-calls: ${name}`, async () => {
  const { status, body } = await request("/checks/island-calls");
  assert.deepEqual([status, body], [200, "0"]);
});
await noIsland("no Island called yet");
await test("/checks/mixed: 500, the page is not shown", async () => {
  const { status, body } = await sendForm("/checks/mixed", [["hermet-lang", "ja"]]);
  assert.equal(status, 500);
  excludes(body, 'class="where"');
});
await noIsland("neither Island was called, the first one included");

// 9. The field where no language is known
const noLanguage = (show) => sendForm("/checks/no-language", [["show", show]]);
await test("a form without the language shows a page with the field: 500", async () => {
  const { status, body } = await noLanguage("page");
  assert.equal(status, 500);
  excludes(body, "hermet-lang");
});
await test("a form without the language renders the field, then redirects: the 303 is left as it is", async () => goesTo(await noLanguage("redirect"), "/en/checks/thanks"));
await test("a page shown again whose Island writes the field: 422, the Island fails, and its placeholder is kept", async () => {
  const { status, body } = await noLanguage("island");
  assert.equal(status, 422);
  includes(body, 'data-island="bare"');
  excludes(body, 'class="where"', "hermet-lang");
});
await test("an API that renders the field: 200 as it is, without the field", async () => {
  const { status, body } = await request("/checks/no-language");
  assert.equal(status, 200);
  includes(body, 'class=\\"part\\"');
  excludes(body, "hermet-lang");
});

// 10. The login by email
const [LOGIN, SESSION] = ["__Host-hermet-login", "__Host-hermet-session"];
const mails = () => mailsIn(path.join(SITE, ".hermet", "dev", "default", "mail", "MAIL"));
function codeOf(mail) {
  const found = mail?.text.match(/^\d{6}$/gm) ?? [];
  return found.length === 1 ? found[0] : undefined;
}
const cookieOf = ({ cookies }, name) => (cookies.get(name)?.value ? `${name}=${cookies.get(name).value}` : undefined);

/** The first form: the answer, the request's cookie, and the newest email, if one was sent. */
async function ask(address, lang, { at = "/checks/login", next } = {}) {
  const before = mails().length;
  const answer = await sendForm(at, [["email", address], ...(lang ? [["hermet-lang", lang]] : []), ...(next ? [["next", next]] : [])]);
  const mail = mails().slice(before).at(-1);
  return { answer, request: cookieOf(answer, LOGIN), mail, code: codeOf(mail) };
}
const sendCode = (code, lang, cookies, at = "/checks/login/code") => sendForm(at, [["code", code ?? ""], ...(lang ? [["hermet-lang", lang]] : [])], { cookies });
/** The answer shows a page: its status, in the language, with the texts. */
function shows({ status, body }, expected, lang, ...texts) {
  assert.equal(status, expected);
  includes(body, `<html lang="${lang}"`, ...texts);
}
const LANGUAGE_REFUSED = [["missing"], ["twice", ["hermet-lang", "ja"], ["hermet-lang", "en"]], ["not a language of the site", ["hermet-lang", "fr"]]];

await test("fresh local storage: no email kept yet", () => assert.equal(mails().length, 0));
// A guest is sent to the login page in the language of the page they opened
for (const [opened, to] of [
  ["/ja/checks/account", "/ja/checks/login?next=/ja/checks/account"], ["/en/checks/account", "/en/checks/login?next=/en/checks/account"],
  ["/checks/help", "/en/checks/login?next=/checks/help"],
]) {
  await test(`a guest at ${opened}: 302 to ${to}`, async () => {
    const { status, headers } = await request(opened);
    assert.deepEqual([status, headers.location], [302, to]);
  });
}
await test("/ja/checks/login: in Japanese, with the field in the form", async () => shows(await request("/ja/checks/login"), 200, "ja", "login ja", field("ja")));
// A form for members: the login page in the language of the page it was sent from, or the default language's
await test("a guest sends a form for members from /ja/checks/contact: 303 to the Japanese login page", async () => {
  goesTo(await sendForm("/checks/members", [["x", "1"]], { referer: "/ja/checks/contact" }), "/ja/checks/login?next=/ja/checks/contact");
});
await test("the same without a Referer: 303 to the default language's login page", async () => goesTo(await sendForm("/checks/members", [["x", "1"]]), "/en/checks/login?next=/"));

// The field of the language, refused before an email is sent: six times, one more than the codes an address may have in an
// hour, and the address can still ask for its code
for (const [why, ...pairs] of [...LANGUAGE_REFUSED, ...LANGUAGE_REFUSED]) {
  await test(`the address form, the field ${why}: 400, no email, no request`, async () => {
    const before = mails().length;
    const answer = await sendForm("/checks/login", [["email", "ann@example.com"], ...pairs]);
    refused(answer);
    assert.ok(!answer.cookies.has(LOGIN));
    assert.equal(mails().length, before);
  });
}
await test("ja, not an address: 422 in Japanese with what was typed, no email", async () => {
  const { answer, mail } = await ask("ann at example", "ja");
  shows(answer, 422, "ja", "not an address ja", 'value="ann at example"', field("ja"));
  assert.equal(mail, undefined);
});

// In Japanese, then a code in English, then the right code in Japanese without next: the account page in Japanese
const ann = await ask("ann@example.com", "ja");
await test("ja, an address: 303 to the Japanese code page, and the email in Japanese", () => {
  goesTo(ann.answer, "/ja/checks/login/code");
  assert.ok(ann.request && ann.code);
  assert.equal(ann.mail.subject, "code ja");
});
await test("/ja/checks/login/code: in Japanese", async () => shows(await request("/ja/checks/login/code"), 200, "ja", "code ja"));
const wrong = String((Number(ann.code ?? 0) + 1) % 1_000_000).padStart(6, "0");
// Six answers whose field is refused: none is counted (five wrong codes would end the request)
for (const [why, ...pairs] of [...LANGUAGE_REFUSED, ...LANGUAGE_REFUSED]) {
  await test(`the code form, the field ${why}: 400, not counted`, async () => {
    const answer = await sendForm("/checks/login/code", [["code", wrong], ...pairs], { cookies: ann.request });
    refused(answer);
    assert.ok(!answer.cookies.has(SESSION));
  });
}
await test("en, a wrong code: 422 in the code form's language, English", async () => {
  const answer = await sendCode(wrong, "en", ann.request);
  shows(answer, 422, "en", "wrong en");
  assert.ok(!answer.cookies.has(SESSION));
});
let entered = await sendCode(ann.code, "ja", ann.request);
await test("ja, the right code, no next: 303 to the account page in Japanese, with a session", () => {
  goesTo(entered, "/ja/checks/account");
  assert.ok(entered.cookies.has(SESSION));
});
await test("/ja/checks/account with the session: 200 in Japanese", async () => {
  const { status, body } = await request("/ja/checks/account", { headers: { cookie: cookieOf(entered, SESSION) } });
  assert.equal(status, 200);
  includes(body, "account ja");
});
await test("the same code again: 422, gone, in Japanese", async () => {
  const { status, body } = await sendCode(ann.code, "ja", ann.request);
  assert.equal(status, 422);
  includes(body, "gone ja");
});

// next in another language than the forms': kept as it was sent
const ben = await ask("ben@example.com", "en", { next: "/ja/checks/account" });
await test("en, with next in Japanese: 303 to the English code page, the email in English", () => {
  goesTo(ben.answer, "/en/checks/login/code");
  assert.equal(ben.mail?.subject, "code en");
});
await test("en, the right code: 303 to next as it was sent, in Japanese", async () => {
  const answer = await sendCode(ben.code, "en", ben.request);
  goesTo(answer, "/ja/checks/account");
  assert.ok(answer.cookies.has(SESSION));
});
// next at its path only
const cai = await ask("cai@example.com", "ja", { next: "/checks/help" });
entered = await sendCode(cai.code, "ja", cai.request);
await test("ja, next at its path only: 303 back to it, without a language", () => {
  goesTo(entered, "/checks/help");
  assert.ok(entered.cookies.has(SESSION));
});
await test("/checks/help with the session: 200", async () => {
  const { status, body } = await request("/checks/help", { headers: { cookie: cookieOf(entered, SESSION) } });
  assert.equal(status, 200);
  includes(body, "help");
});

// Without with_locale: the login page in the language of its URL, the rest in the default language
const PLAIN = "/checks/plain-login";
await test("/ja/checks/plain-login: written in Japanese, the language of its URL", async () => {
  const answer = await request(`/ja${PLAIN}`);
  shows(answer, 200, "ja");
  excludes(answer.body, "hermet-lang");
});
await test("without with_locale, not an address: 422 in the default language, English", async () => {
  const { answer, mail } = await ask("dee at example", undefined, { at: PLAIN });
  shows(answer, 422, "en", "not an address");
  assert.equal(mail, undefined);
});
const dee = await ask("dee@example.com", undefined, { at: PLAIN });
await test("without with_locale, an address: 303 to the default language's code page, the email of the flow", () => {
  goesTo(dee.answer, `/en${PLAIN}/code`);
  assert.equal(dee.mail?.subject, "code plain");
});
await test("without with_locale, a wrong code: 422 in English", async () => {
  shows(await sendCode(dee.code === "000000" ? "111111" : "000000", undefined, dee.request, `${PLAIN}/code`), 422, "en", "refused");
});
await test("without with_locale, the right code: 303 to the default language's account page", async () => {
  const answer = await sendCode(dee.code, undefined, dee.request, `${PLAIN}/code`);
  goesTo(answer, "/en/checks/account");
  assert.ok(answer.cookies.has(SESSION));
});
