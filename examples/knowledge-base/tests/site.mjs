// What the tests of the knowledge base share.
import assert from "node:assert/strict";
import { Jar, client } from "../../../scripts/site-test.mjs";

export const SAME = { "sec-fetch-site": "same-origin" };

/** A page from the Shared Renderer's cache: in production Cloudflare's, under hermet dev its local stand-in. */
export const fromCache = ({ headers }) => assert.equal(headers["x-hermet-shared-renderer-cache"], "HIT");

/**
 * The shared HTML of a page, and the fragments its Server Islands sent, by name. (The Patcher's own script in <head>
 * mentions <hermet-patch> in a comment: the page is split at a real fragment.)
 */
export function split({ body }) {
  const patches = Object.fromEntries([...body.matchAll(/<hermet-patch for="([^"]+)"[^>]*>(.*?)<hermet-end>/gs)].map((match) => [match[1], match[2]]));
  return { shared: body.split("<hermet-patch for=")[0], patches };
}

export function site(base) {
  const send = client(base);
  return {
    send,
    /** The cookies of a user who has logged in. */
    async login(name) {
      const jar = new Jar();
      const { status } = await send("/login", { form: { name, next: "/" }, jar });
      if (status !== 303) throw new Error(`logging in as ${name}: ${status}`);
      return jar;
    },
    /** Sends the posting form. */
    post: (jar, title, body, { summary = "A summary.", tags = "cache", headers } = {}) =>
      send("/posts/new", { form: { title, summary, body, tags }, jar, headers }),
    /** The rows of the user's CSV, without its first line. */
    async csvRows(jar) {
      const { status, body } = await send("/my/posts.csv", { headers: SAME, jar });
      assert.equal(status, 200, "/my/posts.csv");
      return body.split("\r\n").slice(1).filter(Boolean);
    },
  };
}
