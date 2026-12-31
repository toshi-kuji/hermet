// The SQL of the example under "### Webhooks" in the repository's README parses in SQLite, against the tables of this
// sample (it is prepared, not run). It needs no server, so CI runs it on every pull request.
//
// Usage: node tests/readme-sql.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import test from "node:test";

const read = (file) => readFileSync(new URL(file, import.meta.url), "utf8").replace(/\r\n/g, "\n");

/** The text under a heading of level 3, up to the next heading of level 2 or 3. */
function section(markdown, title) {
  const heading = `\n### ${title}\n`;
  const at = markdown.indexOf(heading);
  assert.notEqual(at, -1, `the README has no section "${title}"`);
  return markdown.slice(at + heading.length).split(/^#{2,3} /m)[0];
}

test('the SQL of the README\'s "Webhooks" section parses in SQLite', () => {
  const part = section(read("../../../README.md"), "Webhooks");
  // The condition the example puts in its statements with format!
  const held = part.match(/let held = "([^"]+)"/)?.[1];
  assert.ok(held, "the example has no `let held`");
  const statements = [
    // In a Rust string, a backslash at the end of a line joins the lines
    ...[...part.matchAll(/prepare\((?:format!\()?"((?:[^"\\]|\\[\s\S])*)"/g)].map((m) => m[1].replace(/\\\n\s*/g, "").replace("{held}", held)),
    ...[...part.matchAll(/```sql\n([\s\S]*?)```/g)].map((m) => m[1].trim()),
  ];
  assert.ok(statements.length >= 6, `found ${statements.length} statements, and the example has 6`);

  const db = new DatabaseSync(":memory:");
  db.exec(read("../db/migrations/DB/0002_users.sql"));
  for (const sql of statements) assert.doesNotThrow(() => db.prepare(sql), sql);
});
