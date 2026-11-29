// Calls on a D1 database and what each gives, as text: the same Worker runs on wrangler dev and, by workerd alone, on
// hermet dev's stand-in (src/dev/d1.js), and run.sh compares the two. GET /run answers one line per call.
// Left out of the lines, because they differ by design or by run: meta.served_by, meta.duration, meta.size_after and
// the other timing fields (only whether duration is a number is kept).
const cell = (v) => (v instanceof ArrayBuffer || ArrayBuffer.isView(v) ? { bytes: [...new Uint8Array(v instanceof ArrayBuffer ? v : v.buffer)] } : Array.isArray(v) ? v.map(cell) : v && typeof v === "object" ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, cell(x)])) : v);
const meta = (m) => m && { changes: m.changes, last_row_id: m.last_row_id, changed_db: m.changed_db, rows_read: m.rows_read, rows_written: m.rows_written, duration: typeof m.duration };
const result = (r) => JSON.stringify({ success: r.success, results: cell(r.results), meta: meta(r.meta) });
const plain = (v) => JSON.stringify(cell(v));

export default {
  async fetch(request, env) {
    const db = env.DB;
    const lines = [];
    const step = async (name, run) => { try { lines.push(`${name} -> ${await run()}`); } catch (e) { lines.push(`${name} -> ERROR ${String(e.message).split("\n")[0]}`); } };
    const all = (name, sql, ...params) => step(name, async () => result(await db.prepare(sql).bind(...params).all()));
    const run = (name, sql, ...params) => step(name, async () => result(await db.prepare(sql).bind(...params).run()));

    await step("exec drop and create", async () => { const r = await db.exec("DROP TABLE IF EXISTS t\nDROP TABLE IF EXISTS u\nCREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE, n INTEGER, x REAL, b BLOB)\nCREATE TABLE u (id INTEGER PRIMARY KEY, t_id INTEGER NOT NULL REFERENCES t(id), note TEXT)"); return JSON.stringify({ count: r.count, duration: typeof r.duration }); });
    await run("insert one", "INSERT INTO t (name, n, x, b) VALUES (?, ?, ?, ?)", "a", 1, 1.5, new Uint8Array([0, 1, 2, 255]).buffer);
    await run("insert numbered params", "INSERT INTO t (name, n, x) VALUES (?2, ?1, ?1)", 2, "b");
    await run("insert null and unicode", "INSERT INTO t (name, n, x, b) VALUES (?, ?, ?, ?)", "é\u{1F600}", null, null, null);
    await all("insert returning", "INSERT INTO t (name, n) VALUES (?, ?), (?, ?) RETURNING id, name", "c", 3, "d", 4);
    await all("select all", "SELECT * FROM t ORDER BY id");
    await all("select none", "SELECT * FROM t WHERE id > 100");
    await all("select types", "SELECT 1 AS i, 1.0 AS whole_real, 0.5 AS r, 'x' AS s, NULL AS z, x'0102' AS blob, 9007199254740991 AS max_safe, 9007199254740993 AS past_safe, 1e300 AS big, -0.0 AS negative_zero");
    await all("true and false params", "SELECT ? AS t, ? AS f", true, false);
    await all("same column name twice", "SELECT 1 AS a, 2 AS a, 3 AS b");
    await all("pragma table_info", "PRAGMA table_info(t)");
    await all("update", "UPDATE t SET n = n + 10 WHERE n >= ?", 3);
    await all("delete", "DELETE FROM t WHERE name = ?", "d");
    await all("comment only", "-- nothing");
    await run("run a select", "SELECT id FROM t ORDER BY id");
    await step("first row", async () => plain(await db.prepare("SELECT id, name FROM t ORDER BY id").first()));
    await step("first column", async () => plain(await db.prepare("SELECT id, name FROM t ORDER BY id").first("name")));
    await step("first missing column", async () => plain(await db.prepare("SELECT id, name FROM t ORDER BY id").first("nope")));
    await step("first of none", async () => plain(await db.prepare("SELECT id FROM t WHERE id > 100").first()));
    await step("first column of none", async () => plain(await db.prepare("SELECT id FROM t WHERE id > 100").first("id")));
    await step("raw", async () => plain(await db.prepare("SELECT id, name, b FROM t ORDER BY id").raw()));
    await step("raw with column names", async () => plain(await db.prepare("SELECT id, name FROM t ORDER BY id").raw({ columnNames: true })));
    await step("raw same column name twice", async () => plain(await db.prepare("SELECT 1 AS a, 2 AS a").raw({ columnNames: true })));
    await step("raw of none with column names", async () => plain(await db.prepare("SELECT id, name FROM t WHERE id > 100").raw({ columnNames: true })));

    await all("syntax error", "SELEC 1");
    await all("no such table", "SELECT * FROM nope");
    await all("no such column", "SELECT nope FROM t");
    await run("unique broken", "INSERT INTO t (name) VALUES (?)", "a");
    await run("not null broken", "INSERT INTO t (name) VALUES (?)", null);
    await run("foreign key broken", "INSERT INTO u (t_id) VALUES (?)", 999);
    await all("too few params", "SELECT ? AS a, ? AS b", 1);
    await all("too many params", "SELECT ? AS a", 1, 2);
    await step("undefined param", async () => result(await db.prepare("SELECT ? AS a").bind(undefined).all()));
    await step("object param", async () => result(await db.prepare("SELECT ? AS a").bind({ a: 1 }).all()));
    await all("two statements in one prepare", "SELECT 1 AS a; SELECT 2 AS b");
    await all("begin", "BEGIN");
    await all("savepoint", "SAVEPOINT s");
    await all("empty", "");

    await step("batch", async () => (await db.batch([db.prepare("INSERT INTO t (name, n) VALUES (?, ?)").bind("e", 5), db.prepare("SELECT count(*) AS n FROM t"), db.prepare("UPDATE t SET n = 0 WHERE name = ?").bind("e")])).map(result).join(" ; "));
    await step("batch that fails at the second", async () => (await db.batch([db.prepare("INSERT INTO t (name) VALUES ('f')"), db.prepare("INSERT INTO t (name) VALUES ('a')"), db.prepare("INSERT INTO t (name) VALUES ('g')")])).map(result).join(" ; "));
    await all("after the failed batch (f and g are not there)", "SELECT name FROM t ORDER BY id");
    await step("empty batch", async () => plain(await db.batch([])));
    await step("exec two inserts", async () => JSON.stringify({ count: (await db.exec("INSERT INTO t (name) VALUES ('h')\nINSERT INTO t (name) VALUES ('i')")).count }));
    await step("exec that fails at the second line", async () => JSON.stringify({ count: (await db.exec("INSERT INTO t (name) VALUES ('j')\nINSERT INTO t (name) VALUES ('a')\nINSERT INTO t (name) VALUES ('k')")).count }));
    await all("after the failed exec", "SELECT name FROM t ORDER BY id");
    await run("foreign key kept", "INSERT INTO u (t_id, note) VALUES (1, 'ok')");
    await run("delete a row that is referred to", "DELETE FROM t WHERE id = 1");
    await all("pragma foreign_keys", "PRAGMA foreign_keys");
    await all("json functions", "SELECT json_extract('{\"a\":[1,2]}', '$.a[1]') AS v, json_group_array(name) AS names FROM (SELECT name FROM t ORDER BY id LIMIT 2)");
    await all("fts5 and math", "SELECT sqrt(16) AS root, typeof(sqlite_version()) AS version");
    await all("like is case-insensitive", "SELECT 'A' LIKE 'a' AS l, 'a' = 'A' AS e");
    await all("a table without rowid", "CREATE TABLE IF NOT EXISTS w (k TEXT PRIMARY KEY, v TEXT) WITHOUT ROWID");
    await all("upsert", "INSERT INTO w (k, v) VALUES ('k', '1') ON CONFLICT (k) DO UPDATE SET v = v || excluded.v RETURNING v");
    await all("upsert again", "INSERT INTO w (k, v) VALUES ('k', '2') ON CONFLICT (k) DO UPDATE SET v = v || excluded.v RETURNING v");
    await step("drop", async () => JSON.stringify({ count: (await db.exec("DROP TABLE u\nDROP TABLE t\nDROP TABLE w")).count }));
    return new Response(lines.join("\n") + "\n");
  },
};
