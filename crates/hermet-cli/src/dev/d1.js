// hermet dev: a local stand-in for one D1 database. A Durable Object with SQLite storage (workerd's own) answers the
// requests of workerd's D1 binding: POST /query or /execute with one { sql, params } or a list of them (a batch runs
// in one transaction), answered per statement as { success, results, meta }.
// POST /apply { sql, record: { sql, params } } is the hermet CLI's: a migration file and the record of it, together or not at all.
// POST /file (the body is SQL text, any number of statements) is the hermet CLI's too (hermet dev d1 --file): all of it or none.
import { DurableObject } from "cloudflare:workers";

// What Wrangler's local D1 says for SQL with no statement in it (workerd's SQLite words it differently)
const NOTHING = "No SQL statements detected.";

// The most bytes of one statement, as on D1. workerd's SQLite applies it to the text of each sql.exec() call
const STATEMENT_MAX = 100_000;

// The statements of an SQL file, each with its ";" and without the comments between them. A ";" in a string, a quoted name, a
// comment or a trigger's body does not end one. A trigger ends at "; END ;", the rule of SQLite's sqlite3_complete().
function statements(text) {
  const found = [];
  let start = 0; // the statement's first token
  let end = 0; // the end of its latest token
  let words = []; // the first tokens of the statement: enough to know CREATE TRIGGER
  let last = ["", ""]; // its latest two tokens
  const isTrigger = () => /^(EXPLAIN (QUERY PLAN )?)?CREATE (TEMP |TEMPORARY )?TRIGGER\b/.test(words.join(" "));
  const after = (mark, from) => { const at = text.indexOf(mark, from); return at < 0 ? text.length : at + mark.length; };
  const word = /[\w$\u0080-\uffff]+/y;
  for (let at = 0; at < text.length; ) {
    const c = text[at];
    if (" \t\n\f\r\ufeff".includes(c)) { at += 1; continue; }
    if (text.startsWith("--", at)) { at = after("\n", at); continue; }
    if (text.startsWith("/*", at)) { at = after("*/", at + 2); continue; }
    if (words.length === 0) start = at;
    let token = c;
    word.lastIndex = at;
    if (c === "'" || c === '"' || c === "`") at = after(c, at + 1);
    else if (c === "[") at = after("]", at);
    else if (word.test(text)) { token = text.slice(at, word.lastIndex).toUpperCase(); at = word.lastIndex; }
    else at += 1;
    if (token === ";" && (!isTrigger() || (last[0] === ";" && last[1] === "END"))) {
      if (words.length > 0) found.push(text.slice(start, at));
      words = [];
      last = ["", ""];
      continue;
    }
    if (words.length < 6) words.push(token);
    last = [last[1], token];
    end = at;
  }
  if (words.length > 0) found.push(text.slice(start, end));
  return found;
}

export class Database extends DurableObject {
  // Runs an SQL file, one statement at a time: the limit is on a statement, not on the file. Call it in a transaction.
  runFile(text) {
    const found = statements(text);
    // No statement at all: SQLite's own answer
    for (const sql of found.length > 0 ? found : [text]) {
      const bytes = new TextEncoder().encode(sql).length;
      if (bytes > STATEMENT_MAX) throw new Error(`statement too long: a statement of ${bytes} bytes is over D1's limit of ${STATEMENT_MAX} bytes for one statement: ${sql.slice(0, 60)}...`);
      // Read every row: a statement that gives rows runs only as far as they are read, and an error can come at a later one
      for (const _row of this.ctx.storage.sql.exec(sql).raw()) { /* not used */ }
    }
  }

  run(query, format) {
    const sql = this.ctx.storage.sql;
    const before = sql.exec("SELECT total_changes() AS n").one().n;
    const start = performance.now();
    // A byte array arrives as a list of numbers
    const params = (query.params ?? []).map((p) => (Array.isArray(p) ? new Uint8Array(p).buffer : p));
    const cursor = sql.exec(query.sql, ...params);
    const columns = cursor.columnNames;
    const rows = [...cursor.raw()].map((row) => row.map((v) => (v instanceof ArrayBuffer ? Array.from(new Uint8Array(v)) : v)));
    const after = sql.exec("SELECT total_changes() AS n, last_insert_rowid() AS id").one();
    const duration = performance.now() - start;
    // "NONE" (what run() asks for) gets the rows all the same, as Wrangler's local D1 gives them
    const results = format === "ROWS_AND_COLUMNS" ? { columns, rows } : rows.map((row) => Object.fromEntries(columns.map((name, i) => [name, row[i]])));
    return {
      success: true,
      results,
      meta: { served_by: "hermet-dev.db", duration, changes: after.n - before, last_row_id: after.id, changed_db: cursor.rowsWritten > 0, size_after: sql.databaseSize, rows_read: cursor.rowsRead, rows_written: cursor.rowsWritten },
    };
  }

  async fetch(request) {
    const url = new URL(request.url);
    if (request.method !== "POST") return new Response(null, { status: 405 });
    try {
      if (url.pathname === "/apply") {
        const { sql, record } = await request.json();
        this.ctx.storage.transactionSync(() => {
          this.runFile(sql);
          this.ctx.storage.sql.exec(record.sql, ...record.params);
        });
        return Response.json({ success: true });
      }
      if (url.pathname === "/file") {
        const sql = this.ctx.storage.sql;
        const before = sql.exec("SELECT total_changes() AS n").one().n;
        const text = await request.text();
        this.ctx.storage.transactionSync(() => {
          this.runFile(text);
        });
        return Response.json({ success: true, changes: sql.exec("SELECT total_changes() AS n").one().n - before });
      }
      if (url.pathname !== "/query" && url.pathname !== "/execute") return new Response(null, { status: 404 });
      let queries = await request.json();
      if (!Array.isArray(queries)) queries = [queries];
      if (queries.length === 0) return Response.json({ success: false, error: NOTHING });
      const format = url.searchParams.get("resultsFormat") ?? "ARRAY_OF_OBJECTS";
      return Response.json(this.ctx.storage.transactionSync(() => queries.map((query) => this.run(query, format))));
    } catch (e) {
      const message = String(e?.message ?? e);
      return Response.json({ success: false, error: message.startsWith("SQL code did not contain a statement") ? NOTHING : message });
    }
  }
}

export default {
  fetch: (request, env) => env.DATABASE.get(env.DATABASE.idFromName("database")).fetch(request),
};
