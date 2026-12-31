// SQL files on hermet dev's D1 stand-in (src/dev/d1.js): POST /file (hermet dev d1 --file) and POST /apply (a migration and
// its record). run.sh starts workerd and runs this file; it needs the socket "files" of config.capnp.
import assert from "node:assert/strict";
import test from "node:test";

const LIMIT = 100_000; // the most bytes of one statement
const post = async (path, body) => (await fetch(`http://127.0.0.1:8791${path}`, { method: "POST", body, signal: AbortSignal.timeout(60_000) })).json();
const file = (sql) => post("/file", sql);
const query = async (sql) => {
  const [answer] = [await post("/query", JSON.stringify({ sql }))].flat();
  assert.ok(answer.success, answer.error);
  return answer.results;
};
const loaded = async (sql) => {
  const answer = await file(sql);
  assert.equal(answer.success, true, answer.error);
  return answer;
};
const apply = (name, sql) => post("/apply", JSON.stringify({ sql, record: { sql: "INSERT INTO history (name) VALUES (?1)", params: [name] } }));
const tables = async (name) => (await query(`SELECT name FROM sqlite_master WHERE name = '${name}'`)).length;
// Inserts of about 1,000 bytes each: `count` of 200 is twice the limit of one statement
const inserts = (table, count) => Array.from({ length: count }, (_, i) => `INSERT INTO ${table} (id, v) VALUES (${i + 1}, '${"x".repeat(950)}');\n`).join("");

test("a file over the limit of one statement", async () => {
  const sql = "CREATE TABLE big (id INTEGER PRIMARY KEY, v TEXT);\n" + inserts("big", 200);
  assert.ok(sql.length > LIMIT);
  assert.equal((await loaded(sql)).changes, 200);
  assert.deepEqual(await query("SELECT count(*) AS n, min(length(v)) AS l FROM big"), [{ n: 200, l: 950 }]);
});

test("a file that fails at its last statement leaves nothing", async () => {
  const answer = await file("CREATE TABLE half (id INTEGER PRIMARY KEY, v TEXT);\n" + inserts("half", 200) + "INSERT INTO half (id) VALUES (1);\n");
  assert.equal(answer.success, false);
  assert.match(answer.error, /UNIQUE constraint failed: half\.id/);
  assert.equal(await tables("half"), 0);
});

test("a migration and its record: both or neither", async () => {
  await loaded("CREATE TABLE history (name TEXT PRIMARY KEY)");
  const create = "CREATE TABLE moved (id INTEGER PRIMARY KEY, v TEXT);\n";
  const failed = await apply("0001", create + inserts("moved", 200) + "INSERT INTO nowhere VALUES (1);\n");
  assert.equal(failed.success, false);
  assert.match(failed.error, /no such table: nowhere/);
  assert.equal(await tables("moved"), 0);
  assert.deepEqual(await query("SELECT name FROM history"), []);

  assert.deepEqual(await apply("0001", create + inserts("moved", 200)), { success: true });
  assert.deepEqual(await query("SELECT count(*) AS n FROM moved"), [{ n: 200 }]);
  assert.deepEqual(await query("SELECT name FROM history"), [{ name: "0001" }]);

  // The record fails (the name is there): the file's statements do not stay either
  assert.equal((await apply("0001", "CREATE TABLE unrecorded (id INTEGER)")).success, false);
  assert.equal(await tables("unrecorded"), 0);
});

test("a statement that gives rows runs to its last row", async () => {
  // The JSON of the second row is wrong: the SELECT fails only when that row is read
  const sql = (table) => `CREATE TABLE ${table} (v TEXT);
INSERT INTO ${table} VALUES ('{}'), ('bad');
SELECT json_extract(v, '$.name') FROM ${table};`;
  const answer = await file(sql("rows_file"));
  assert.equal(answer.success, false);
  assert.match(answer.error, /malformed JSON/);
  assert.equal(await tables("rows_file"), 0);

  const failed = await apply("rows", sql("rows_migration"));
  assert.equal(failed.success, false);
  assert.match(failed.error, /malformed JSON/);
  assert.equal(await tables("rows_migration"), 0);
  assert.deepEqual(await query("SELECT name FROM history WHERE name = 'rows'"), []);

  const returning = (table) => `CREATE TABLE ${table} (id INTEGER PRIMARY KEY);
INSERT INTO ${table} VALUES (1), (2), (3) RETURNING id;
ALTER TABLE ${table} ADD COLUMN v TEXT;`;
  assert.equal((await loaded(returning("returned"))).changes, 3);
  assert.deepEqual(await query("SELECT count(*) AS n FROM returned"), [{ n: 3 }]);
  assert.deepEqual(await apply("returning", returning("returned_migration")), { success: true });
  assert.deepEqual(await query("SELECT count(*) AS n FROM returned_migration"), [{ n: 3 }]);
});

test("a ; in a string, a quoted name or a comment", async () => {
  await loaded(`\uFEFF-- a comment; with 'one quote
/* another; "one */ CREATE TABLE "semi;colon" ("a;""b" TEXT, [c;d] TEXT, \`e;f\` TEXT); ;;
INSERT INTO "semi;colon" VALUES ('it''s; -- not a comment', '/* ; */', 'line
break;'); -- the end; of it
INSERT INTO "semi;colon" /* ; */ VALUES ('日本語;', '', x'3b') -- no ; at the end`);
  assert.deepEqual(await query(`SELECT "a;""b" AS a, [c;d] AS c, CAST(\`e;f\` AS TEXT) AS e FROM "semi;colon"`), [
    { a: "it's; -- not a comment", c: "/* ; */", e: "line\nbreak;" },
    { a: "日本語;", c: "", e: ";" },
  ]);
});

test("a trigger's body", async () => {
  await loaded(`CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER);
CREATE TABLE seen (what TEXT);
/* ; */ create /* ; */ trigger if not exists t_insert AFTER INSERT ON t WHEN new.n > 0
BEGIN
  INSERT INTO seen VALUES (CASE WHEN new.n > 1 THEN 'many;' ELSE 'one' END);
  INSERT INTO seen SELECT CASE new.n WHEN 1 THEN 'a' ELSE 'b' END; -- END;
END /* ; */ ;
CREATE TABLE trigger_like (id INTEGER);
CREATE TRIGGER "END" AFTER DELETE ON t BEGIN SELECT 1; INSERT INTO seen VALUES ('deleted'); END;
INSERT INTO t (n) VALUES (1), (2);
DELETE FROM t WHERE n = 2;`);
  assert.deepEqual((await query("SELECT what FROM seen")).map((row) => row.what), ["one", "a", "many;", "b", "deleted"]);
  assert.equal(await tables("trigger_like"), 1);
});

test("one statement at the limit, and over it", async () => {
  await loaded("CREATE TABLE edge (v TEXT)");
  const of = (bytes) => { const [head, tail] = ["INSERT INTO edge VALUES ('", "');"]; return head + "x".repeat(bytes - head.length - tail.length) + tail; };
  // The comments around a statement are not part of it
  const comment = `-- ${"c".repeat(LIMIT)}\n`;
  await loaded(comment + of(LIMIT) + comment);
  await loaded(comment + "DELETE FROM edge WHERE v = '' " + comment);
  const answer = await file("INSERT INTO edge VALUES ('before');\n" + of(LIMIT + 1));
  assert.equal(answer.success, false);
  assert.match(answer.error, /^statement too long: a statement of 100001 bytes is over D1's limit of 100000 bytes for one statement: INSERT INTO edge/);
  // Bytes, not characters
  assert.match((await file(`INSERT INTO edge VALUES ('${"あ".repeat(40_000)}')`)).error, /^statement too long/);
  assert.deepEqual(await query("SELECT count(*) AS n FROM edge"), [{ n: 1 }]);
});

test("a file with no statement, or with a transaction of its own, is refused as before", async () => {
  for (const sql of ["", "-- nothing;\n", "/* ; */ ;"]) assert.deepEqual(await file(sql), { success: false, error: "No SQL statements detected." }, JSON.stringify(sql));
  assert.match((await file("BEGIN; CREATE TABLE own (id INTEGER); COMMIT;")).error, /^To execute a transaction/);
  assert.equal(await tables("own"), 0);
});
