// Review and publishing, on the sample served by hermet dev with local storage: run it with `sh tests/local.sh`
// (node tests/publishing.mjs [base URL], with KB_EDITOR the editor's name there). Not for the public demo: it writes
// sessions, posts and an article. The local run also fills the review queue.
//  1. A writer sends a post: it is submitted, and no page or search shows it
//  2. Only the editor gets the review page and the approval form: a guest, a writer and a sample author are refused
//     (the page and the form both send a guest to log in and answer the others 403, from the Gate)
//  3. The editor's review page: the post is in the Island's fragment, and not in the shared HTML
//  4. Approval publishes at once: the article page, the list, the tag's page and the search show it (the pages were
//     cached before the approval, so this also checks the purge); the author's CSV says published
//  5. Approving again changes nothing; an ID that is not one is 400
//  6. Rejecting: what it leaves alone; and on fresh local storage the author's and the site's limits, and the pages of
//     the queue
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import https from "node:https";
import path from "node:path";
import { test } from "node:test";
import { baseUrl, excludes, hermetDev, includes, seconds, wait } from "../../../scripts/site-test.mjs";
import { SAME, fromCache, site, split } from "./site.mjs";

const base = baseUrl("http://127.0.0.1:8790");
const { send, login, csvRows, post: sendPost } = site(base);
const SITE = path.join(import.meta.dirname, "..");
// Give this script its own local counter so the browser and posting checks can share one Worker.
const fresh = base === process.env.KB_FRESH_BASE && base === "http://127.0.0.1:8790";
const post = (jar, title, body, options) => sendPost(jar, title, body, { headers: fresh ? { "cf-connecting-ip": "192.0.2.4" } : {}, ...options });

const EDITOR = process.env.KB_EDITOR;
if (!EDITOR) throw new Error("set KB_EDITOR to the editor's name (tests/local.sh sets it for the local run)");
const mark = randomBytes(5).toString("hex");
const title = `Publishing check ${mark}`;
// A tag of this run alone. The tag's page shows the newest two articles in its shared HTML, and articles of one day are
// ordered by slug: with one tag for every run, a new article was among the two only by the luck of its slug, and this
// check failed more often the more runs a day had. With its own tag the page is 404 before the approval (cached) and
// has the article after it
const tag = `check-${mark}`;
/** The titles the search finds. */
async function search(words) {
  const { status, body } = await send(`/api/search?${new URLSearchParams({ q: words })}`, { headers: SAME });
  assert.equal(status, 200, "/api/search");
  return JSON.parse(body).results.map((result) => result.title);
}
const reject = (jar, id, { page = 1, confirm = "yes" } = {}) => send("/review/reject", { form: { id, page, ...(confirm !== null && { confirm }) }, jar });
const approve = (jar, id) => send("/review/approve", { form: { id }, jar });
const reviewList = async (page) => split(await send(page ? `/review?page=${page}` : "/review", { jar: editor })).patches.review ?? "";

// 1. A writer sends a post
const [writer, alice] = [await login("nori"), await login("alice")];
const body = `The body of the check post.\n\nA second paragraph. <b>${mark}</b> & text`;
const escaped = `The body of the check post.\n\nA second paragraph. &lt;b&gt;${mark}&lt;/b&gt; &amp; text`;
const submitted = await post(writer, title, body, { summary: "A post sent by tests/publishing.mjs.", tags: tag });
let rows = await csvRows(writer);
await test("the writer's post is saved and submitted", () => {
  assert.deepEqual([submitted.status, submitted.headers.location], [303, "/posts/saved"]);
  assert.equal(rows.length, 1);
  includes(rows[0], `,${title},submitted,,`);
});
// Put the list and the tag's page in the cache before the approval
for (const page of ["/", `/tags/${tag}`]) {
  await send(page);
  await send(page);
}
await test("before approval: not on the list (a cached page), not on its tag's page, not found by the search", async () => {
  const home = await send("/");
  excludes(home.body, mark);
  fromCache(home);
  excludes((await send(`/tags/${tag}`)).body, mark);
  assert.deepEqual(await search(mark), []);
});

// 2. Who gets the review page and the approval form
await test("a guest is sent to the login page from /review", async () => {
  const { status, headers } = await send("/review");
  assert.equal(status, 302);
  assert.match(headers.location, /^\/login\?next=/);
});
await test("a writer and a sample author get 403 on /review", async () => {
  for (const jar of [writer, alice]) assert.equal((await send("/review", { jar })).status, 403);
});
await test("the approval form sends a guest to the login page, to come back to the page the form was on", async () => {
  const { status, headers } = await send("/review/approve", { form: { id: "1" }, headers: { referer: `${base}/review` } });
  assert.deepEqual([status, headers.location], [303, "/login?next=/review"]);
});
await test("the approval form: 403 for a writer and a sample author (the Gate, before the handler)", async () => {
  for (const jar of [writer, alice]) assert.equal((await approve(jar, "1")).status, 403);
});
await test("a guest who sends the wrong content type is still sent to log in, not answered 415 (who may send it is decided first)", async () => {
  const { status, headers } = await send("/review/approve", { body: "id=1", headers: { origin: base, "content-type": "text/plain" } });
  assert.deepEqual([status, headers.location], [303, "/login?next=/"]);
});

// 3. The editor's review page
const editor = await login(EDITOR);
const review = await send("/review", { jar: editor });
const { shared, patches } = split(review);
const { review: fragment = "", header = "" } = patches;
const postId = fragment.match(new RegExp(`data-post="(\\d+)">\\s*<p class="row-title">${RegExp.escape(title)}`))?.[1] ?? "0";
await test("the editor's review page: the post is in the Island's fragment, with its approval form, and not in the shared HTML", () => {
  assert.equal(review.status, 200);
  assert.notEqual(postId, "0");
  includes(fragment, 'action="/review/approve"');
  excludes(shared, mark);
});
await test("the editor sees the whole body as text before the two decisions", () => {
  excludes(review.body, body);
  includes(fragment, escaped);
  includes(fragment.slice(fragment.indexOf(escaped)), 'action="/review/approve"', 'action="/review/reject"');
});
await test("the header gives the editor the Review link, and no New post", () => {
  includes(header, 'href="/review"');
  excludes(header, "/posts/new");
});
await test("the header shows the fixed (editor) display field", () => includes(header, "<strong>(editor)</strong>"));
// On hermet dev (tests/local.sh, and CI) this must run: a missing admin.json is a failure, not a skip
if (base.startsWith("http://127.0.0.1:")) {
  const admin = JSON.parse(readFileSync(path.join(SITE, ".hermet/dev/default/admin.json"), "utf8"));
  // The cookie is tag.sessionID.keyNumber.expiry.MAC; the KV key is session:<sessionID>
  const parts = (editor.get("__Host-hermet-session") ?? "").split(".");
  await test("the editor's session cookie has its five parts (tag, session ID, key number, expiry, MAC)", () => assert.equal(parts.length, 5));
  await test("the editor session stored in KV holds (editor) and never EDITOR_NAME", async () => {
    const stored = await new Promise((resolve, reject) => {
      https.get({ host: "127.0.0.1", port: admin.port, path: `/kv/SESSIONS/session:${parts[1]}`, ca: admin.certificate, headers: { "x-hermet-dev-token": admin.token }, timeout: 5000 }, (response) => {
        let text = "";
        response.on("data", (chunk) => (text += chunk));
        response.on("end", () => (response.statusCode === 200 ? resolve(text) : reject(new Error(`session KV returned HTTP ${response.statusCode}`))));
      }).on("error", reject);
    });
    assert.equal(Object.fromEntries(JSON.parse(stored).values).name, "(editor)");
    excludes(stored, EDITOR);
  });
}
await test("the review fragment renders the confirmation checkbox and post-specific button labels", () => {
  includes(fragment, `id="reject-confirm-${postId}"`, 'name="confirm"', 'value="yes"', "required", 'autocomplete="off"', `for="reject-confirm-${postId}"`,
    `aria-label="Approve ${title}"`, `aria-label="Reject and delete ${title}"`);
});
await test("rejecting without confirm=yes returns 400 and leaves the submission in /review and the writer CSV", async () => {
  for (const confirm of [null, "no"]) assert.equal((await reject(editor, postId, { confirm })).status, 400);
  includes(await reviewList(), mark);
  assert.deepEqual(await csvRows(writer), rows);
});
await test("the editor cannot send a post (the posting form is for writers)", async () => assert.equal((await post(editor, "By the editor", "x")).status, 403));

// 4. Approval publishes at once
await test("approval: 303 back to /review", async () => {
  const { status, headers } = await approve(editor, postId);
  assert.deepEqual([status, headers.location], [303, "/review"]);
});
rows = await csvRows(writer);
await test("the author's CSV says published, with the article's path (the title's words and the post's ID)", () => {
  includes(rows[0], `,${title},published,/articles/publishing-check-${mark}-`);
});
await test("the article page: 200, with the title, the body's two paragraphs, the author's name and the tag", async () => {
  // The CSV's fourth column is the article's path (/articles/<slug>)
  const { status, body } = await send(rows[0].split(",")[3]);
  assert.equal(status, 200);
  includes(body, title, "The body of the check post.", "A second paragraph.", "nori", `/tags/${tag}"`);
});
await test("the list and the tag's page, cached before, now show the article (purged by the tag)", async () => {
  // The purge: the cached list and tag page are rendered again. Give it a little time
  const shows = async (page) => (await send(page)).body.includes(mark);
  for (let i = 0; i < 15; i++) {
    if ((await shows("/")) && (await shows(`/tags/${tag}`))) return;
    await wait(2000);
  }
  assert.fail("not shown after 30 seconds");
});
await test("the search finds it", async () => assert.deepEqual(await search(mark), [title]));
await test("the review page no longer lists it", async () => excludes((await send("/review", { jar: editor })).body, mark));

// 5. Again, and a bad ID
await test("approving the same post again: 303, and still one article", async () => {
  assert.equal((await approve(editor, postId)).status, 303);
  assert.deepEqual(await search(mark), [title]);
});
await test("an ID that is not one: 400", async () => {
  for (const id of ["abc", ""]) assert.equal((await approve(editor, id)).status, 400);
});

// 6. A stale rejection must leave published posts and drafts alone.
await test("rejecting an invalid ID returns 400", async () => assert.equal((await reject(editor, "abc")).status, 400));
await test("an unconfirmed stale rejection returns 400", async () => assert.equal((await reject(editor, postId, { confirm: null })).status, 400));
await test("a published post stays in the CSV and on the site", async () => {
  assert.equal((await reject(editor, postId)).status, 303);
  assert.deepEqual(await csvRows(writer), rows);
  assert.deepEqual(await search(mark), [title]);
});
if (fresh) {
  await test("a draft stays in its author's CSV", async () => {
    const before = await csvRows(alice);
    assert.equal((await reject(editor, 4)).status, 303);
    assert.deepEqual(await csvRows(alice), before);
  });
  // Reach both storage limits without making hundreds of HTTP submissions. Keep the fixtures
  // before the real posts so the last page tests entries beyond the old first 100.
  const seed = (sql) => {
    const { status, output } = hermetDev(SITE, "d1", "DB", sql);
    if (status !== 0) throw new Error(output);
  };
  await test("the writer submits five posts", async () => {
    for (let i = 0; i < 5; i++) assert.equal((await post(writer, `Waiting ${i}`, "Pending body")).status, 303);
  });
  const waiting = (await csvRows(writer)).filter((row) => row.includes(",submitted,"));
  const target = waiting[0].split(",")[0];
  await test("the sixth submission reaches the author's limit", async () => {
    assert.equal(waiting.length, 5);
    includes((await post(writer, "Sixth", "Pending body")).body, "already have 5 drafts");
  });
  await test("only the editor can reject", async () => {
    const statuses = [];
    for (const jar of [undefined, writer, alice]) statuses.push((await reject(jar, target)).status);
    assert.deepEqual(statuses, [303, 403, 403]);
  });
  seed(`WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i < 500)
        INSERT INTO posts (id,author,title,status,updated_at)
        SELECT 1000+i,'fixture-${mark}','Test '||i,'submitted','2000-01-01' FROM n
        LIMIT (SELECT 500-count(*) FROM posts WHERE status <> 'published')`);
  const other = await login("newwriter");
  await test("the site stops at 500 unpublished posts", async () => {
    const { status, body } = await post(other, "One too many", "Pending body");
    assert.equal(status, 422);
    includes(body, "at most 500 drafts");
    assert.deepEqual(await csvRows(other), []);
  });
  const [first, second, last] = [await reviewList(1), await reviewList(2), await reviewList(25)];
  const ids = (list) => [...list.matchAll(/data-post="(\d+)"/g)].map((match) => match[1]);
  await test("two pages in stable order with links both ways", () => {
    assert.deepEqual([...ids(first), ...ids(second)], Array.from({ length: 40 }, (_, i) => String(1001 + i)));
    includes(first, 'href="/review?page=2">Next');
    includes(second, 'href="/review">Previous', 'href="/review?page=3">Next');
  });
  await test("the last page includes the writer's post and has no Next link", () => {
    assert.ok(ids(last).includes(target), `${ids(last)}`);
    includes(last, 'name="page" value="25"');
    excludes(last, ">Next</a>");
  });
  await test("rejection returns to the same page, removes the post and publishes nothing", async () => {
    const { status, headers } = await reject(editor, target, { page: 25 });
    assert.deepEqual([status, headers.location], [303, "/review?page=25"]);
    assert.ok(!ids(await reviewList(25)).includes(target));
    assert.equal((await csvRows(writer)).length, 5);
    assert.deepEqual(await search("Waiting"), []);
  });
  await test("repeated decisions cannot restore a rejected post", async () => {
    for (const decide of [reject, approve]) assert.equal((await decide(editor, target)).status, 303);
    assert.deepEqual(await search("Waiting"), []);
  });
  await test("a single rejection frees both slots", async () => {
    assert.equal((await post(writer, "Replacement", "Pending body")).status, 303);
    assert.equal((await post(other, "Still full", "Pending body")).status, 422);
  });
  seed(`DELETE FROM posts WHERE id BETWEEN 1001 AND 1500 AND author='fixture-${mark}' AND status='submitted'`);
  await test("an empty page after a decision has a way back", async () => includes(await reviewList(25), 'href="/review">First page'));

  // hermet dev counts in fixed minutes. Repeat with a fresh test IP if the clock rolled over.
  const minute = () => Math.floor(seconds() / 60);
  let statuses, past;
  for (let attempt = 0; attempt < 2; attempt++) {
    const headers = { "cf-connecting-ip": `192.0.2.${attempt + 1}` };
    const started = minute();
    statuses = [];
    for (let i = 0; i < 30; i++) statuses.push((await post(writer, "", "text", { headers })).status);
    past = await post(other, "New author", "text", { headers });
    if (started === minute()) break;
  }
  await test("the posting limit follows the IP across authors", async () => {
    assert.deepEqual(statuses, Array(30).fill(422));
    assert.deepEqual([past.status, past.headers["cache-control"]], [429, "no-store"]);
    assert.deepEqual(await csvRows(other), []);
  });
  await test("a different IP can post", async () => {
    assert.equal((await post(other, "New author", "text", { headers: { "cf-connecting-ip": "192.0.2.3" } })).status, 303);
  });
  for (const jar of [writer, other]) {
    for (const row of await csvRows(jar)) if (row.includes(",submitted,")) await reject(editor, row.split(",")[0]);
  }
}
