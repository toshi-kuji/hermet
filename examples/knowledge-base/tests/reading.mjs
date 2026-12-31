// HTTP checks of the knowledge base on a deployed Worker (stage 1).
// Usage: node tests/reading.mjs [base URL]   (default: the public demo)
// It logs in as the demo users alice, bob, carol and nobody-kb (each login writes a session to the Worker's KV); it writes
// nothing else. Expects the sample data of db/migrations/ and nothing more.
//  1. The list and an article: 200 from the Shared Renderer (shared HTML), the second request of each a HIT in its cache; an
//     unknown article: 404
//  1b. A tag's page: the cached HTML is the default view and is byte-for-byte the same whatever the query; the Island
//     registered with query("sort", "page") sends another view only when those two ask for one
//  2. The search API: the articles holding every word, case ignored, % matching itself, no words for spaces, 400 without
//     q, 403 from another site, private and no-store
//  3. The CSV: 401 for a guest; for each user only their own rows, as text/csv, saved as my-posts.csv, CRLF, quotes and
//     the formula guard; 403 from another site even with the session cookie; the header Island shows the CSV link
import assert from "node:assert/strict";
import { test } from "node:test";
import { baseUrl, count, excludes, includes } from "../../../scripts/site-test.mjs";
import { SAME, fromCache, site, split } from "./site.mjs";

const { send, login } = site(baseUrl("https://hermet-knowledge-base.zushi323.workers.dev"));
const cacheOf = ({ headers }) => headers["x-hermet-shared-renderer-cache"];
const answers = (name, status, path, options) => test(name, async () => assert.equal((await send(path, options)).status, status));

// Pages (shared HTML, cached)
// The first request may be a MISS or a HIT (an earlier run may have filled the cache); the second must be a HIT
for (const [round, caches] of [[1, ["MISS", "HIT"]], [2, ["HIT"]]]) {
  await test(`/ round ${round}: 200, 7 rows, header island, from the Shared Renderer cache (${caches.join(" or ")})`, async () => {
    const answer = await send("/");
    assert.equal(answer.status, 200);
    // 7 articles, and the search Island's template row
    assert.equal(count(answer.body, '<li class="row">'), 7 + 1);
    includes(answer.body, 'for="header"');
    assert.ok(caches.includes(cacheOf(answer)), cacheOf(answer));
  });
}
for (const [round, caches] of [[1, ["MISS", "HIT"]], [2, ["HIT"]]]) {
  await test(`article round ${round}: 200, title, 2 paragraphs, tags, from the Shared Renderer cache (${caches.join(" or ")})`, async () => {
    const answer = await send("/articles/purging-by-tag");
    assert.equal(answer.status, 200);
    includes(answer.body, "Purging cached pages by tag</h1>");
    assert.equal(count(answer.body, 'class="tag"'), 2);
    assert.ok(caches.includes(cacheOf(answer)), cacheOf(answer));
  });
}
await answers("unknown article: 404", 404, "/articles/no-such-article");

// A tag's pages: the Shared Renderer's HTML is the default view and is the same whatever the query; the Island gets sort and page
const titles = (html) => [...html.matchAll(/class="row-title"[^>]*>([^<]+)</g)].map((match) => match[1]);
await send("/tags/cache");
const tagPage = await send("/tags/cache");
const { shared: baseShared, patches: basePatches } = split(tagPage);
await test("/tags/cache: 200, a HIT, the default view (newest first, page 1) in the shared HTML, no Island sent for it", () => {
  assert.equal(tagPage.status, 200);
  fromCache(tagPage);
  assert.equal(tagPage.headers["cache-control"], "private, no-store");
  assert.deepEqual(titles(baseShared), ["Purging cached pages by tag", "Caching until the next deploy"]);
  assert.ok(!("articles" in basePatches));
  assert.ok("header" in basePatches);
});
/** `wanted`: the titles the Island sends, or null when it sends nothing. */
const tagView = (query, wanted, name, more = () => {}) => test(name, async () => {
  const answer = await send(`/tags/cache${query}`);
  assert.equal(answer.status, 200);
  fromCache(answer);
  const { shared, patches } = split(answer);
  assert.equal(shared, baseShared);
  assert.deepEqual("articles" in patches ? titles(patches.articles) : null, wanted);
  more(patches.articles);
});
await tagView("?sort=oldest", ["Shared HTML and Islands", "Caching until the next deploy"], "?sort=oldest: the same cached HTML, the Island sends the oldest two", (html) => {
  includes(html, 'href="/tags/cache?sort=oldest&amp;page=2"');
  excludes(html, ">Previous<");
});
await tagView("?page=2", ["Shared HTML and Islands"], "?page=2: the Island sends the third article, with Previous and no Next", (html) => {
  includes(html, 'href="/tags/cache"', ">Previous<");
  excludes(html, ">Next<");
});
await tagView("?sort=oldest&page=2", ["Purging cached pages by tag"], "?sort=oldest&page=2: both names reach the Island");
await tagView("?utm_source=mail&x=%zz", null, "a query the Island did not declare (one pair broken): the same cached HTML, no Island sent");
await tagView("?sort=newest&page=1", null, "the default view spelled out in the query: no Island sent");
await tagView("?sort=%zz&page=2&utm=%zz", ["Shared HTML and Islands"], "a broken sort is dropped alone: page 2 in the default order");
await tagView("?sort=%3Cscript%3Ealert(1)%3C/script%3E&page=abc", null, "values that are not understood are the default view: no Island sent, nothing echoed");
await tagView("?page=9", [], "a page past the end: a note and a link back, not an error", (html) => includes(html, "No articles on this page", 'href="/tags/cache"'));
await tagView("?sort=%zz&sort=oldest", null, "a name whose first pair is broken has no value: the second does not stand in (the default view, no Island sent)");
await tagView("?page=2&page=1", ["Shared HTML and Islands"], "a name twice: the first value");
for (const path of ["/tags/no-such-tag", "/tags/Cache", "/tags/100%25"]) await answers(`${path}: 404`, 404, path);
await test("an article's tags link to their pages", async () => {
  includes((await send("/articles/purging-by-tag")).body, 'class="tag" href="/tags/cache"', 'href="/tags/purge"');
});

// A required route value (RouteParams::require): there, not there, and asked for under a name the route does not have
await test("require: the right name, an article that exists: 200", async () => {
  const { status, body } = await send("/articles/forms-and-the-303");
  assert.equal(status, 200);
  includes(body, "Forms and the 303</h1>");
});
await answers("require: the right name, an article that does not exist: 404", 404, "/articles/no-such-article");
// The check route is only in the build of mode local-checks (KB_CHECKS=1 says the Worker under test is that build)
if (process.env.KB_CHECKS === "1") {
  await test("require: a load asking for a name its route does not have: 500 (not 404), no-store, nothing of the reason in the body", async () => {
    const { status, headers, body } = await send("/checks/route-param/1");
    assert.deepEqual([status, headers["cache-control"]], [500, "private, no-store"]);
    excludes(body, "slug", "route parameter");
  });
} else {
  await answers("the check route is not in the production build: 404", 404, "/checks/route-param/1");
}

// Search API
const search = (query, headers = SAME) => send(`/api/search${query}`, { headers });
const found = async (query) => {
  const { status, body } = await search(query);
  assert.equal(status, 200);
  return JSON.parse(body).results.map((result) => result.slug);
};
const cachePurge = await search("?q=cache%20purge");
await test("search 'cache purge': 200, JSON, no-store", () => {
  assert.deepEqual([cachePurge.status, cachePurge.headers["cache-control"]], [200, "private, no-store"]);
  includes(cachePurge.headers["content-type"], "application/json");
});
await test("search 'cache purge': the articles holding both words", () => {
  const { results, words } = JSON.parse(cachePurge.body);
  assert.deepEqual(results.map((result) => result.slug), ["purging-by-tag", "caching-until-the-next-deploy"]);
  assert.deepEqual(words, ["cache", "purge"]);
});
await test("search is case-insensitive ('CSV')", async () => assert.deepEqual(await found("?q=CSV"), ["downloads-for-one-user"]));
await test("'%' matches itself (one article mentions %)", async () => assert.deepEqual(await found("?q=%25"), ["search-with-a-get-api"]));
await test("no match: 200, empty", async () => assert.deepEqual(await found("?q=zzzz"), []));
await test("spaces only: 200, no words, no results", async () => {
  const { status, body } = await search("?q=%20%20");
  assert.equal(status, 200);
  assert.deepEqual(JSON.parse(body), { words: [], results: [] });
});
await answers("no q: 400", 400, "/api/search", { headers: SAME });
await answers("search from another site: 403", 403, "/api/search?q=cache", { headers: { "sec-fetch-site": "cross-site" } });

// CSV
await test("CSV as a guest: 401, no-store", async () => {
  const { status, headers } = await send("/my/posts.csv", { headers: SAME });
  assert.deepEqual([status, headers["cache-control"]], [401, "private, no-store"]);
});
const FIRST = "id,title,status,url,updated_at";
for (const [name, lines] of Object.entries({
  alice: [
    '4,"Layouts, frames, and the header Island",draft,,2026-11-27',
    "3,Where state lives,published,/articles/state-lives-on-the-server,2026-11-26",
    "2,Caching until the next deploy,published,/articles/caching-until-the-next-deploy,2026-11-06",
    "1,Shared HTML and Islands,published,/articles/shared-html-and-islands,2026-11-02",
  ],
  bob: [
    '7,"Why ""same origin"" matters for GET APIs",submitted,,2026-11-25',
    "6,Forms and the 303,published,/articles/forms-and-the-303,2026-11-14",
    "5,Purging cached pages by tag,published,/articles/purging-by-tag,2026-11-10",
  ],
  carol: [
    `10,"'-- notes on webhooks, to sort out",draft,,2026-11-28`,
    "9,Downloads for one user,published,/articles/downloads-for-one-user,2026-11-22",
    "8,Searching with a GET API,published,/articles/search-with-a-get-api,2026-11-18",
  ],
  "nobody-kb": [],
})) {
  let jar;
  await test(`login ${name}: 303`, async () => (jar = await login(name)));
  await test(`CSV ${name}: 200, text/csv, attachment, only own rows, CRLF`, async () => {
    const { status, headers, body } = await send("/my/posts.csv", { headers: SAME, jar });
    assert.deepEqual([status, headers["content-type"]], [200, "text/csv; charset=utf-8"]);
    includes(headers["content-disposition"], 'attachment; filename="my-posts.csv"');
    assert.deepEqual(body.split("\r\n"), [FIRST, ...lines, ""]);
  });
  if (name === "alice") {
    await answers("CSV from another site, with alice's cookie: 403", 403, "/my/posts.csv", { headers: { "sec-fetch-site": "cross-site" }, jar });
    await test("header island for alice: name and CSV link", async () => {
      includes((await send("/", { jar })).body, "Logged in as <strong>alice</strong>", 'href="/my/posts.csv"');
    });
  }
}
