// hermet dev: a local stand-in for one D1 database. A Durable Object with SQLite storage (workerd's own) answers the
// requests of workerd's D1 binding: POST /query or /execute with one { sql, params } or a list of them (a batch runs
// in one transaction), answered per statement as { success, results, meta }.
// POST /apply { sql, record: { sql, params } } is the hermet CLI's: a migration file and the record of it, together or not at all.
// POST /file (the body is SQL text, any number of statements) is the hermet CLI's too (hermet dev d1 --file): all of it or none.
import { DurableObject } from "cloudflare:workers";

// What Wrangler's local D1 says for SQL with no statement in it (workerd's SQLite words it differently)
const NOTHING = "No SQL statements detected.";

export class Database extends DurableObject {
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
          this.ctx.storage.sql.exec(sql);
          this.ctx.storage.sql.exec(record.sql, ...record.params);
        });
        return Response.json({ success: true });
      }
      if (url.pathname === "/file") {
        const sql = this.ctx.storage.sql;
        const before = sql.exec("SELECT total_changes() AS n").one().n;
        const text = await request.text();
        this.ctx.storage.transactionSync(() => {
          sql.exec(text);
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
