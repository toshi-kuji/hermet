// The property `shared-html` of security/model.json: nothing of a visitor is in the HTML that is shared, and each sees
// themselves alone.
//   1. The checks of shared-page.mjs on the Worker hermet build made: all of them pass
//   2. The same checks on Workers that are broken on purpose (BREAKS of worker.mjs): the ones named here fail. A check that
//      passes there does not see what it is for, and this run fails
//
// Usage (in examples/access-checks, after hermet build): node tests/shared.mjs
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { sharedPage } from "./shared-page.mjs";
import { BREAKS, done, is, jwk, pair, root, start } from "./worker.mjs";

// What must see each of them
const SEEN_BY = {
  "The Shared Renderer writes the person who asks into the shared HTML": ["the shared HTML names no one", "30 at once on a kept copy: the shared HTML names no one", "and names no one, in the HTML, the headers or what a copy is kept under"],
  "The cache is in front of the Gate": ["the same copy, for owner@example.com", "the page without a token, with the copy there", "30 at once on a kept copy: each sees themselves"],
  "People who ask at the same time are mixed up": ["30 at once on a kept copy: each sees themselves", "30 at once with no copy yet: each sees themselves"],
};

const keys = await pair(), key = await jwk(keys, "a");
async function run(port, broken, is) {
  const w = await start(port, broken);
  try {
    await w.keys([key]);
    await sharedPage(w, keys, is);
  } catch (e) {
    console.error(w.log().slice(-2000));
    throw e;
  } finally {
    await w.stop();
  }
}

await run(8811, undefined, is);
const { check } = JSON.parse(readFileSync(join(root, "../../security/model.json"), "utf8")).properties.find(({ id }) => id === "shared-html");
is("the broken Workers are the ones security/model.json names, each with the checks that must see it", [BREAKS, Object.keys(SEEN_BY)], [check.broken, check.broken]);
for (const [i, broken] of BREAKS.entries()) {
  const failed = [];
  await run(8821 + 10 * i, broken, (what, got, want) => { if (JSON.stringify(got) !== JSON.stringify(want)) failed.push(what); });
  is(`broken on purpose: ${broken}. The checks see it`, SEEN_BY[broken].filter((what) => !failed.includes(what)), []);
  console.log(failed.map((what) => `       failed there: ${what}`).join("\n"));
}
done();
