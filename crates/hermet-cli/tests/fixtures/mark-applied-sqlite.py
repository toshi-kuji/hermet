#!/usr/bin/env python3
"""Writes mark-applied-sqlite.json: what a real SQLite keeps in sqlite_master after the first k files of a set of
migration files, for k from 0 to all of them. The unit test of `hermet d1 migrate --mark-applied` (src/d1.rs) reads it:
a database that holds what all the files leave must be accepted, and one that holds less must be refused.
Run it again after adding a case, or after a sample's migration files change (their text is copied into the json):
    python3 tests/fixtures/mark-applied-sqlite.py   (needs Python's sqlite3 only)."""
import json, os, sqlite3

CASES = {
    "a column added later": [
        "CREATE TABLE products (id TEXT PRIMARY KEY, name TEXT NOT NULL);\nCREATE INDEX products_name ON products (name);",
        "INSERT INTO products VALUES ('1', 'tea');",
        "ALTER TABLE products ADD COLUMN sold_out_purged_at INTEGER NOT NULL DEFAULT 0;",
    ],
    "a column added, then dropped": [
        "CREATE TABLE products (id TEXT PRIMARY KEY, name TEXT NOT NULL);",
        "ALTER TABLE products ADD COLUMN sold_out_purged_at INTEGER NOT NULL DEFAULT 0;",
        "ALTER TABLE products DROP COLUMN sold_out_purged_at;",
    ],
    "a column renamed later (it has an index)": [
        "CREATE TABLE products (id TEXT PRIMARY KEY);\nCREATE INDEX products_id ON products (id);",
        "ALTER TABLE products RENAME COLUMN id TO code;",
    ],
    "a column added, then renamed": [
        "CREATE TABLE notes (id INTEGER PRIMARY KEY);",
        "ALTER TABLE notes ADD COLUMN body TEXT;",
        "ALTER TABLE notes RENAME COLUMN body TO text;",
    ],
    "a column added, then another renamed": [
        "CREATE TABLE notes (id INTEGER PRIMARY KEY, title TEXT);",
        "ALTER TABLE notes ADD COLUMN body TEXT;",
        "ALTER TABLE notes RENAME COLUMN title TO heading;",
    ],
    "a column dropped later": [
        "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT, draft TEXT);",
        "ALTER TABLE notes DROP COLUMN draft;",
    ],
    "a table renamed later (it has an index)": [
        "CREATE TABLE a (x TEXT);\nCREATE INDEX a_x ON a (x);",
        "ALTER TABLE a RENAME TO b;",
    ],
    "a table renamed, then given a column": [
        "CREATE TABLE a (x TEXT);",
        "ALTER TABLE a RENAME TO b;",
        "ALTER TABLE b ADD COLUMN y TEXT;",
    ],
    "a table renamed, then dropped": [
        "CREATE TABLE a (x TEXT);",
        "ALTER TABLE a RENAME TO b;",
        "DROP TABLE b;",
    ],
    "a table renamed, and its old name made again": [
        "CREATE TABLE a (x TEXT);",
        "ALTER TABLE a RENAME TO b;",
        "CREATE TABLE a (y INTEGER);",
    ],
    "a table made again (new table, copy, drop, rename)": [
        "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT);\nCREATE INDEX notes_body ON notes (body);",
        "CREATE TABLE notes_new (id INTEGER PRIMARY KEY, body TEXT NOT NULL);\nINSERT INTO notes_new SELECT id, body FROM notes;\nDROP TABLE notes;\nALTER TABLE notes_new RENAME TO notes;",
    ],
    "a table and its index dropped later": [
        "CREATE TABLE posts (id INTEGER PRIMARY KEY);\nCREATE TABLE post_inputs (id INTEGER PRIMARY KEY, at INTEGER);\nCREATE INDEX post_inputs_by_time ON post_inputs (at);",
        "DROP TABLE post_inputs;",
    ],
    "an index dropped later": [
        "CREATE TABLE posts (id INTEGER PRIMARY KEY, slug TEXT);\nCREATE INDEX posts_by_slug ON posts (slug);",
        "DROP INDEX posts_by_slug;",
    ],
    "an index dropped and made again as unique": [
        "CREATE TABLE posts (id INTEGER PRIMARY KEY, slug TEXT);\nCREATE INDEX posts_by_slug ON posts (slug);",
        "DROP INDEX posts_by_slug;\nCREATE UNIQUE INDEX posts_by_slug ON posts (slug);",
    ],
    "a table dropped and made again under its name": [
        "CREATE TABLE cache (k TEXT PRIMARY KEY, v TEXT);",
        "DROP TABLE cache;\nCREATE TABLE cache (k TEXT PRIMARY KEY, v BLOB, at INTEGER);",
    ],
    "a default that differs only inside its quotes": [
        "CREATE TABLE t (a TEXT DEFAULT 'a, b');",
        "DROP TABLE t;\nCREATE TABLE t (a TEXT DEFAULT 'a,b');",
    ],
    "a trigger named like a table": [
        "CREATE TABLE log (x TEXT);\nCREATE TRIGGER items AFTER INSERT ON log BEGIN SELECT 1; END;",
        "CREATE TABLE items (id INTEGER PRIMARY KEY);",
        "ALTER TABLE items ADD COLUMN name TEXT;",
    ],
}

# The samples' own migration files, as they are in the repository (the shop adds a column and drops it again; the
# knowledge base makes two tables and drops them)
HERE = os.path.dirname(os.path.abspath(__file__))
for sample in ["shop", "knowledge-base", "law"]:
    folder = os.path.join(HERE, "../../../../examples", sample, "db/migrations/DB")
    CASES[f"examples/{sample}"] = [open(os.path.join(folder, f), encoding="utf-8").read() for f in sorted(os.listdir(folder)) if f.endswith(".sql")]


def state(files):
    con = sqlite3.connect(":memory:")
    for sql in files:
        con.executescript(sql)
    return [list(r) for r in con.execute("SELECT name, sql FROM sqlite_master WHERE type IN ('table', 'index') AND sql IS NOT NULL ORDER BY rowid")]

out = [{"name": name, "files": files, "states": [state(files[:k]) for k in range(len(files) + 1)]} for name, files in CASES.items()]
path = os.path.join(HERE, "mark-applied-sqlite.json")
with open(path, "w") as f:
    json.dump({"sqlite": sqlite3.sqlite_version, "cases": out}, f, indent=1, ensure_ascii=False)
    f.write("\n")
print(f"{len(out)} cases, SQLite {sqlite3.sqlite_version} -> {path}")
