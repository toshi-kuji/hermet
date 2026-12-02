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
    # What others refer to is renamed: SQLite rewrites the REFERENCES of the tables that refer to it (#54)
    "a table that others refer to is renamed": [
        "CREATE TABLE a (id INTEGER PRIMARY KEY);\nCREATE TABLE child (id INTEGER PRIMARY KEY, a_id INTEGER REFERENCES a(id), other INT REFERENCES  a , FOREIGN KEY (a_id) REFERENCES a (id) ON DELETE CASCADE);\nCREATE INDEX child_a ON child (a_id);",
        "ALTER TABLE a RENAME TO b;",
    ],
    "a table that others refer to is renamed twice, to a name with a space": [
        "CREATE TABLE a (id INTEGER PRIMARY KEY);\nCREATE TABLE child (a_id INTEGER REFERENCES a(id));",
        "ALTER TABLE a RENAME TO b;",
        "ALTER TABLE b RENAME TO \"c d\";",
    ],
    "a column that others refer to is renamed": [
        "CREATE TABLE a (id INTEGER PRIMARY KEY, n INT);\nCREATE TABLE child (a_id INTEGER REFERENCES a(id), FOREIGN KEY (a_id) REFERENCES a(id));\nCREATE TABLE other (a_id INTEGER REFERENCES a);",
        "ALTER TABLE a RENAME COLUMN n TO m;",
        "ALTER TABLE a RENAME COLUMN id TO code;",
    ],
    "a table that refers to itself is renamed": [
        "CREATE TABLE node (id INTEGER PRIMARY KEY, up INTEGER REFERENCES node(id));",
        "ALTER TABLE node RENAME TO nodes;",
    ],
    "targets written with quotes, and the word inside a default": [
        "CREATE TABLE a (id INTEGER PRIMARY KEY);\nCREATE TABLE child (x REFERENCES \"a\"(\"id\"), y REFERENCES [a], z REFERENCES `a`(id), t TEXT DEFAULT 'REFERENCES a(id)', u references A(ID));",
        "ALTER TABLE a RENAME TO b;",
    ],
    "a referred-to table made again (new table, copy, drop, rename)": [
        "CREATE TABLE notes (id INTEGER PRIMARY KEY);\nCREATE TABLE child (n INTEGER REFERENCES notes(id));",
        "CREATE TABLE notes_new (id INTEGER PRIMARY KEY, body TEXT);\nINSERT INTO notes_new SELECT id, NULL FROM notes;\nDROP TABLE notes;\nALTER TABLE notes_new RENAME TO notes;",
    ],
    "a table made after the one it refers to was renamed": [
        "CREATE TABLE a (id INTEGER PRIMARY KEY);",
        "ALTER TABLE a RENAME TO b;\nCREATE TABLE child (x REFERENCES b(id));",
        "ALTER TABLE b RENAME TO c;",
    ],
    "a table that others refer to is renamed away and back": [
        "CREATE TABLE a (id INTEGER PRIMARY KEY);\nCREATE TABLE child (x REFERENCES a(id));",
        "ALTER TABLE a RENAME TO tmp;",
        "ALTER TABLE tmp RENAME TO a;",
    ],
    "a column renamed and renamed back": [
        "CREATE TABLE a (id INTEGER PRIMARY KEY);\nCREATE TABLE child (x REFERENCES a(id));",
        "ALTER TABLE a RENAME COLUMN id TO tmp;",
        "ALTER TABLE a RENAME COLUMN tmp TO id;",
    ],
    "targets in single quotes": [
        "CREATE TABLE a (id INTEGER PRIMARY KEY);\nCREATE TABLE child (x REFERENCES 'a'(id), y REFERENCES 'a'('id'));\nCREATE TABLE other (z REFERENCES a('id'));",
        "ALTER TABLE a RENAME TO b;",
        "ALTER TABLE b RENAME COLUMN id TO code;",
    ],
    "an INSTEAD OF trigger on a view dropped later": [
        "CREATE TABLE a (id INTEGER PRIMARY KEY);\nCREATE VIEW v AS SELECT id FROM a;\nCREATE TRIGGER v_insert INSTEAD OF INSERT ON v BEGIN SELECT 1; END;",
        "DROP VIEW v;",
    ],
    # Names (2026-12-03): the word ON inside a quoted name, and names in single quotes
    "a trigger on a column whose name holds the word on, its table dropped later": [
        "CREATE TABLE notes (id INTEGER PRIMARY KEY, \"posted on date\" TEXT);\nCREATE TABLE kept (x TEXT);\nCREATE TRIGGER notes_dated AFTER UPDATE OF \"posted on date\" ON notes BEGIN SELECT 1; END;",
        "DROP TABLE notes;",
    ],
    "an index whose name holds the word on, its table renamed later": [
        "CREATE TABLE notes (id INTEGER PRIMARY KEY, d TEXT);\nCREATE INDEX \"notes on d\" ON notes (d);\nCREATE INDEX [by on] ON [notes] (id);",
        "ALTER TABLE notes RENAME TO pages;",
        "DROP TABLE pages;",
    ],
    "unquoted names that end in the letters on, or in references": [
        "CREATE TABLE notes (id INTEGER PRIMARY KEY, 項目on TEXT, price$on INT);\nCREATE TABLE kept (x TEXT);\nCREATE TRIGGER notes_changed AFTER UPDATE OF 項目on, price$on ON notes BEGIN SELECT 1; END;\nCREATE TABLE 親 (id INTEGER PRIMARY KEY);\nCREATE TABLE 子 (x INT, 親references INT REFERENCES 親(id));",
        "ALTER TABLE 親 RENAME TO 親2;",
        "DROP TABLE notes;",
    ],
    "names in single quotes": [
        "CREATE TABLE 'q t' (x TEXT);\nCREATE INDEX 'q i' ON 'q t' (x);\nCREATE VIEW 'summary' AS SELECT 1;\nCREATE TRIGGER 'q added' AFTER INSERT ON 'q t' BEGIN SELECT 1; END;",
        "DROP VIEW 'summary';\nALTER TABLE 'q t' RENAME TO 'r t';",
        "DROP TABLE 'r t';",
    ],
    "a trigger named like a table that is dropped": [
        "CREATE TABLE legacy (x TEXT);\nCREATE TABLE other (y TEXT);\nCREATE TRIGGER legacy AFTER INSERT ON other BEGIN SELECT 1; END;",
        "DROP TABLE legacy;",
        "DROP TRIGGER legacy;",
    ],
    # Views, triggers and virtual tables: looked for by name
    "a view, a trigger and a full-text table": [
        "CREATE TABLE posts (id INTEGER PRIMARY KEY, body TEXT);",
        "CREATE VIEW recent AS SELECT id FROM posts;",
        "CREATE TRIGGER posts_added AFTER INSERT ON posts BEGIN UPDATE posts SET body = CASE WHEN body IS NULL THEN '' ELSE body END WHERE id = new.id; SELECT 1; END;\nCREATE TABLE after_trigger (x TEXT);",
        "CREATE VIRTUAL TABLE posts_fts USING fts5(body);",
    ],
    "a view and a trigger dropped later": [
        "CREATE TABLE posts (id INTEGER PRIMARY KEY);\nCREATE VIEW recent AS SELECT id FROM posts;\nCREATE TRIGGER posts_added AFTER INSERT ON posts BEGIN SELECT 1; END;",
        "DROP VIEW recent;",
        "DROP TRIGGER IF EXISTS posts_added;",
    ],
    "a trigger whose table is dropped later": [
        "CREATE TABLE log (x TEXT);\nCREATE TABLE kept (x TEXT);\nCREATE TRIGGER log_added AFTER INSERT ON log BEGIN SELECT 1; END;",
        "DROP TABLE log;",
    ],
    "a view on a table renamed later": [
        "CREATE TABLE a (id INTEGER PRIMARY KEY);\nCREATE VIEW v AS SELECT id FROM a;\nCREATE TRIGGER t AFTER INSERT ON a BEGIN SELECT 1; END;",
        "ALTER TABLE a RENAME TO b;",
    ],
    "a full-text table renamed, then dropped": [
        "CREATE VIRTUAL TABLE search USING fts5(body);",
        "ALTER TABLE search RENAME TO search2;",
        "DROP TABLE search2;",
    ],
    "a view dropped and made again with another text": [
        "CREATE TABLE posts (id INTEGER PRIMARY KEY, body TEXT);\nCREATE VIEW recent AS SELECT id FROM posts;",
        "DROP VIEW recent;\nCREATE VIEW recent AS SELECT id, body FROM posts;",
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
    return [list(r) for r in con.execute("SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY rowid")]

out = [{"name": name, "files": files, "states": [state(files[:k]) for k in range(len(files) + 1)]} for name, files in CASES.items()]
path = os.path.join(HERE, "mark-applied-sqlite.json")
with open(path, "w") as f:
    json.dump({"sqlite": sqlite3.sqlite_version, "cases": out}, f, indent=1, ensure_ascii=False)
    f.write("\n")
print(f"{len(out)} cases, SQLite {sqlite3.sqlite_version} -> {path}")
