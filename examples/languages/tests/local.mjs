// The languages sample served by hermet dev (nothing reaches Cloudflare):
//   hermet build && sh ../../scripts/with-hermet-dev.sh 8812 /en default node tests/local.mjs 8812
//   hermet build --mode local-checks && printf 'CHECKS_WEBHOOK_SECRET=whsec_local_test\n' > .dev.vars \
//     && sh ../../scripts/with-hermet-dev.sh 8812 /checks/api local-checks node tests/local.mjs 8812 local-checks
// The WebSocket client is the one of examples/websocket-checks (tests/ws.mjs there).
//
// Mode default:
//  1. Each generated page is at the URL of each of its languages, with its lang, and the top page of each language
//  2. A post is at the URLs of the languages it was written in only: /ja/posts/b and /en/posts/c are 404
//  3. A path without a language goes to the visitor's language among those the post was written in, and is a 404
//     when it was written in none; the redirect is private, no-store, and varies on Accept-Language. A path with a /
//     at its end first goes to the path without it (308), as on every site
//  4. The page rendered on request is in each language, with its Server Island in the language of the page
//  5. The page marked .unlocalized() is at its path only
//  6. The sitemap lists the URLs that were written. A generated page has its canonical URL, and names the languages it
//     was written in (hreflang, x-default) when they are more than one
//  7. The folder of Markdown (content/docs/en/, content/docs/ja/): each page at the URL of its language, with its lang,
//     its links and its navigation in that language; a page one language has not is a 404 in it; a path without a
//     language goes to a language the folder has the page in (308 first for a / at its end), and a path under the
//     folder that no language has is a 404
// Mode local-checks: an API, a webhook and a WebSocket route answer at the URLs they have without languages, and at
// no language's path
import assert from "node:assert/strict";
import { createHmac } from "node:crypto";
import { test } from "node:test";
import { client, excludes, includes, seconds } from "../../../scripts/site-test.mjs";
import { Client, check, same } from "../../websocket-checks/tests/ws.mjs";

const HOST = `127.0.0.1:${process.argv[2] ?? 8812}`;
const B = `http://${HOST}`;
const send = client(B);
const answers = (name, status, path) => test(name, async () => assert.equal((await send(path)).status, status));
/** A path without a language: the answer's status, and where it sends a visitor who asks for `language`. */
async function redirect(path, language) {
  const { status, headers } = await send(path, { headers: { "accept-language": language } });
  return { status, location: headers.location?.replace(B, ""), headers };
}
const goes = (name, path, language, status, to) => test(name, async () => {
  const answer = await redirect(path, language);
  assert.deepEqual([answer.status, answer.location], [status, to]);
});

if (process.argv[3] === "local-checks") await localChecks();
else await site();

async function site() {
  // 1. Generated pages, in each language
  for (const [path, lang, text] of [["/en", "en", "Posts"], ["/ja", "ja", "投稿"], ["/en/posts/a", "en", "Hello"], ["/ja/posts/a", "ja", "こんにちは"], ["/en/posts/b", "en", "Only in English"], ["/ja/posts/c", "ja", "日本語だけ"]]) {
    await test(`${path}: 200, lang=${lang}`, async () => {
      const { status, body } = await send(path);
      assert.equal(status, 200);
      includes(body, `<html lang="${lang}"`, text);
    });
  }
  await test("the English top page links to /en/hello in English", async () => includes((await send("/en")).body, '<a href="/en/hello">Hello</a>'));
  const { body: homeJa } = await send("/ja");
  await test("the Japanese top page lists the posts written in Japanese only", () => {
    includes(homeJa, "/ja/posts/a", "/ja/posts/c");
    excludes(homeJa, "posts/b");
  });
  await test("the Japanese top page links to /ja/hello in Japanese", () => {
    includes(homeJa, '<a href="/ja/hello">こんにちは</a>');
    excludes(homeJa, "Hello");
  });

  // 2. No translation: a 404, and no page of another language in its place
  for (const path of ["/ja/posts/b", "/en/posts/c", "/en/posts/zzz"]) {
    await test(`${path}: 404`, async () => {
      const { status, body } = await send(path);
      assert.equal(status, 404);
      excludes(body, "<html");
    });
  }

  // 3. A path without a language
  for (const [path, language, to] of [
    ["/posts/a", "ja", "/ja/posts/a"], ["/posts/a", "en-US,en;q=0.9", "/en/posts/a"], ["/posts/a", "fr", "/en/posts/a"],
    ["/posts/b", "ja", "/en/posts/b"], ["/posts/c", "en", "/ja/posts/c"], ["/", "ja-JP,ja;q=0.9", "/ja"],
  ]) {
    await goes(`${path} with Accept-Language ${language}: 302 to ${to}`, path, language, 302, to);
  }
  await test("the redirect is the visitor's: private, no-store, and it varies on Accept-Language", async () => {
    const { headers } = await redirect("/posts/b", "ja");
    assert.equal(headers["cache-control"], "private, no-store");
    assert.equal(headers.vary?.toLowerCase(), "accept-language");
  });
  await goes("/posts/a/: 308 to /posts/a, as on every site, before its language is chosen", "/posts/a/", "ja", 308, "/posts/a");
  await goes("a post written in no language: 404, with no redirect", "/posts/zzz", "ja", 404, undefined);

  // 4. Rendered on request, with a Server Island in the page's language
  for (const [path, lang, texts, absent] of [
    ["/en/hello", "en", ["Hello", "<p>This copy is at <code>/en/hello</code>.</p>", "Welcome, visitor."], []],
    ["/ja/hello", "ja", ["こんにちは", "<p>このページは <code>/ja/hello</code> にあります。</p>", "ようこそ。"], ["This copy is at"]],
  ]) {
    await test(`${path}: 200 in ${lang}, at its own URL, with the Island in ${lang}`, async () => {
      const { status, body } = await send(path);
      assert.equal(status, 200);
      includes(body, `<html lang="${lang}"`, ...texts);
      excludes(body, ...absent);
    });
  }
  await goes("/hello: 302 to /ja/hello", "/hello", "ja", 302, "/ja/hello");

  // 5. One page at its path only
  await test("/status: 200, and /en/status, /ja/status: 404", async () => {
    for (const [path, status] of [["/status", 200], ["/en/status", 404], ["/ja/status", 404]]) assert.equal((await send(path)).status, status, path);
  });

  // 6. The sitemap
  const listed = [...(await send("/sitemap.xml")).body.matchAll(/<loc>https:\/\/languages\.example([^<]*)<\/loc>/g)].map((match) => match[1]);
  await test("sitemap.xml lists the URLs that were written", () => assert.deepEqual(listed.toSorted(), [
    "/en", "/ja", "/en/posts/a", "/ja/posts/a", "/en/posts/b", "/ja/posts/c",
    "/en/docs/", "/en/docs/start/", "/en/docs/english-only/", "/ja/docs/", "/ja/docs/start/", "/ja/docs/japanese-only/",
  ].sort()));
  // ... and in each page's <head>: its own canonical URL, and the languages it was written in
  const headLinks = async (path) => {
    const head = (await send(path)).body.split("</head>")[0];
    return {
      canonical: [...head.matchAll(/<link rel="canonical" href="https:\/\/languages\.example([^"]*)">/g)].map((match) => match[1]),
      languages: [...head.matchAll(/<link rel="alternate" hreflang="([^"]*)" href="https:\/\/languages\.example([^"]*)">/g)].map((match) => [match[1], match[2]]),
    };
  };
  for (const [en, ja] of [["/en", "/ja"], ["/en/posts/a", "/ja/posts/a"], ["/en/docs/", "/ja/docs/"], ["/en/docs/start/", "/ja/docs/start/"]]) {
    for (const path of [en, ja]) {
      const links = await headLinks(path);
      await test(`${path}: canonical is itself, and hreflang en, ja and x-default (the English page)`, () => assert.deepEqual(links, { canonical: [path], languages: [["en", en], ["ja", ja], ["x-default", en]] }));
      await test(`${path}: each URL it names is in the sitemap`, () => {
        for (const [, url] of links.languages) assert.ok(listed.includes(url), url);
      });
    }
  }
  for (const path of ["/en/posts/b", "/ja/posts/c", "/en/docs/english-only/", "/ja/docs/japanese-only/"]) {
    await test(`${path}: written in one language, so canonical and no hreflang`, async () => assert.deepEqual(await headLinks(path), { canonical: [path], languages: [] }));
  }
  await test("/en/hello, rendered on request: canonical and no hreflang", async () => assert.deepEqual(await headLinks("/en/hello"), { canonical: ["/en/hello"], languages: [] }));

  // 7. The folder of Markdown in both languages
  for (const [path, lang, title] of [
    ["/en/docs/", "en", "Documentation"], ["/en/docs/start/", "en", "Getting started"], ["/en/docs/english-only/", "en", "Notes in English only"],
    ["/ja/docs/", "ja", "ドキュメント"], ["/ja/docs/start/", "ja", "はじめに"], ["/ja/docs/japanese-only/", "ja", "日本語だけのメモ"],
  ]) {
    await test(`${path}: 200, lang=${lang} dir=ltr, ${title}`, async () => {
      const { status, body } = await send(path);
      assert.equal(status, 200);
      includes(body, `<html lang="${lang}" dir="ltr">`, `<title>${title}</title>`);
    });
  }
  const { body: startJa } = await send("/ja/docs/start/");
  await test("a relative link is to the page of the same language", () => includes(startJa, '<a href="/ja/docs/">ドキュメント</a>', '<a href="/ja/docs/japanese-only/">日本語だけのメモ</a>'));
  await test("{nav} has the pages of the page's language only", () => {
    includes(startJa, '<a href="/ja/docs/start/" aria-current="page">はじめに</a>');
    excludes(startJa.split("</head>")[1], "/en/docs/");
  });
  await test("a link by its path to another language, with its heading", async () => includes((await send("/ja/docs/")).body, '<a href="/en/docs/start/#c-install">/en/docs/start/</a>'));
  // (with a / at its end, a URL no file answers goes first to the path without it, as on every site)
  for (const path of ["/ja/docs/english-only", "/en/docs/japanese-only", "/en/docs/none"]) await answers(`${path}: 404`, 404, path);
  for (const [path, language, to] of [
    ["/docs/start", "ja", "/ja/docs/start/"], ["/docs/start", "en-US,en;q=0.9", "/en/docs/start/"], ["/docs/start", "fr", "/en/docs/start/"],
    ["/docs", "ja", "/ja/docs/"], ["/docs/english-only", "ja", "/en/docs/english-only/"], ["/docs/japanese-only", "en", "/ja/docs/japanese-only/"],
  ]) {
    await test(`${path} with Accept-Language ${language}: 302 to ${to}`, async () => {
      const { status, location, headers } = await redirect(path, language);
      assert.deepEqual([status, location, headers["cache-control"]], [302, to, "private, no-store"]);
    });
  }
  await goes("/docs/start/: 308 to /docs/start first, as on every site", "/docs/start/", "ja", 308, "/docs/start");
  await goes("a page of the folder in no language: 404, with no redirect", "/docs/none", "ja", 404, undefined);
}

async function localChecks() {
  // The API: at its path, and at no language's path
  await test("the API answers at /checks/api", async () => {
    const { status, body } = await send("/checks/api?q=x");
    assert.equal(status, 200);
    assert.deepEqual(JSON.parse(body), { route: "api", q: "x" });
  });
  await answers("... and not at /en/checks/api", 404, "/en/checks/api?q=x");
  // The webhook: a signed event is taken at its path
  const payload = JSON.stringify({ id: "evt_1" });
  const t = seconds();
  const signature = `t=${t},v1=${createHmac("sha256", "whsec_local_test").update(`${t}.${payload}`).digest("hex")}`;
  const hook = (name, path, sent, ...statuses) => test(name, async () => {
    const { status } = await send(path, { body: payload, headers: { "content-type": "application/json", "stripe-signature": sent } });
    assert.ok(statuses.includes(status), `${status}`);
  });
  await hook("the webhook takes a signed event at /checks/webhook", "/checks/webhook", signature, 200);
  await hook("... refuses one without a signature", "/checks/webhook", undefined, 400, 401);
  await hook("... and is not at /ja/checks/webhook", "/ja/checks/webhook", signature, 404, 405);
  // The WebSocket route
  const connection = await Client.connect(HOST, "/checks/rooms/one/ws");
  await check("the WebSocket route answers the handshake at its path: 101", connection.status === 101, connection.head);
  let got = await connection.line();
  await check("... and the room opens", same(got, { kind: "hello", room: "echo" }), got);
  connection.say("hi");
  got = await connection.line();
  await check("... and answers", same(got, { kind: "heard", text: "hi" }), got);
  await connection.close();
  const other = await Client.connect(HOST, "/ja/checks/rooms/one/ws");
  await check("... and not at /ja/checks/rooms/one/ws", other.status === 404, other.head);
}
