//! `hermet d1 migrate <BINDING> [--mode <name> | --preview] [--from <folder>] [--plan]` (2026-11-27).
//!
//! Applies numbered SQL files to a D1 database that already exists and that the mode's `cloudflare.rs` binds to `<BINDING>`,
//! through the Cloudflare REST API (no Wrangler, no Node.js). Creating the database is not Hermet's: it is done once, outside.
//!
//! - Files: `<folder>/NNNN_name.sql` (four digits or more, `_`, then lowercase letters, digits, `_` and `-`), applied in the
//!   order of their numbers. Another `.sql` name in the folder, or two files with one number, stops before any API call.
//! - History: the table `hermet_d1_migrations` (name, SHA-256 of the content, time) in the same database. Each file is sent as
//!   one batch of two elements, the file's SQL and the `INSERT` of its record (with its values as parameters): D1 applies a
//!   batch together or not at all. Checked on a real D1 on 2026-11-27: a statement that fails in the file, or in the record,
//!   leaves neither; a file ending inside an unclosed `/*` is refused whole, and so is one whose text after its last `;` is
//!   only a comment ("SQL code did not contain a statement"). (The record is not appended to the file's text: a comment left
//!   open at its end would swallow it.)
//! - When the answer to a batch is an error or never arrives, the history is read again: a record with the file's name and
//!   SHA-256 means it was applied (the answer was lost). No record means it was not applied only when D1 answered and
//!   refused it; with no answer, D1 may still be applying it, so the result is unknown, as it is when the history cannot
//!   be read. The command stops and says which.
//! - A recorded file whose content changed (its SHA-256 differs) stops everything before any write: applied SQL is not
//!   edited, a new numbered file is added instead. A recorded name with no file is reported and left alone.
//! - `--plan` (also `--dry-run`) writes nothing: it shows the database the mode resolves to and the files not applied yet,
//!   reading the history only if its table exists.
//! - `--mark-applied` records files as applied without running them, for a database whose tables were made some other
//!   way (by hand, with `wrangler d1 execute`) from the same SQL. Before it writes a record it compares every
//!   `CREATE TABLE` and `CREATE INDEX` of the files with the database's own definitions (`sqlite_master`): one that is
//!   missing or differs stops everything, and nothing is written. A view, a trigger and a virtual table are looked for
//!   by name (their text is not compared). What a file drops and no file makes must be gone. Rows a file changes, and
//!   an `ALTER` of a table no file makes, are not checked, and are reported so. With `--plan` it shows the comparison
//!   and writes nothing.
//! - `--check` is `--plan` with an exit status: 1 when a file is not applied yet, 0 when none is. For a deploy job that
//!   must not go on while the database lacks a table the new Worker reads; it writes nothing, so applying stays a
//!   decision someone makes.
//! - A database with Wrangler's history (`d1_migrations`) and none of Hermet's stops: its files would run a second time.
//!   `--mark-applied` is the way onto it (it runs nothing; Wrangler's table is left as it is). `--check` stops on it too.
//! - `--mark-applied` compares every file, the recorded ones too, with the database as it is now, which is what all the files leave. What a later
//!   statement drops must be gone. A table a later statement alters must be in the database (under its last name, with
//!   the columns later statements add or rename to, without the ones they drop); only its definition is not compared
//!   ([`compare`]). Checked against what a real SQLite holds after every prefix of 42 sets of files, the samples' own
//!   among them (tests/fixtures/mark-applied-sqlite.json).
//!   What is inside quotes is compared exactly (a default `'a, b'` is not `'a,b'`).
//! - SQLite rewrites a table's `REFERENCES` when the table it names is renamed, or a column it names is: the file's
//!   definition is compared with the names those later statements leave ([`references`]).
//! - `--check` and `--mark-applied` together are refused (the exit status of `--check` would say 0 while files are left).
//!
//! - `--preview` takes the database that the site gives its Previews (`Site::preview`) in place of a mode's. When a version of
//!   the Worker that is deployed now has the same database, or that cannot be read, the command stops before it reads or
//!   writes the database, with `--plan` and `--check` too.
//!
//! The checks are those of `hermet check --deploy` for the mode (no build). A D1 ID that is not a UUID (the IDs of local-only
//! modes) stops before any API call.

use std::{
    collections::HashMap,
    fs,
    ops::Range,
    path::{Path, PathBuf},
    process::ExitCode,
};

use hermet_build::diag::json_string;
use hermet_syntax::display_text;

use crate::{
    api::{Api, Authentication, Body},
    deploy::{self, Checked},
    json::Json,
    production,
};

/// The table that records applied files
pub(crate) const HISTORY: &str = "hermet_d1_migrations";

/// Wrangler's history table (`wrangler d1 migrations apply`)
const WRANGLER_HISTORY: &str = "d1_migrations";

pub(crate) const CREATE_HISTORY: &str = "CREATE TABLE IF NOT EXISTS hermet_d1_migrations (\
name TEXT PRIMARY KEY, sha256 TEXT NOT NULL, applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')))";

/// One migration file
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Migration {
    pub(crate) number: u64,
    pub(crate) name: String,
    pub(crate) sql: String,
    pub(crate) sha256: String,
}

/// What a run will do
#[derive(Debug, PartialEq)]
pub(crate) struct Plan {
    /// Already applied (in file order)
    pub(crate) applied: Vec<String>,
    /// To apply, in order
    pub(crate) pending: Vec<Migration>,
    /// Recorded in the database, with no file in the folder
    pub(crate) unknown: Vec<String>,
}

/// Whether `name` is a migration file name: `NNNN_name.sql`. Returns its number.
pub(crate) fn migration_number(name: &str) -> Option<u64> {
    let stem = name.strip_suffix(".sql")?;
    let (digits, rest) = stem.split_once('_')?;
    let ok = digits.len() >= 4
        && digits.bytes().all(|b| b.is_ascii_digit())
        && !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    ok.then(|| digits.parse().ok()).flatten()
}

/// Reads the migration files of `folder`, sorted by number. Anything that would make the order unclear is an error.
pub(crate) fn read_folder(folder: &Path) -> Result<Vec<Migration>, String> {
    let entries = fs::read_dir(folder).map_err(|e| {
        format!(
            "cannot read the migrations folder {}: {e}",
            display_text(&folder.to_string_lossy())
        )
    })?;
    let mut out: Vec<Migration> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| {
            format!(
                "cannot read the migrations folder {}: {e}",
                display_text(&folder.to_string_lossy())
            )
        })?;
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.ends_with(".sql") {
            continue;
        }
        let number = migration_number(&name).ok_or_else(|| format!("{}: a migration file is named NNNN_name.sql (four digits or more, then lowercase letters, digits, _ and -)", display_text(&name)))?;
        let bytes = fs::read(entry.path()).map_err(|e| format!("cannot read {name}: {e}"))?;
        let sql = String::from_utf8(bytes).map_err(|_| format!("{name} is not UTF-8"))?;
        if sql.trim().is_empty() {
            return Err(format!("{name} is empty"));
        }
        if let Some(other) = out.iter().find(|m| m.number == number) {
            return Err(format!(
                "{name} and {} have the same number ({number})",
                other.name
            ));
        }
        out.push(Migration {
            number,
            sha256: hermet_syntax::hex(&hermet_syntax::sha256(sql.as_bytes())),
            name,
            sql,
        });
    }
    out.sort_by_key(|m| m.number);
    Ok(out)
}

/// Compares the files with the recorded history (name, SHA-256). A recorded file whose content changed is an error, and
/// so is a file not applied yet whose number is below an applied one (nothing is written in either case).
pub(crate) fn plan(files: Vec<Migration>, recorded: &[(String, String)]) -> Result<Plan, String> {
    let mut changed = Vec::new();
    let (mut applied, mut pending) = (Vec::new(), Vec::new());
    for m in files.iter() {
        match recorded.iter().find(|(name, _)| *name == m.name) {
            Some((_, sha)) if *sha == m.sha256 => applied.push(m.name.clone()),
            Some(_) => changed.push(m.name.clone()),
            None => pending.push(m.clone()),
        }
    }
    if !changed.is_empty() {
        return Err(format!(
            "already applied, but the file changed since: {}. Applied SQL is not edited: put the change in a new numbered file",
            changed.join(", ")
        ));
    }
    // A new file numbered below one already applied would run after it here and before it in a new database
    // The applied file with the highest number, by number (not by the order of `files`)
    let last = files
        .iter()
        .filter(|m| applied.contains(&m.name))
        .max_by_key(|m| m.number);
    let late: Vec<&str> = pending
        .iter()
        .filter(|m| last.is_some_and(|last| m.number < last.number))
        .map(|m| m.name.as_str())
        .collect();
    if let (Some(last), false) = (last, late.is_empty()) {
        let after = last.name.as_str();
        return Err(format!(
            "not applied, but numbered before {after}, which is applied: {}. Here it would run after {after}, in a new database before it. Give it a number after the last file",
            late.join(", ")
        ));
    }
    let unknown = recorded
        .iter()
        .filter(|(name, _)| !files.iter().any(|m| m.name == *name))
        .map(|(n, _)| n.clone())
        .collect();
    Ok(Plan {
        applied,
        pending,
        unknown,
    })
}

/// The statements of a file, without comments: split at `;` outside quotes. Empty pieces are dropped.
pub(crate) fn statements(sql: &str) -> Vec<String> {
    let b: Vec<char> = sql.chars().collect();
    let (mut out, mut cur, mut i) = (Vec::new(), String::new(), 0);
    while i < b.len() {
        let c = b[i];
        match c {
            '-' if b.get(i + 1) == Some(&'-') => {
                while i < b.len() && b[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '/' if b.get(i + 1) == Some(&'*') => {
                i += 2;
                while i < b.len() && !(b[i] == '*' && b.get(i + 1) == Some(&'/')) {
                    i += 1;
                }
                i += 2;
                cur.push(' ');
                continue;
            }
            '\'' | '"' | '`' => {
                // A quoted string or name, to its closing quote (a doubled quote inside stays inside)
                cur.push(c);
                i += 1;
                while i < b.len() {
                    cur.push(b[i]);
                    if b[i] == c {
                        if b.get(i + 1) == Some(&c) {
                            cur.push(c);
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
            }
            ';' => {
                if !cur.trim().is_empty() {
                    out.push(cur.trim().to_string());
                }
                cur.clear();
            }
            _ => cur.push(c),
        }
        i += 1;
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// A statement with its whitespace made alike: outside quotes, a run of whitespace is one space, and there is none next
/// to `(`, `)` and `,`. What is inside quotes (a string, a quoted name) is kept exactly: `'a, b'` and `'a,b'` are
/// different values (until 2026-11-29 the spaces inside quotes were squeezed too, so two definitions that differed only
/// in a default's text compared as the same).
pub(crate) fn normalized(statement: &str) -> String {
    let b: Vec<char> = statement.trim().chars().collect();
    let (mut out, mut i, mut space, mut after_mark) = (String::new(), 0, false, false);
    while i < b.len() {
        let c = b[i];
        if c.is_whitespace() {
            space = true;
            i += 1;
            continue;
        }
        let mark = matches!(c, '(' | ')' | ',');
        if space && !mark && !after_mark && !out.is_empty() {
            out.push(' ');
        }
        space = false;
        if matches!(c, '\'' | '"' | '`') {
            // To the closing quote, as written (a doubled quote inside stays inside)
            out.push(c);
            i += 1;
            while i < b.len() {
                out.push(b[i]);
                if b[i] == c {
                    if b.get(i + 1) == Some(&c) {
                        out.push(c);
                        i += 2;
                        continue;
                    }
                    break;
                }
                i += 1;
            }
            after_mark = false;
        } else {
            out.push(c);
            after_mark = mark;
        }
        i += 1;
    }
    out
}

/// One name at the start of `rest`, without its quotes, and what follows it. A quoted name (`"…"`, `` `…` ``, `[…]`,
/// and `'…'`, which SQLite takes as a name where one is expected: `CREATE VIEW 'summary'`) runs to its closing quote,
/// spaces included; another runs to the first space, `(` or `.`.
fn one_name(rest: &str) -> (String, &str) {
    let Some(first) = rest.chars().next() else {
        return (String::new(), rest);
    };
    let close = match first {
        '"' | '`' | '\'' => first,
        '[' => ']',
        _ => {
            let end = rest.find([' ', '(', '.']).unwrap_or(rest.len());
            return (rest[..end].to_string(), &rest[end..]);
        }
    };
    let (mut name, mut chars) = (String::new(), rest[1..].char_indices().peekable());
    while let Some((i, c)) = chars.next() {
        if c == close {
            // A doubled quote inside a quoted name is one quote character
            if close != ']' && chars.peek().is_some_and(|(_, next)| *next == close) {
                name.push(c);
                chars.next();
                continue;
            }
            return (name, &rest[1 + i + c.len_utf8()..]);
        }
        name.push(c);
    }
    (name, "")
}

/// The object name at the start of `rest`, without quotes, and what follows it. A schema before it (`main.products`)
/// is dropped: the name is the part after the dot.
fn leading_name(rest: &str) -> (String, &str) {
    let (name, after) = one_name(rest);
    match after.strip_prefix('.') {
        Some(qualified) => one_name(qualified),
        None => (name, after),
    }
}

fn definition_from_normalized(text: &str, upper: &str) -> Option<(String, String)> {
    let head = ["CREATE TABLE ", "CREATE UNIQUE INDEX ", "CREATE INDEX "]
        .into_iter()
        .find(|h| upper.starts_with(h))?;
    let mut rest = &text[head.len()..];
    if upper[head.len()..].starts_with("IF NOT EXISTS ") {
        rest = &rest["IF NOT EXISTS ".len()..];
    }
    let (name, tail) = leading_name(rest);
    if name.is_empty() {
        return None;
    }
    Some((name.clone(), format!("{head}{name}{tail}")))
}

/// A `CREATE TABLE` or `CREATE [UNIQUE] INDEX` statement in a form two spellings of one definition share: (the object's
/// name, the definition). Whitespace is made alike outside quotes ([`normalized`]); `IF NOT EXISTS` is dropped; quotes
/// around the object's name are dropped (SQLite quotes the name of a table it renamed). `None` for any other statement.
/// Nothing else is made alike: a different letter case or a reordered column is a different definition.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn definition(statement: &str) -> Option<(String, String)> {
    let text = normalized(statement);
    let upper = text.to_ascii_uppercase();
    definition_from_normalized(&text, &upper)
}

/// Whether a byte can be part of an unquoted SQLite name: a letter, a digit, `_`, `$`, or any byte of a character
/// outside ASCII (`項目on` is one name, and so is `price$on`). What comes before a keyword must not be one.
fn name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || !b.is_ascii()
}

/// Where the text after the first word `ON` outside quotes begins: the word that comes before the table in an index's
/// and a trigger's definition. A quoted name may hold it (`UPDATE OF "posted on date" ON notes`), and that one is not
/// it (until 2026-12-03 the first ` ON ` anywhere was taken, so that trigger was put on a table called `date`). Nor is
/// the end of an unquoted name (`UPDATE OF 項目on ON notes`).
fn after_on(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            q @ (b'\'' | b'"' | b'`') => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == q {
                        if bytes.get(i + 1) == Some(&q) {
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'[' => i = text[i..].find(']').map_or(bytes.len(), |end| i + end + 1),
            b'O' | b'o'
                if matches!(bytes.get(i + 1), Some(b'N' | b'n'))
                    && (i == 0 || !name_byte(bytes[i - 1]))
                    && matches!(bytes.get(i + 2), Some(b' ' | b'"' | b'`' | b'[' | b'\'')) =>
            {
                return Some(i + 2);
            }
            _ => i += 1,
        }
    }
    None
}

/// The table an index definition (as [`definition`] returns it) is on: the name after `ON`. `name`: the index's, which
/// the definition holds without its quotes, so it is passed over by its length (it may hold the word too).
fn index_table(definition: &str, name: &str) -> Option<String> {
    let head = ["CREATE UNIQUE INDEX ", "CREATE INDEX "]
        .into_iter()
        .find(|h| definition.starts_with(h))?;
    let tail = definition.get(head.len() + name.len()..)?;
    Some(leading_name(tail[after_on(tail)?..].trim_start()).0).filter(|n| !n.is_empty())
}

/// What `sqlite_master` holds besides tables and indexes, and `--mark-applied` looks for by name.
#[derive(Debug, PartialEq, Clone, Copy)]
pub(crate) enum Kind {
    View,
    Trigger,
    VirtualTable,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Kind::View => "view",
            Kind::Trigger => "trigger",
            Kind::VirtualTable => "virtual table",
        }
    }
}

fn other_object_from_normalized(text: &str, upper: &str) -> Option<(Kind, String, Option<String>)> {
    let (kind, head) = [
        (Kind::View, "CREATE VIEW "),
        (Kind::Trigger, "CREATE TRIGGER "),
        (Kind::VirtualTable, "CREATE VIRTUAL TABLE "),
    ]
    .into_iter()
    .find(|(_, h)| upper.starts_with(h))?;
    let mut rest = &text[head.len()..];
    if upper[head.len()..].starts_with("IF NOT EXISTS ") {
        rest = &rest["IF NOT EXISTS ".len()..];
    }
    let (name, tail) = leading_name(rest);
    if name.is_empty() {
        return None;
    }
    // BEFORE | AFTER | INSTEAD OF, the event, then ON and the table: the first ON after the name, outside quotes
    let on = (kind == Kind::Trigger)
        .then(|| {
            after_on(tail)
                .map(|at| leading_name(tail[at..].trim_start()).0)
                .filter(|n| !n.is_empty())
        })
        .flatten();
    Some((kind, name, on))
}

/// A `CREATE VIEW`, `CREATE TRIGGER` or `CREATE VIRTUAL TABLE` statement: (what it makes, its name, and for a trigger
/// the table it is on). `None` for any other statement, and for a temporary one (it is not in `sqlite_master`).
/// A trigger's statement here is its text up to the first `;` of its body ([`statements`] splits there): the name and
/// the table come before that.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn other_object(statement: &str) -> Option<(Kind, String, Option<String>)> {
    let text = normalized(statement);
    let upper = text.to_ascii_uppercase();
    other_object_from_normalized(&text, &upper)
}

/// One foreign-key target in a table definition: `REFERENCES table` or `REFERENCES table(columns)`, the names without
/// their quotes (`"…"`, `` `…` ``, `[…]`, `'…'`), and where the target (the table's name and the column list) is in the text.
#[derive(Debug, PartialEq)]
pub(crate) struct Reference {
    pub(crate) table: String,
    pub(crate) columns: Vec<String>,
    at: std::ops::Range<usize>,
}

/// The foreign-key targets of a table definition (as [`definition`] returns it), in order. The word `REFERENCES` inside
/// quotes (a default's text, a quoted name) is not one.
///
/// Why they are read: when a table is renamed, SQLite rewrites every other table's `REFERENCES old` to
/// `REFERENCES "new"`, and when a column is renamed, every `REFERENCES table(old)` to `table(new)`. So a table that no
/// statement alters is still not defined in the database as its file wrote it, and comparing the two texts refused a
/// database on which every file had been run (#54).
pub(crate) fn references(definition: &str) -> Vec<Reference> {
    const WORD: &str = "REFERENCES";
    // A name at `from`: (the name without quotes, where it ends). An unquoted name ends at a space or punctuation
    let name_at = |from: usize| -> (String, usize) {
        let rest = &definition[from..];
        match rest.chars().next() {
            Some('"' | '`' | '[' | '\'') => {
                let (name, after) = one_name(rest);
                (name, definition.len() - after.len())
            }
            _ => {
                let end = rest.find([' ', '(', ')', ',', ';']).unwrap_or(rest.len());
                (rest[..end].to_string(), from + end)
            }
        }
    };
    let bytes = definition.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < bytes.len() {
        match bytes[i] {
            // To the closing quote (a doubled quote inside stays inside), as `normalized` reads it
            q @ (b'\'' | b'"' | b'`') => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == q {
                        if bytes.get(i + 1) == Some(&q) {
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'[' => {
                i = definition[i..]
                    .find(']')
                    .map_or(bytes.len(), |end| i + end + 1)
            }
            _ if definition.is_char_boundary(i)
                && definition
                    .get(i..i + WORD.len())
                    .is_some_and(|w| w.eq_ignore_ascii_case(WORD))
                && (i == 0 || !name_byte(bytes[i - 1]))
                && matches!(
                    bytes.get(i + WORD.len()),
                    Some(b' ' | b'"' | b'`' | b'[' | b'\'')
                ) =>
            {
                let start = i + WORD.len() + usize::from(bytes[i + WORD.len()] == b' ');
                let (table, mut end) = name_at(start);
                let mut columns = Vec::new();
                if bytes.get(end) == Some(&b'(') {
                    let mut at = end + 1;
                    loop {
                        let (column, after) = name_at(at);
                        if column.is_empty() {
                            break;
                        }
                        columns.push(column);
                        match bytes.get(after) {
                            Some(b',') => at = after + 1,
                            Some(b')') => {
                                end = after + 1;
                                break;
                            }
                            // Not a list of names: the target is the table's name alone
                            _ => {
                                columns.clear();
                                break;
                            }
                        }
                    }
                }
                if table.is_empty() {
                    i += WORD.len();
                    continue;
                }
                out.push(Reference {
                    table,
                    columns,
                    at: start..end,
                });
                i = end;
            }
            _ => i += 1,
        }
    }
    out
}

/// A table definition with every foreign-key target written one way, `"table"("column",…)`, after `renamed` has given
/// each its names: two definitions that differ only in how a target's names are quoted are then the same text.
fn with_references(
    definition: &str,
    mut renamed: impl FnMut(&Reference) -> (String, Vec<String>),
) -> String {
    let quoted = |name: &str| format!("\"{}\"", name.replace('"', "\"\""));
    let (mut out, mut from) = (String::new(), 0);
    for reference in references(definition) {
        let (table, columns) = renamed(&reference);
        out.push_str(&definition[from..reference.at.start]);
        out.push_str(&quoted(&table));
        if !columns.is_empty() {
            out.push_str(&format!(
                "({})",
                columns
                    .iter()
                    .map(|c| quoted(c))
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
        from = reference.at.end;
    }
    out.push_str(&definition[from..]);
    out
}

/// The names a foreign-key target has after the later statements, and whether any of them rewrote it: SQLite rewrites
/// it by name, at every rename of a table called what the target names, and at every rename of a column of that table
/// that the target lists. A rename away and back leaves the names it had, but SQLite has written them again (the
/// table's in quotes), so "rewritten" is not "the names differ".
#[cfg(test)]
fn reference_after(reference: &Reference, later: &[&String]) -> (String, Vec<String>, bool) {
    let (mut table, mut columns, mut rewritten) =
        (reference.table.clone(), reference.columns.clone(), false);
    for statement in later {
        match changes(statement) {
            Some(Change::RenameTable { from, to }) if from.eq_ignore_ascii_case(&table) => {
                (table, rewritten) = (to, true)
            }
            Some(Change::RenameColumn {
                table: on,
                from,
                to,
            }) if on.eq_ignore_ascii_case(&table) => {
                for column in columns.iter_mut().filter(|c| c.eq_ignore_ascii_case(&from)) {
                    (*column, rewritten) = (to.clone(), true);
                }
            }
            _ => {}
        }
    }
    (table, columns, rewritten)
}

/// Indexed equivalent of `reference_after`, advancing through `index.table_changes` from global index `start`.
fn reference_after_indexed(
    reference: &Reference,
    start: usize,
    all: &[ParsedStatement],
    index: &StatementIndex,
) -> (String, Vec<String>, bool) {
    let (mut table, mut columns, mut rewritten) =
        (reference.table.clone(), reference.columns.clone(), false);
    let mut cursor = start;
    let mut current_key = table.to_ascii_lowercase();
    loop {
        let Some(indices) = index.table_changes.get(&current_key) else {
            break;
        };
        let pos = indices.partition_point(|&g| g < cursor);
        if pos >= indices.len() {
            break;
        }
        let mut switched = false;
        for &g in &indices[pos..] {
            let ParsedStatement::Change(ref change) = all[g] else {
                continue;
            };
            match change {
                Change::RenameTable { to, .. } => {
                    table = to.clone();
                    rewritten = true;
                    current_key = to.to_ascii_lowercase();
                    cursor = g + 1;
                    switched = true;
                    break;
                }
                Change::RenameColumn { from, to, .. } => {
                    for column in columns.iter_mut().filter(|c| c.eq_ignore_ascii_case(from)) {
                        (*column, rewritten) = (to.clone(), true);
                    }
                }
                _ => {}
            }
        }
        if !switched {
            break;
        }
    }
    (table, columns, rewritten)
}

/// What a statement does to a table or an index that an earlier statement made.
#[derive(Debug, PartialEq)]
pub(crate) enum Change {
    DropTable(String),
    DropIndex(String),
    DropView(String),
    DropTrigger(String),
    /// `ALTER TABLE from RENAME TO to`
    RenameTable {
        from: String,
        to: String,
    },
    /// `ALTER TABLE table ADD [COLUMN] column …`
    AddColumn {
        table: String,
        column: String,
    },
    /// `ALTER TABLE table DROP [COLUMN] column`
    DropColumn {
        table: String,
        column: String,
    },
    /// `ALTER TABLE table RENAME [COLUMN] from TO to`
    RenameColumn {
        table: String,
        from: String,
        to: String,
    },
}

fn changes_from_normalized(text: &str, upper: &str) -> Option<Change> {
    let head = [
        "DROP TABLE ",
        "DROP INDEX ",
        "DROP VIEW ",
        "DROP TRIGGER ",
        "ALTER TABLE ",
    ]
    .into_iter()
    .find(|h| upper.starts_with(h))?;
    let mut rest = &text[head.len()..];
    if upper[head.len()..].starts_with("IF EXISTS ") {
        rest = &rest["IF EXISTS ".len()..];
    }
    let (name, after) = leading_name(rest);
    if name.is_empty() {
        return None;
    }
    // `get`, not a slice: the name after ADD or RENAME may be in any script, and w.len() bytes in may be inside a character
    let word = |text: &str, w: &str| {
        text.len() > w.len()
            && text
                .get(..w.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(w))
            && text[w.len()..].starts_with(' ')
    };
    // What follows `w`, and `COLUMN` after it if written
    let after_word = |text: &'_ str, w: &str| -> String {
        let mut rest = text[w.len()..].trim_start();
        if word(rest, "COLUMN") {
            rest = rest["COLUMN".len()..].trim_start();
        }
        rest.to_string()
    };
    Some(match head {
        "DROP TABLE " => Change::DropTable(name),
        "DROP INDEX " => Change::DropIndex(name),
        "DROP VIEW " => Change::DropView(name),
        "DROP TRIGGER " => Change::DropTrigger(name),
        _ => {
            let after = after.trim_start();
            if word(after, "RENAME TO") {
                Change::RenameTable {
                    from: name,
                    to: leading_name(after["RENAME TO".len()..].trim_start()).0,
                }
            } else if word(after, "ADD") {
                Change::AddColumn {
                    table: name,
                    column: leading_name(&after_word(after, "ADD")).0,
                }
            } else if word(after, "DROP") {
                Change::DropColumn {
                    table: name,
                    column: leading_name(&after_word(after, "DROP")).0,
                }
            } else if word(after, "RENAME") {
                let rest = after_word(after, "RENAME");
                let (from, to) = leading_name(&rest);
                let to = to.trim_start();
                let to = if word(to, "TO") {
                    leading_name(to["TO".len()..].trim_start()).0
                } else {
                    String::new()
                };
                Change::RenameColumn {
                    table: name,
                    from,
                    to,
                }
            } else {
                return None;
            }
        }
    })
}

/// What a statement changes, if it is a `DROP TABLE`, `DROP INDEX`, `DROP VIEW`, `DROP TRIGGER` or `ALTER TABLE`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn changes(statement: &str) -> Option<Change> {
    let text = normalized(statement);
    let upper = text.to_ascii_uppercase();
    changes_from_normalized(&text, &upper)
}

/// A migration statement parsed once via [`normalized`] and classified into its verifier role.
enum ParsedStatement {
    Definition {
        name: String,
        wanted: String,
        is_table: bool,
        index_table: Option<String>,
    },
    Other {
        kind: Kind,
        name: String,
        on: Option<String>,
    },
    Change(Change),
    OtherSql {
        is_end: bool,
    },
}

impl ParsedStatement {
    fn parse(statement: &str) -> Self {
        let text = normalized(statement);
        let upper = text.to_ascii_uppercase();
        if let Some((name, wanted)) = definition_from_normalized(&text, &upper) {
            let is_table = wanted.starts_with("CREATE TABLE ");
            let index_table = (!is_table).then(|| index_table(&wanted, &name)).flatten();
            return Self::Definition {
                name,
                wanted,
                is_table,
                index_table,
            };
        }
        if let Some((kind, name, on)) = other_object_from_normalized(&text, &upper) {
            return Self::Other { kind, name, on };
        }
        if let Some(change) = changes_from_normalized(&text, &upper) {
            return Self::Change(change);
        }
        Self::OtherSql {
            is_end: statement.eq_ignore_ascii_case("END"),
        }
    }
}

/// One parsed `sqlite_master` row stored in [`LiveSchema`], preserving original row order per name.
enum LiveEntry {
    Definition { wanted: String, is_table: bool },
    Other(Kind),
}

/// Indexed view of `sqlite_master` rows keyed by ASCII-lowercased object name.
struct LiveSchema {
    by_name: HashMap<String, Vec<LiveEntry>>,
}

impl LiveSchema {
    fn build(live: &[(String, String)]) -> Self {
        let mut by_name: HashMap<String, Vec<LiveEntry>> = HashMap::with_capacity(live.len());
        for (name, sql) in live {
            let Some(first) = statements(sql).into_iter().next() else {
                continue;
            };
            let entry = match ParsedStatement::parse(&first) {
                ParsedStatement::Definition {
                    wanted, is_table, ..
                } => LiveEntry::Definition { wanted, is_table },
                ParsedStatement::Other { kind, .. } => LiveEntry::Other(kind),
                ParsedStatement::Change(_) | ParsedStatement::OtherSql { .. } => continue,
            };
            by_name
                .entry(name.to_ascii_lowercase())
                .or_default()
                .push(entry);
        }
        Self { by_name }
    }

    /// The first table or index definition stored under `name` (triggers sharing the name are skipped).
    fn in_database(&self, name: &str) -> Option<&str> {
        self.by_name
            .get(&name.to_ascii_lowercase())?
            .iter()
            .find_map(|entry| match entry {
                LiveEntry::Definition { wanted, .. } => Some(wanted.as_str()),
                LiveEntry::Other(_) => None,
            })
    }

    /// Whether a view, trigger or virtual table of `kind` is stored under `name`.
    fn there(&self, kind: Kind, name: &str) -> bool {
        self.by_name
            .get(&name.to_ascii_lowercase())
            .is_some_and(|entries| {
                entries
                    .iter()
                    .any(|entry| matches!(entry, LiveEntry::Other(k) if *k == kind))
            })
    }

    /// What still holds `name` in the database for an orphan `DROP` check in `compare_all`.
    fn orphan_drop_kind(&self, name: &str, is_trigger: bool) -> Option<&'static str> {
        self.by_name
            .get(&name.to_ascii_lowercase())?
            .iter()
            .find_map(|entry| match entry {
                LiveEntry::Other(Kind::Trigger) => is_trigger.then_some("trigger"),
                _ if is_trigger => None,
                LiveEntry::Other(kind) => Some(kind.word()),
                LiveEntry::Definition { is_table, .. } => {
                    Some(if *is_table { "table" } else { "index" })
                }
            })
    }
}

/// Summary of `makes` / `unmakes` lifecycle events for one object name across all migration statements.
#[derive(Default, Clone, Copy)]
struct LifecycleSummary {
    /// Global index of the first statement that makes this name.
    first_make: Option<usize>,
    /// Global index and kind (`true` = makes, `false` = unmakes) of the last lifecycle event for this name.
    last_event: Option<(usize, bool)>,
}

impl LifecycleSummary {
    fn record(&mut self, at: usize, is_make: bool) {
        if is_make && self.first_make.is_none() {
            self.first_make = Some(at);
        }
        self.last_event = Some((at, is_make));
    }
}

/// Sorted global-index maps built once over all pre-parsed migration statements.
struct StatementIndex {
    table_changes: HashMap<String, Vec<usize>>,
    drop_index: HashMap<String, Vec<usize>>,
    drop_view: HashMap<String, Vec<usize>>,
    drop_trigger: HashMap<String, Vec<usize>>,
    made_definition_or_rename: HashMap<String, Vec<usize>>,
    made_view: HashMap<String, Vec<usize>>,
    made_trigger: HashMap<String, Vec<usize>>,
    made_vtable_or_rename: HashMap<String, Vec<usize>>,
    trigger_lifecycle: HashMap<String, LifecycleSummary>,
    non_trigger_lifecycle: HashMap<String, LifecycleSummary>,
}

impl StatementIndex {
    fn build(all: &[ParsedStatement]) -> Self {
        let mut index = Self {
            table_changes: HashMap::new(),
            drop_index: HashMap::new(),
            drop_view: HashMap::new(),
            drop_trigger: HashMap::new(),
            made_definition_or_rename: HashMap::new(),
            made_view: HashMap::new(),
            made_trigger: HashMap::new(),
            made_vtable_or_rename: HashMap::new(),
            trigger_lifecycle: HashMap::new(),
            non_trigger_lifecycle: HashMap::new(),
        };
        let push = |map: &mut HashMap<String, Vec<usize>>, name: &str, at: usize| {
            map.entry(name.to_ascii_lowercase()).or_default().push(at);
        };
        let record =
            |map: &mut HashMap<String, LifecycleSummary>, name: &str, at: usize, is_make: bool| {
                map.entry(name.to_ascii_lowercase())
                    .or_default()
                    .record(at, is_make);
            };
        for (at, stmt) in all.iter().enumerate() {
            match stmt {
                ParsedStatement::Definition { name, .. } => {
                    push(&mut index.made_definition_or_rename, name, at);
                    record(&mut index.non_trigger_lifecycle, name, at, true);
                }
                ParsedStatement::Other { kind, name, .. } => match kind {
                    Kind::View => {
                        push(&mut index.made_view, name, at);
                        record(&mut index.non_trigger_lifecycle, name, at, true);
                    }
                    Kind::Trigger => {
                        push(&mut index.made_trigger, name, at);
                        record(&mut index.trigger_lifecycle, name, at, true);
                    }
                    Kind::VirtualTable => {
                        push(&mut index.made_vtable_or_rename, name, at);
                        record(&mut index.non_trigger_lifecycle, name, at, true);
                    }
                },
                ParsedStatement::Change(change) => match change {
                    Change::DropTable(n) => {
                        push(&mut index.table_changes, n, at);
                        record(&mut index.non_trigger_lifecycle, n, at, false);
                    }
                    Change::DropIndex(n) => {
                        push(&mut index.drop_index, n, at);
                        record(&mut index.non_trigger_lifecycle, n, at, false);
                    }
                    Change::DropView(n) => {
                        push(&mut index.drop_view, n, at);
                        record(&mut index.non_trigger_lifecycle, n, at, false);
                    }
                    Change::DropTrigger(n) => {
                        push(&mut index.drop_trigger, n, at);
                        record(&mut index.trigger_lifecycle, n, at, false);
                    }
                    Change::RenameTable { from, to } => {
                        push(&mut index.table_changes, from, at);
                        push(&mut index.made_definition_or_rename, to, at);
                        push(&mut index.made_vtable_or_rename, to, at);
                        // For a self-rename (`ALTER TABLE t RENAME TO t`), `makes` takes precedence over `unmakes`.
                        if from.eq_ignore_ascii_case(to) {
                            record(&mut index.non_trigger_lifecycle, to, at, true);
                        } else {
                            record(&mut index.non_trigger_lifecycle, from, at, false);
                            record(&mut index.non_trigger_lifecycle, to, at, true);
                        }
                    }
                    Change::AddColumn { table, .. }
                    | Change::DropColumn { table, .. }
                    | Change::RenameColumn { table, .. } => {
                        push(&mut index.table_changes, table, at);
                    }
                },
                ParsedStatement::OtherSql { .. } => {}
            }
        }
        index
    }

    fn first_at_or_after(
        map: &HashMap<String, Vec<usize>>,
        name: &str,
        start: usize,
    ) -> Option<usize> {
        let list = map.get(&name.to_ascii_lowercase())?;
        let pos = list.partition_point(|&g| g < start);
        list.get(pos).copied()
    }

    fn has_after(map: &HashMap<String, Vec<usize>>, name: &str, after: usize) -> bool {
        map.get(&name.to_ascii_lowercase())
            .is_some_and(|list| list.last().is_some_and(|&g| g > after))
    }

    fn first_drop_index(&self, name: &str, start: usize) -> Option<usize> {
        Self::first_at_or_after(&self.drop_index, name, start)
    }

    fn first_drop_view(&self, name: &str, start: usize) -> Option<usize> {
        Self::first_at_or_after(&self.drop_view, name, start)
    }

    fn first_drop_trigger(&self, name: &str, start: usize) -> Option<usize> {
        Self::first_at_or_after(&self.drop_trigger, name, start)
    }

    fn is_definition_made_after(&self, name: &str, after: usize) -> bool {
        Self::has_after(&self.made_definition_or_rename, name, after)
    }

    fn is_other_made_after(&self, kind: Kind, name: &str, after: usize) -> bool {
        let map = match kind {
            Kind::View => &self.made_view,
            Kind::Trigger => &self.made_trigger,
            Kind::VirtualTable => &self.made_vtable_or_rename,
        };
        Self::has_after(map, name, after)
    }

    fn lifecycle(&self, name: &str, is_trigger: bool) -> Option<LifecycleSummary> {
        let map = if is_trigger {
            &self.trigger_lifecycle
        } else {
            &self.non_trigger_lifecycle
        };
        map.get(&name.to_ascii_lowercase()).copied()
    }

    fn is_made_before(&self, name: &str, is_trigger: bool, before: usize) -> bool {
        self.lifecycle(name, is_trigger)
            .and_then(|s| s.first_make)
            .is_some_and(|first| first < before)
    }

    fn is_left_after(&self, name: &str, is_trigger: bool, after: usize) -> bool {
        self.lifecycle(name, is_trigger)
            .and_then(|s| s.last_event)
            .is_some_and(|(last, is_make)| last > after && is_make)
    }
}

/// What the later statements leave of a table that an earlier statement made under `name`.
#[derive(Debug, PartialEq, Default)]
struct Fate {
    /// Dropped by the later statement at this position: it is gone (unless a statement after that makes its name again)
    dropped_at: Option<usize>,
    /// Its name now (when dropped: at the time), if a later statement renamed it
    renamed: Option<String>,
    /// The names it left, each with the position of the later statement that took it away (a rename, or the drop)
    left: Vec<(String, usize)>,
    /// A later statement added, dropped or renamed a column
    altered: bool,
    /// Columns it must have by now: the ones later statements added, under the names later renames gave them, and the
    /// new names of columns renamed; less the ones dropped again
    present: Vec<String>,
    /// Columns later statements dropped, or renamed away, and did not add again
    absent: Vec<String>,
    /// A later statement dropped a column (so the table may again be defined as it was made)
    column_dropped: bool,
    /// A later statement renamed a column (SQLite then rewrites the table's indexes too)
    column_renamed: bool,
}

/// Follows a table through the indexed statements starting at global index `start`.
fn fate_of_table_indexed(
    name: &str,
    start: usize,
    all: &[ParsedStatement],
    index: &StatementIndex,
) -> Fate {
    let mut fate = Fate::default();
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let mut cursor = start;
    let mut current_key = name.to_ascii_lowercase();
    loop {
        let Some(indices) = index.table_changes.get(&current_key) else {
            break;
        };
        let pos = indices.partition_point(|&g| g < cursor);
        if pos >= indices.len() {
            break;
        }
        let mut switched = false;
        for &g in &indices[pos..] {
            let current = fate.renamed.as_deref().unwrap_or(name);
            let ParsedStatement::Change(ref change) = all[g] else {
                continue;
            };
            match change {
                Change::DropTable(_) => {
                    fate.left.push((current.to_string(), g));
                    fate.dropped_at = Some(g);
                    return fate;
                }
                Change::RenameTable { to, .. } => {
                    fate.left.push((current.to_string(), g));
                    fate.renamed = Some(to.clone());
                    current_key = to.to_ascii_lowercase();
                    cursor = g + 1;
                    switched = true;
                    break;
                }
                Change::AddColumn { column, .. } => {
                    fate.altered = true;
                    fate.absent.retain(|c| !same(c, column));
                    fate.present.push(column.clone());
                }
                Change::DropColumn { column, .. } => {
                    (fate.altered, fate.column_dropped) = (true, true);
                    fate.present.retain(|c| !same(c, column));
                    fate.absent.push(column.clone());
                }
                Change::RenameColumn { from, to, .. } => {
                    (fate.altered, fate.column_renamed) = (true, true);
                    fate.absent.retain(|c| !same(c, to));
                    match fate.present.iter_mut().find(|c| same(c, from)) {
                        Some(c) => *c = to.clone(),
                        None => fate.present.push(to.clone()),
                    }
                    // The old name is gone, as a dropped column's is
                    fate.absent.push(from.clone());
                }
                _ => {}
            }
        }
        if !switched {
            break;
        }
    }
    fate
}

/// The column names of a table definition (as [`definition`] returns it): the first name of each part of its column
/// list, the parts that are table constraints left out. Empty if the list cannot be read.
fn columns_of(definition: &str) -> Vec<String> {
    let Some(open) = definition.find('(') else {
        return Vec::new();
    };
    let (mut parts, mut part, mut depth, mut quote) =
        (Vec::new(), String::new(), 0usize, None::<char>);
    for c in definition[open + 1..].chars() {
        match quote {
            Some(q) => {
                part.push(c);
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                '\'' | '"' | '`' => {
                    quote = Some(c);
                    part.push(c);
                }
                '[' => {
                    quote = Some(']');
                    part.push(c);
                }
                '(' => {
                    depth += 1;
                    part.push(c);
                }
                ')' if depth == 0 => break,
                ')' => {
                    depth -= 1;
                    part.push(c);
                }
                ',' if depth == 0 => parts.push(std::mem::take(&mut part)),
                _ => part.push(c),
            },
        }
    }
    parts.push(part);
    let constraint = |name: &str| {
        ["CONSTRAINT", "PRIMARY", "UNIQUE", "CHECK", "FOREIGN"]
            .iter()
            .any(|k| name.eq_ignore_ascii_case(k))
    };
    // A quoted name is a column even when it spells a keyword ("check" TEXT)
    let quoted = |part: &str| part.starts_with(['"', '`', '[', '\'']);
    parts
        .iter()
        .map(|p| (quoted(p.trim()), leading_name(p.trim()).0))
        .filter(|(quoted, n)| !n.is_empty() && (*quoted || !constraint(n)))
        .map(|(_, n)| n)
        .collect()
}

/// What marking a file as applied found: the names whose definition is the same in the database, the problems (missing,
/// different), the names a later statement drops (not in the database by now: nothing to check), the tables a later
/// statement alters (in the database; their definition is not compared), the views, triggers and virtual tables found
/// by name (their text is not compared), and how many of its statements are none of these. That count is every
/// other statement: the ones that change rows, which nothing checks, and each `DROP` and `ALTER`, which is followed
/// from the statement that made what it changes (an `ALTER` of a table no file makes is not checked at all;
/// [`compare_all`] checks a `DROP` of one).
pub(crate) struct Compared {
    pub(crate) same: Vec<String>,
    pub(crate) problems: Vec<String>,
    pub(crate) dropped_later: Vec<String>,
    pub(crate) altered_later: Vec<String>,
    pub(crate) by_name: Vec<String>,
    pub(crate) not_checked: usize,
}

/// Compares the definitions in a file with the database's (`live`: name and the SQL `sqlite_master` holds).
/// `following`: the statements of the files after this one, in order. The database is what all the files leave, not what
/// this one made, so what the later statements (of this file and of those) do to an object decides what is checked:
///
/// - A table dropped later, an index dropped later, and an index on a table dropped later: they must be gone, unless
///   a statement after the drop makes the name again (then that statement's definition is the one compared). The
///   same for every name a table had before a rename.
/// - A table only renamed later: it must be in the database under its last name, with the same definition.
/// - A table whose columns later statements change: it must be in the database (under its last name), with each column
///   they add or rename to, and without each column they drop. Its definition is not compared, with one exception:
///   when no later statement drops a column, a definition still exactly as the file made it means the later
///   statements were not run, unless they leave the column names as they were (a column renamed and renamed back).
/// - An index on a table that is renamed later, or one of whose columns is: it must be in the database (SQLite
///   rewrites the index's text with the new names). On a table altered otherwise (a column added), or untouched: the
///   same definition.
///
/// - A table that refers to a table renamed later, or to a column renamed later (`REFERENCES`): the same definition,
///   with those names as the later statements leave them. How a target's names are quoted is then not a difference
///   (SQLite quotes the names it writes).
/// - A view, a trigger, a virtual table: in the database under its name, as what it is. Its text is not compared
///   (SQLite rewrites a view's and a trigger's when a table they name is renamed). One that a later statement drops, a
///   trigger whose table or view is dropped, a virtual table renamed: gone under the name it left, unless made again.
///
/// Columns are read from the table's stored column list (`columns_of`): their names, not their types or defaults.
///
/// The history of this function is three holes of one kind, each recording files that had not been run (2026-11-29):
/// a table altered later was not looked for at all; then what later statements dropped was not checked to be gone,
/// and a column renamed later was not looked for. `a_database_that_holds_less_than_the_files_leave_is_refused` now
/// runs it against what a real SQLite holds after every prefix of several sets of files.
/// Compares one file's range of pre-parsed statements (`range`) inside `all` against the indexed `live` schema.
fn compare_parsed(
    all: &[ParsedStatement],
    range: Range<usize>,
    index: &StatementIndex,
    live: &LiveSchema,
) -> Compared {
    let mut out = Compared {
        same: Vec::new(),
        problems: Vec::new(),
        dropped_later: Vec::new(),
        altered_later: Vec::new(),
        by_name: Vec::new(),
        not_checked: 0,
    };
    // The rest of a trigger's body follows its first statement as pieces of their own, up to `END`
    let mut in_trigger = false;
    for idx in range {
        let statement = &all[idx];
        if in_trigger {
            if let ParsedStatement::OtherSql { is_end } = statement {
                in_trigger = !*is_end;
                continue;
            }
            in_trigger = false;
        }
        match statement {
            ParsedStatement::Other { kind, name, on } => {
                let kind = *kind;
                in_trigger = kind == Kind::Trigger;
                // A virtual table is renamed and dropped as a table is; a trigger goes with its table
                let fate = match kind {
                    Kind::VirtualTable => fate_of_table_indexed(name, idx + 1, all, index),
                    _ => Fate::default(),
                };
                let dropped_at = match kind {
                    Kind::View => index.first_drop_view(name, idx + 1),
                    Kind::Trigger => index.first_drop_trigger(name, idx + 1),
                    Kind::VirtualTable => None,
                };
                // A trigger goes with what it is on: a table, or (an INSTEAD OF trigger) a view
                let with_its_table = on.as_deref().and_then(|t| {
                    [
                        fate_of_table_indexed(t, idx + 1, all, index).dropped_at,
                        index.first_drop_view(t, idx + 1),
                    ]
                    .into_iter()
                    .flatten()
                    .min()
                });
                let mut left = fate.left.clone();
                if let Some(at) = [dropped_at, with_its_table].into_iter().flatten().min() {
                    left.push((name.clone(), at));
                }
                let is_dropped = fate.dropped_at.is_some() || left.len() > fate.left.len();
                let last = fate.renamed.clone().unwrap_or_else(|| name.clone());
                let mut all_gone = true;
                for (old, at) in &left {
                    let made_again = index.is_other_made_after(kind, old, *at);
                    if !made_again && live.there(kind, old) {
                        out.problems.push(format!("the {} {} is still in the database, though a later statement drops or renames it: that statement was not run", kind.word(), display_text(old)));
                        all_gone = false;
                    }
                }
                if !all_gone {
                    continue;
                }
                if is_dropped {
                    out.dropped_later.push(last);
                } else if live.there(kind, &last) {
                    out.by_name.push(format!("{} {last}", kind.word()));
                } else {
                    out.problems.push(format!(
                        "the {} {} is not in the database",
                        kind.word(),
                        display_text(&last)
                    ));
                }
            }
            ParsedStatement::Definition {
                name,
                wanted,
                is_table,
                index_table: idx_table,
            } => {
                let same_definition = |out: &mut Compared, name: &str, wanted: &str| {
                    match live.in_database(name) {
                    Some(found) if found == wanted => out.same.push(name.to_string()),
                    Some(found) => out.problems.push(format!("{} is defined differently in the database\n      file:     {}\n      database: {}", display_text(name), display_text(wanted), display_text(found))),
                    None => out.problems.push(format!("{} is not in the database", display_text(name))),
                }
                };
                // A name the later statement at `at` took away (a drop, or a rename): it must be gone, unless a statement after
                // that makes the name again (a table or an index made under it, or a table renamed to it). `true` if it is
                let gone = |out: &mut Compared, old: &str, at: usize, how: &str| {
                    let made_again = index.is_definition_made_after(old, at);
                    if !made_again && live.in_database(old).is_some() {
                        out.problems.push(format!("{} is still in the database, though a later statement {how} it: that statement was not run", display_text(old)));
                        return false;
                    }
                    true
                };
                if !*is_table {
                    // An index. Its table is followed when it can be read; an index whose table cannot be is compared as written
                    let fate = idx_table
                        .as_deref()
                        .map(|t| fate_of_table_indexed(t, idx + 1, all, index))
                        .unwrap_or_default();
                    let dropped_at = index.first_drop_index(name, idx + 1);
                    // Whichever comes first: the index dropped, or its table (the index goes with it)
                    if let Some(at) = [dropped_at, fate.dropped_at].into_iter().flatten().min() {
                        if gone(&mut out, name, at, "drops") {
                            out.dropped_later.push(name.clone());
                        }
                    } else if fate.renamed.is_some() || fate.column_renamed {
                        match live.in_database(name) {
                            Some(_) => out.altered_later.push(name.clone()),
                            None => out.problems.push(format!("{} is not in the database (an index on {}, which a later statement renames or renames a column of: only its presence is checked)", display_text(name), display_text(idx_table.as_deref().unwrap_or_default()))),
                        }
                    } else {
                        same_definition(&mut out, name, wanted);
                    }
                    continue;
                }
                let fate = fate_of_table_indexed(name, idx + 1, all, index);
                let last = fate.renamed.clone().unwrap_or_else(|| name.clone());
                // Every name the table had and left (renamed away, or dropped under) must be gone
                let all_gone = fate.left.iter().fold(true, |ok, (old, at)| {
                    let how = if fate.dropped_at == Some(*at) {
                        "drops"
                    } else {
                        "renames"
                    };
                    gone(&mut out, old, *at, how) && ok
                });
                if fate.dropped_at.is_some() {
                    if all_gone {
                        out.dropped_later.push(last);
                    }
                    continue;
                }
                if !all_gone {
                    continue;
                }
                let made_as = if fate.renamed.is_some() {
                    format!(
                        " (made as {}, renamed by a later statement)",
                        display_text(name)
                    )
                } else {
                    String::new()
                };
                let as_made = format!(
                    "CREATE TABLE {last}{}",
                    &wanted["CREATE TABLE ".len() + name.len()..]
                );
                if !fate.altered {
                    // Untouched, or only renamed: the same definition under its last name. When a later statement renames
                    // what one of its foreign keys names, SQLite has rewritten that target: the two are compared with every
                    // target written one way, the file's under the names the later statements leave
                    let mut any_rewritten = false;
                    let after = with_references(&as_made, |r| {
                        let (table, columns, rewritten) =
                            reference_after_indexed(r, idx + 1, all, index);
                        any_rewritten |= rewritten;
                        (table, columns)
                    });
                    if !any_rewritten {
                        same_definition(&mut out, &last, &as_made);
                    } else {
                        match live.in_database(&last) {
                            Some(found) if with_references(found, |r| (r.table.clone(), r.columns.clone())) == after => out.same.push(last),
                            Some(found) => out.problems.push(format!(
                                "{} is defined differently in the database\n      file, with what its foreign keys name as later statements rename it: {}\n      database: {}", display_text(&last), display_text(&after), display_text(found)
                            )),
                            None => out.problems.push(format!("{} is not in the database", display_text(&last))),
                        }
                    }
                    continue;
                }
                let Some(found) = live.in_database(&last) else {
                    out.problems.push(format!("{} is not in the database{made_as}; a later statement alters it, so its definition is not compared, but it must be there", display_text(&last)));
                    continue;
                };
                let list = |names: Vec<&String>| {
                    names
                        .iter()
                        .map(|c| display_text(c))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let columns = columns_of(found);
                let has = |column: &String| columns.iter().any(|c| c.eq_ignore_ascii_case(column));
                // What the later statements do to the column list may come to nothing (a column renamed and renamed back):
                // then the definition as the file made it is what a database with every statement run holds
                let made = columns_of(&as_made);
                let made_has =
                    |column: &String| made.iter().any(|c| c.eq_ignore_ascii_case(column));
                let unchanged_columns =
                    fate.present.iter().all(made_has) && !fate.absent.iter().any(made_has);
                let missing: Vec<&String> = fate.present.iter().filter(|c| !has(c)).collect();
                let lingering: Vec<&String> = fate.absent.iter().filter(|c| has(c)).collect();
                if !missing.is_empty() {
                    out.problems.push(format!("{} has no column {} in the database{made_as}; a later statement adds it or renames a column to it\n      database: {}", display_text(&last), list(missing), display_text(found)));
                } else if !lingering.is_empty() {
                    out.problems.push(format!("{} still has the column {} in the database{made_as}; a later statement drops or renames it\n      database: {}", display_text(&last), list(lingering), display_text(found)));
                } else if !fate.column_dropped && found == as_made && !unchanged_columns {
                    out.problems.push(format!("{} is still defined in the database as this file made it{made_as}, though a later statement alters it: that statement was not run\n      database: {}", display_text(&last), display_text(found)));
                } else {
                    out.altered_later.push(last);
                }
            }
            ParsedStatement::Change(_) | ParsedStatement::OtherSql { .. } => {
                out.not_checked += 1;
            }
        }
    }
    out
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn compare(sql: &str, following: &[String], live: &[(String, String)]) -> Compared {
    let own = statements(sql);
    let own_len = own.len();
    let mut all = Vec::with_capacity(own_len + following.len());
    for statement in &own {
        all.push(ParsedStatement::parse(statement));
    }
    for statement in following {
        all.push(ParsedStatement::parse(statement));
    }
    let index = StatementIndex::build(&all);
    let live_schema = LiveSchema::build(live);
    compare_parsed(&all, 0..own_len, &index, &live_schema)
}

/// Compares every file with the database: (the file's name, what was found), in file order. Each file is compared
/// with the statements of all the files after it as its `following`.
///
/// A `DROP` of something no statement before it makes (a table made by hand, which a file then drops) has no statement
/// to be followed from: it is checked here, the name must be gone unless the later statements leave something under it. An `ALTER`
/// of such a table, and statements that change rows, are not checked (they are counted in `not_checked`).
pub(crate) fn compare_all(
    files: &[Migration],
    live: &[(String, String)],
) -> Vec<(String, Compared)> {
    let mut all = Vec::new();
    let mut file_ranges = Vec::with_capacity(files.len());
    let mut file_of = Vec::new();
    for (file_idx, file) in files.iter().enumerate() {
        let start = all.len();
        for statement in statements(&file.sql) {
            all.push(ParsedStatement::parse(&statement));
            file_of.push(file_idx);
        }
        file_ranges.push(start..all.len());
    }
    let index = StatementIndex::build(&all);
    let live_schema = LiveSchema::build(live);
    let mut out: Vec<(String, Compared)> = files
        .iter()
        .zip(file_ranges)
        .map(|(file, range)| {
            (
                file.name.clone(),
                compare_parsed(&all, range, &index, &live_schema),
            )
        })
        .collect();
    for (at, statement) in all.iter().enumerate() {
        let (name, is_trigger) = match statement {
            ParsedStatement::Change(
                Change::DropTable(n) | Change::DropIndex(n) | Change::DropView(n),
            ) => (n.as_str(), false),
            ParsedStatement::Change(Change::DropTrigger(n)) => (n.as_str(), true),
            _ => continue,
        };
        // Made by a statement before: followed from that statement
        if index.is_made_before(name, is_trigger, at) {
            continue;
        }
        // What the statements after it leave under the name. A name made again and left there is checked from the
        // statement that makes it. One made again and taken away again (a view of the name, then dropped) is not there
        // at the end, as when nothing makes it: whatever holds the name now is what this DROP was to remove
        // (until 2026-12-03 any later statement that made the name ended the check)
        if index.is_left_after(name, is_trigger, at) {
            continue;
        }
        if let Some(kind) = live_schema.orphan_drop_kind(name, is_trigger) {
            out[file_of[at]].1.problems.push(format!("the {kind} {} is still in the database, though a statement of this file drops it and no statement leaves that name: that statement was not run", display_text(name)));
        }
    }
    out
}

/// Maximum number of statements per D1 batch in `--mark-applied` (including `CREATE_HISTORY` when needed).
pub(crate) const MARK_APPLIED_BATCH_LIMIT: usize = 100;

/// The request body that applies one file: a batch of its SQL and the record of it, as two elements (D1 applies a batch
/// together or not at all). The record's values are parameters.
pub(crate) fn apply_body(m: &Migration) -> String {
    format!(
        "{{\"batch\":[{{\"sql\":{}}},{{\"sql\":{},\"params\":[{},{}]}}]}}",
        json_string(&m.sql),
        json_string(&format!(
            "INSERT INTO {HISTORY} (name, sha256) VALUES (?1, ?2)"
        )),
        json_string(&m.name),
        json_string(&m.sha256)
    )
}

/// The request body for a `--mark-applied` batch: optionally `CREATE_HISTORY` followed by parameterized
/// `INSERT` statements for `migrations`.
pub(crate) fn mark_applied_body(create_history: bool, migrations: &[Migration]) -> String {
    let insert_sql = json_string(&format!(
        "INSERT INTO {HISTORY} (name, sha256) VALUES (?1, ?2)"
    ));
    let mut items = Vec::with_capacity(usize::from(create_history) + migrations.len());
    if create_history {
        items.push(format!("{{\"sql\":{}}}", json_string(CREATE_HISTORY)));
    }
    for m in migrations {
        items.push(format!(
            "{{\"sql\":{insert_sql},\"params\":[{},{}]}}",
            json_string(&m.name),
            json_string(&m.sha256)
        ));
    }
    format!("{{\"batch\":[{}]}}", items.join(","))
}

/// Splits `pending` into chunks so that each `--mark-applied` batch contains at most `limit` statements
/// (including `CREATE_HISTORY` in the first batch when `!has_history`).
fn mark_applied_chunks<'a>(
    pending: &'a [Migration],
    has_history: bool,
    limit: usize,
) -> Vec<(bool, &'a [Migration])> {
    assert!(
        limit >= 2 || has_history,
        "batch limit must allow CREATE_HISTORY and at least one INSERT"
    );
    let mut chunks = Vec::new();
    let mut rest = pending;
    let mut need_create = !has_history;
    while !rest.is_empty() {
        let max_inserts = if need_create { limit - 1 } else { limit };
        let take = rest.len().min(max_inserts);
        let (head, tail) = rest.split_at(take);
        chunks.push((need_create, head));
        need_create = false;
        rest = tail;
    }
    chunks
}

/// The request body that looks up a single migration record by name.
fn read_history_entry_body(name: &str) -> String {
    format!(
        "{{\"sql\":{},\"params\":[{}]}}",
        json_string(&format!(
            "SELECT name, sha256 FROM {HISTORY} WHERE name = ?1"
        )),
        json_string(name)
    )
}

/// Whether a D1 ID looks like a real database's (a UUID). The IDs of local-only modes do not, and never reach the API.
pub(crate) fn d1_id_ok(id: &str) -> bool {
    let parts: Vec<&str> = id.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts
            .iter()
            .all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The D1 database that the resolved configuration binds to `binding`: (database_id, database_name)
fn database(checked: &Checked, binding: &str) -> Result<(String, Option<String>), String> {
    let list = checked
        .me
        .table
        .get("d1_databases")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let item = list
        .iter()
        .filter_map(|i| i.as_table())
        .find(|t| t.get("binding").and_then(|v| v.as_str()) == Some(binding))
        .ok_or_else(|| {
            let names: Vec<&str> = list
                .iter()
                .filter_map(|i| i.as_table()?.get("binding")?.as_str())
                .collect();
            format!(
                "{} binds no D1 database to {binding} (its D1 bindings: {})",
                checked.words.target,
                if names.is_empty() {
                    "none".to_string()
                } else {
                    names.join(", ")
                }
            )
        })?;
    let id = item
        .get("database_id")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    if !d1_id_ok(&id) {
        return Err(format!("the D1 ID of {binding} in {} ({id}) is not a real database's (a UUID): local-only modes cannot be migrated with the API", checked.words.target));
    }
    Ok((
        id,
        item.get("database_name")
            .and_then(|v| v.as_str())
            .map(str::to_string),
    ))
}

/// The options that say what this run is about, for a command to run next: the database (`flag`, ` --preview` or
/// ` --mode <name>`), the folder of the files and the site. Those that were not given are left out.
pub(crate) fn target_options(flag: &str, from: Option<&Path>, dir: &Path) -> String {
    let mut options = flag.to_string();
    for (name, path) in [
        ("--from", from),
        ("--dir", Some(dir).filter(|dir| *dir != Path::new("."))),
    ] {
        if let Some(path) = path {
            let path = display_text(&path.to_string_lossy()).to_string();
            options.push_str(&format!(" {name} {}", shell_word(&path)));
        }
    }
    options
}

/// A path as one word of a command to copy: in single quotes unless every character is an ordinary one.
pub(crate) fn shell_word(path: &str) -> String {
    let ordinary =
        |c: char| c.is_alphanumeric() || "/._-+:@".contains(c) || (cfg!(windows) && c == '\\');
    if !path.is_empty() && path.chars().all(ordinary) {
        path.to_string()
    } else {
        format!("'{}'", path.replace('\'', r"'\''"))
    }
}

/// Whether the database for Previews is one that production has in a version deployed now, under any name. The comparison with
/// production's part of `cloudflare.rs` was made when the configuration was evaluated.
fn not_in_production(api: &Api, checked: &Checked, binding: &str, db: &str) -> Result<(), String> {
    let name = deploy::worker_name(&checked.me)?;
    let used = production::connections(api, &name, &[production::Kind::D1]).map_err(|why| format!("whether production uses this database is not known, as what the Worker {name} connects to could not be read ({why})"))?;
    match used.iter().find(|d| d.id.eq_ignore_ascii_case(db)) {
        None => Ok(()),
        Some(production) => Err(format!(
            "{binding} in Site::preview is the D1 database ({db}) that production has now: the deployed Worker {name} binds it to {}. Give Previews a database of their own",
            display_text(&production.binding)
        )),
    }
}

/// Why a request did not succeed
enum Failure {
    /// D1 answered and refused it
    Refused(String),
    /// No answer (the connection failed or the answer was lost): it may have been applied
    NoAnswer(String),
}

impl Failure {
    fn text(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Failure::Refused(t) | Failure::NoAnswer(t) => display_text(t),
        }
    }
}

/// Sends one request body; the per-statement results
fn send(api: &Api, db: &str, body: &str) -> Result<Vec<Json>, Failure> {
    let reply = api
        .call(
            "POST",
            &format!("/d1/database/{db}/query"),
            &[],
            Body::Json(body),
        )
        .map_err(Failure::NoAnswer)?;
    if !reply.ok() {
        // A 5xx or an answer that is not D1's may come after the batch was applied: treat it as no answer
        let not_d1 = reply.status >= 500 || reply.json.is_none();
        let text = reply.describe();
        return Err(if not_d1 {
            Failure::NoAnswer(text)
        } else {
            Failure::Refused(text)
        });
    }
    Ok(reply
        .result()
        .map(|r| r.list().to_vec())
        .unwrap_or_default())
}

/// Sends one statement; the per-statement results, or why it failed
fn query(api: &Api, db: &str, sql: &str) -> Result<Vec<Json>, String> {
    send(api, db, &format!("{{\"sql\":{}}}", json_string(sql))).map_err(|f| f.text().into_owned())
}

/// `--mark-applied`: compares, and (unless `plan_only`) records the files not applied yet as applied. Nothing of the
/// files is run. A definition that is missing or different stops before any write.
///
/// Every file is compared, the ones recorded already too (`files`: all of them, in order): what a later file does to a
/// table is checked from the statement that made the table, and that statement may be in a recorded file. Comparing
/// only the files to record let a file made of an `ALTER` or a `DROP` alone be recorded with nothing checked
/// (2026-11-29, review).
fn mark_applied(
    api: &Api,
    db: &str,
    files: &[Migration],
    plan: &Plan,
    has_history: bool,
    plan_only: bool,
) -> Result<ExitCode, String> {
    if plan.pending.is_empty() {
        println!("Nothing to record: every file is applied already");
        return Ok(ExitCode::SUCCESS);
    }
    let live: Vec<(String, String)> = match query(
        api,
        db,
        "SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL",
    ) {
        Ok(results) => rows(&results)
            .iter()
            .filter_map(|r| {
                Some((
                    r.get("name")?.str()?.to_string(),
                    r.get("sql")?.str()?.to_string(),
                ))
            })
            .collect(),
        Err(why) => {
            println!("Failed: reading the database's definitions ({why}). Nothing was written");
            return Ok(ExitCode::from(1));
        }
    };
    let mut problems = 0;
    for (name, found) in compare_all(files, &live) {
        let recorded = !plan.pending.iter().any(|m| m.name == name);
        // A recorded file with nothing wrong is not listed again
        if recorded && found.problems.is_empty() {
            continue;
        }
        println!(
            "  {}{}: {} definition(s) the same in the database{}{}{}{}{}",
            name,
            if recorded { " (recorded already)" } else { "" },
            found.same.len(),
            if found.same.is_empty() {
                String::new()
            } else {
                format!(" ({})", display_text(&found.same.join(", ")))
            },
            if found.altered_later.is_empty() {
                String::new()
            } else {
                format!("; {} altered by a later statement: in the database, definition not compared ({})", found.altered_later.len(), display_text(&found.altered_later.join(", ")))
            },
            if found.dropped_later.is_empty() {
                String::new()
            } else {
                format!(
                    "; {} dropped by a later statement, and gone ({})",
                    found.dropped_later.len(),
                    display_text(&found.dropped_later.join(", "))
                )
            },
            if found.by_name.is_empty() {
                String::new()
            } else {
                format!(
                    "; {} in the database by name, text not compared ({})",
                    found.by_name.len(),
                    display_text(&found.by_name.join(", "))
                )
            },
            if found.not_checked > 0 {
                format!("; {} other statement(s) not checked (rows, and changes to a table that no file makes: that they ran is yours to know)", found.not_checked)
            } else {
                String::new()
            }
        );
        for problem in &found.problems {
            println!("    {problem}");
        }
        problems += found.problems.len();
    }
    if problems > 0 {
        println!("Failed: {problems} problem(s). Nothing was recorded: files are marked as applied only when the database is what all the files leave");
        return Ok(ExitCode::from(1));
    }
    if plan_only {
        println!(
            "Plan: {} file(s) to record as applied, without running them. Nothing was written",
            plan.pending.len()
        );
        return Ok(ExitCode::SUCCESS);
    }
    let mut recorded_count = 0;
    for (create_history, chunk) in
        mark_applied_chunks(&plan.pending, has_history, MARK_APPLIED_BATCH_LIMIT)
    {
        let body = mark_applied_body(create_history, chunk);
        if let Err(failure) = send(api, db, &body) {
            println!(
                "{}",
                mark_applied_failure(create_history, chunk, &failure, recorded_count)
            );
            return Ok(ExitCode::from(1));
        }
        for m in chunk {
            println!("  recorded as applied (not run): {}", m.name);
        }
        recorded_count += chunk.len();
    }
    println!("Recorded {} file(s)", plan.pending.len());
    Ok(ExitCode::SUCCESS)
}

/// Formats the failure message for a `--mark-applied` batch.
fn mark_applied_failure(
    create_history: bool,
    chunk: &[Migration],
    failure: &Failure,
    recorded_count: usize,
) -> String {
    let first = &chunk[0].name;
    let last = &chunk[chunk.len() - 1].name;
    let range = if chunk.len() == 1 {
        first.clone()
    } else {
        format!("{first} to {last}")
    };
    let action = if create_history {
        format!("creating the history table {HISTORY} and recording {range}")
    } else {
        format!("recording {range}")
    };
    let why = failure.text();
    match failure {
        Failure::Refused(_) => {
            if create_history {
                format!("Failed: {action} ({why}). Nothing was recorded")
            } else if chunk.len() == 1 {
                format!("Failed: {action} ({why}). {recorded_count} file(s) were recorded before it; run the command again to see what is left")
            } else {
                format!("Failed: {action} ({why}). The chunk ({first} to {last}) was not recorded; {recorded_count} file(s) were recorded before it; run the command again to see what is left")
            }
        }
        Failure::NoAnswer(_) => {
            if create_history {
                format!("Failed: {action} (no answer: {why}). The result is unknown; run the command again to see what is left")
            } else if chunk.len() == 1 {
                format!("Failed: {action} (no answer: {why}). {recorded_count} file(s) were recorded before it; run the command again to see what is left")
            } else {
                format!("Failed: {action} (no answer: {why}). The result of the chunk ({first} to {last}) is unknown; {recorded_count} file(s) were recorded before it; run the command again to see what is left")
            }
        }
    }
}

/// Which history tables the database has: (Hermet's, Wrangler's)
fn history_tables(api: &Api, db: &str) -> Result<(bool, bool), String> {
    let results = query(api, db, &format!("SELECT name FROM sqlite_master WHERE type = 'table' AND name IN ('{HISTORY}', '{WRANGLER_HISTORY}')"))?;
    let names: Vec<String> = rows(&results)
        .iter()
        .filter_map(|r| r.get("name")?.str().map(str::to_string))
        .collect();
    Ok((
        names.iter().any(|n| n == HISTORY),
        names.iter().any(|n| n == WRANGLER_HISTORY),
    ))
}

/// The rows of the last statement's result
fn rows(results: &[Json]) -> Vec<Json> {
    results
        .last()
        .and_then(|r| r.get("results"))
        .map(|r| r.list().to_vec())
        .unwrap_or_default()
}

fn read_history(api: &Api, db: &str) -> Result<Vec<(String, String)>, String> {
    let results = query(
        api,
        db,
        &format!("SELECT name, sha256 FROM {HISTORY} ORDER BY name"),
    )?;
    Ok(rows(&results)
        .iter()
        .filter_map(|r| {
            Some((
                r.get("name")?.str()?.to_string(),
                r.get("sha256")?.str()?.to_string(),
            ))
        })
        .collect())
}

fn read_history_entry(api: &Api, db: &str, name: &str) -> Result<Option<(String, String)>, String> {
    let results =
        send(api, db, &read_history_entry_body(name)).map_err(|f| f.text().into_owned())?;
    Ok(rows(&results).iter().find_map(|r| {
        Some((
            r.get("name")?.str()?.to_string(),
            r.get("sha256")?.str()?.to_string(),
        ))
    }))
}

pub(crate) fn run(args: &[String]) -> Result<ExitCode, String> {
    let usage = "usage: hermet d1 migrate <BINDING> [--mode <name> | --preview] [--from <folder>] [--plan | --check | --mark-applied [--plan]] [--dir <site folder>]";
    let Some(("migrate", args)) = args.split_first().map(|(a, rest)| (a.as_str(), rest)) else {
        return Err(usage.to_string());
    };
    // --from, --plan, --check, --mark-applied and --preview are this command's; the rest (--mode, --dir) are read as by deploy
    let (mut from, mut plan_only, mut check, mut mark, mut preview, mut rest) =
        (None, false, false, false, false, Vec::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--plan" | "--dry-run" => plan_only = true,
            // The plan, and an exit status that says whether anything is left to apply
            "--check" => (plan_only, check) = (true, true),
            // Record the files as applied without running them, after comparing their definitions with the database's
            "--mark-applied" => mark = true,
            // The database of the site's Previews (Site::preview)
            "--preview" => preview = true,
            "--from" => {
                from = Some(PathBuf::from(
                    it.next()
                        .filter(|v| !v.starts_with("--"))
                        .ok_or("missing value for --from")?,
                ))
            }
            _ => rest.push(a.clone()),
        }
    }
    if check && mark {
        // --check answers "is anything left to apply" with its exit status; with --mark-applied it would answer 0 while files are left
        return Err("d1 migrate: --check and --mark-applied cannot be used together (use --mark-applied --plan to see the comparison)".to_string());
    }
    let deploy::Options {
        env,
        dir,
        rest: words,
        input,
    } = deploy::options(&rest, "d1 migrate", true)?;
    if preview && env.is_some() {
        return Err("d1 migrate: --preview and --mode cannot be used together (Previews are made from the mode default)".to_string());
    }
    let binding = match words.as_slice() {
        [b] => *b,
        _ => return Err(usage.to_string()),
    };
    let folder = match &from {
        Some(from) => dir.join(from),
        None => dir.join("db/migrations").join(binding),
    };
    // The files first: a folder that cannot be read in order stops before the checks and any API call
    let files = read_folder(&folder)?;
    if files.is_empty() {
        println!(
            "No migration files in {}. {}",
            display_text(&folder.to_string_lossy()),
            deploy::NO_API
        );
        return Ok(ExitCode::from(1));
    }
    let auth = Authentication::prepare(&dir, input)?;
    let checked = if preview {
        deploy::guard_preview(&dir, false, deploy::NO_API)?
    } else {
        deploy::guard(&dir, env.as_deref(), false, false, deploy::NO_API)?
    };
    let Some(checked) = checked else {
        return Ok(ExitCode::from(1));
    };
    let (db, db_name) = match database(&checked, binding) {
        Ok(found) => found,
        Err(why) => {
            println!("Failed: {}. {}", display_text(&why), deploy::NO_API);
            return Ok(ExitCode::from(1));
        }
    };
    let Some(api) = deploy::connect(
        auth.acquire(checked.me.account_id())?,
        &checked.me,
        &checked.words,
    ) else {
        return Ok(ExitCode::from(1));
    };
    // In every command that is suggested below: without one of them, the command can be about another database, other files
    // or another site
    let same = target_options(&checked.words.flag, from.as_deref(), &dir);
    // Before the database is read: it may be production's
    if preview {
        if let Err(why) = not_in_production(&api, &checked, binding, &db) {
            println!("Failed: {why}. No migration was applied");
            return Ok(ExitCode::from(1));
        }
    }
    println!(
        "Database: {binding} -> {} ({db}), {}",
        display_text(db_name.as_deref().unwrap_or("unnamed")),
        checked.words.target
    );
    println!(
        "Migrations: {} ({} file(s))",
        display_text(&folder.to_string_lossy()),
        files.len()
    );
    let (has_history, has_wrangler) = match history_tables(&api, &db) {
        Ok(found) => found,
        Err(why) => {
            println!("Failed: reading the database's tables ({why}). No migration was applied");
            return Ok(ExitCode::from(1));
        }
    };
    if has_wrangler && !has_history && !mark {
        println!("Failed: this database has Wrangler's migration history ({WRANGLER_HISTORY}) and none of Hermet's: its files would run a second time. To start on it, record them as applied without running them: hermet d1 migrate {binding}{same} --mark-applied (--plan with it shows the comparison first). No migration was applied");
        return Ok(ExitCode::from(1));
    }
    if has_wrangler && !has_history {
        println!("  (this database has Wrangler's migration history, {WRANGLER_HISTORY}, and none of Hermet's: --mark-applied runs nothing, and Wrangler's table is left as it is)");
    }
    let recorded = if has_history {
        match read_history(&api, &db) {
            Ok(r) => r,
            Err(why) => {
                println!("Failed: reading {HISTORY} ({why}). No migration was applied");
                return Ok(ExitCode::from(1));
            }
        }
    } else {
        Vec::new()
    };
    let all_files = files.clone();
    let plan = match plan(files, &recorded) {
        Ok(p) => p,
        Err(why) => {
            println!("Failed: {why}. No migration was applied");
            return Ok(ExitCode::from(1));
        }
    };
    for name in &plan.applied {
        println!("  applied already: {name}");
    }
    for name in &plan.unknown {
        println!("  recorded, no file: {} (left alone)", display_text(name));
    }
    if mark {
        return mark_applied(&api, &db, &all_files, &plan, has_history, plan_only);
    }
    if plan_only {
        if !has_history {
            println!(
                "  ({HISTORY} does not exist yet: nothing is applied; the first run creates it)"
            );
        }
        for m in &plan.pending {
            println!(
                "  to apply: {} ({} bytes, sha256 {})",
                m.name,
                m.sql.len(),
                &m.sha256[..12]
            );
        }
        println!(
            "Plan: {} file(s) to apply. Nothing was written",
            plan.pending.len()
        );
        if check && !plan.pending.is_empty() {
            println!(
                "Not applied yet: {}. Apply with: hermet d1 migrate {binding}{same}",
                plan.pending
                    .iter()
                    .map(|m| m.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            return Ok(ExitCode::from(1));
        }
        return Ok(ExitCode::SUCCESS);
    }
    if plan.pending.is_empty() {
        println!("Nothing to apply");
        return Ok(ExitCode::SUCCESS);
    }
    if !has_history {
        if let Err(why) = query(&api, &db, CREATE_HISTORY) {
            println!(
                "Failed: creating the history table {HISTORY} ({why}). No migration was applied"
            );
            return Ok(ExitCode::from(1));
        }
    }
    let total = plan.pending.len();
    for (i, m) in plan.pending.iter().enumerate() {
        let left = total - i - 1;
        match send(&api, &db, &apply_body(m)) {
            Ok(_) => {}
            Err(failure) => {
                // Look up only this migration in the history: a lost answer may hide a batch that was applied
                match read_history_entry(&api, &db, &m.name) {
                    Ok(Some((name, sha))) if name == m.name && sha == m.sha256 => {
                        println!(
                            "  applied: {} (the answer was lost: {}; its record is in {HISTORY})",
                            m.name,
                            failure.text()
                        );
                        continue;
                    }
                    Ok(_) => match failure {
                        Failure::Refused(ref text) => {
                            // D1's wording when a piece of the file between ';' holds no statement (checked 2026-11-27)
                            if text.contains("did not contain a statement") {
                                println!("  (D1 refuses a file that ends inside a comment, or whose text after its last ; is only comments: move a closing comment before the last statement)");
                            }
                            println!("Failed: {} (D1 refused it: {}). It was not applied (no record, and D1 applies a file together with its record or not at all), and neither were the {left} file(s) after it", m.name, failure.text());
                        }
                        // No answer and no record yet: D1 may still be applying it, and its record would come with it
                        Failure::NoAnswer(_) => {
                            println!("Failed: {} (no answer: {}). There is no record of it yet, but D1 may still be applying it. The result is unknown: run hermet d1 migrate {binding}{same} --plan before anything else (a record that shows up means it was applied). The {left} file(s) after it were not sent", m.name, failure.text());
                        }
                    },
                    Err(why) => {
                        println!("Failed: {} ({}), and the history could not be read to tell whether it was applied ({why}). The result is unknown: run hermet d1 migrate {binding}{same} --plan once the database answers, before anything else", m.name, failure.text());
                    }
                }
                return Ok(ExitCode::from(1));
            }
        }
        // The record must be there (the batch had it); read it back by name before the next file
        match read_history_entry(&api, &db, &m.name) {
            Ok(Some((name, sha))) if name == m.name && sha == m.sha256 => {
                println!("  applied: {}", m.name)
            }
            Ok(_) => {
                println!("Failed: {} was accepted, but its record is not in {HISTORY}. Stopped before the {left} file(s) after it", m.name);
                return Ok(ExitCode::from(1));
            }
            Err(why) => {
                println!("Failed: {} was accepted, but the history could not be read back ({why}). Run the command again: a recorded file is skipped", m.name);
                return Ok(ExitCode::from(1));
            }
        }
    }
    println!("Applied {total} file(s)");
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(number: u64, name: &str, sql: &str) -> Migration {
        Migration {
            number,
            name: name.to_string(),
            sql: sql.to_string(),
            sha256: hermet_syntax::hex(&hermet_syntax::sha256(sql.as_bytes())),
        }
    }

    fn live(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(n, d)| (n.to_string(), d.to_string()))
            .collect()
    }

    /// The shop's shape: a table one file makes and a later file alters. The table must be in the database, and so must
    /// the column the later file adds; its definition is not compared
    #[test]
    fn an_altered_table_must_still_be_in_the_database() {
        let file = "CREATE TABLE products (id TEXT PRIMARY KEY);\nCREATE INDEX products_id ON products (id);";
        let following = vec![
            "ALTER TABLE products ADD COLUMN sold_out_purged_at INTEGER NOT NULL DEFAULT 0"
                .to_string(),
        ];
        // A database without the table (a new one, or the wrong one): two problems, nothing passes
        let found = compare(file, &following, &[]);
        assert_eq!(found.problems.len(), 2, "{:?}", found.problems);
        assert!(
            found.problems[0].contains("products is not in the database")
                && found.problems[0].contains("it must be there"),
            "{}",
            found.problems[0]
        );
        assert_eq!(found.problems[1], "products_id is not in the database");
        assert!(found.same.is_empty() && found.altered_later.is_empty());
        // The table as the first file made it, without the later column (0004 was not run)
        let before = live(&[
            ("products", "CREATE TABLE products (id TEXT PRIMARY KEY)"),
            ("products_id", "CREATE INDEX products_id ON products (id)"),
        ]);
        let found = compare(file, &following, &before);
        assert!(
            found.problems.len() == 1
                && found.problems[0].contains("products has no column sold_out_purged_at"),
            "{:?}",
            found.problems
        );
        // A column whose name only contains the added one does not count
        let near = live(&[
            (
                "products",
                "CREATE TABLE products (id TEXT PRIMARY KEY, not_sold_out_purged_at_all INTEGER)",
            ),
            ("products_id", "CREATE INDEX products_id ON products (id)"),
        ]);
        assert_eq!(compare(file, &following, &near).problems.len(), 1);
        // As SQLite stores it after the ALTER: the column appended. The index is compared as written
        let after = live(&[("products", "CREATE TABLE products (id TEXT PRIMARY KEY, sold_out_purged_at INTEGER NOT NULL DEFAULT 0)"), ("products_id", "CREATE INDEX products_id ON products (id)")]);
        let found = compare(file, &following, &after);
        assert!(found.problems.is_empty(), "{:?}", found.problems);
        assert_eq!(
            (found.altered_later.as_slice(), found.same.as_slice()),
            (
                &["products".to_string()][..],
                &["products_id".to_string()][..]
            )
        );
        // A later statement that drops a column (here, the one added): the table must be there, its columns are not looked
        // at, and it may be defined exactly as it was made
        let dropped_column = vec![
            following[0].clone(),
            "ALTER TABLE products DROP COLUMN sold_out_purged_at".to_string(),
        ];
        assert!(compare(file, &dropped_column, &before).problems.is_empty());
        assert_eq!(compare(file, &dropped_column, &[]).problems.len(), 2);
        // A later statement that only renames a column: a table still defined as the file made it was not altered
        let renamed_column = vec!["ALTER TABLE products RENAME COLUMN id TO code".to_string()];
        let found = compare(file, &renamed_column, &before);
        assert!(
            found.problems.len() == 1
                && found.problems[0].contains("products has no column code in the database"),
            "{:?}",
            found.problems
        );
        // As SQLite 3.53 stores them after the rename (taken from a real database): the index is rewritten too, so it is
        // looked for and not compared
        let after_rename = live(&[
            ("products", "CREATE TABLE products (code TEXT PRIMARY KEY)"),
            ("products_id", "CREATE INDEX products_id ON products (code)"),
        ]);
        let found = compare(file, &renamed_column, &after_rename);
        assert!(found.problems.is_empty(), "{:?}", found.problems);
        assert_eq!(found.altered_later, ["products", "products_id"]);
        // Without the index: a problem
        assert_eq!(
            compare(file, &renamed_column, &after_rename[..1])
                .problems
                .len(),
            1
        );
        // A trigger of the table's name listed before it does not hide the table
        let with_trigger = live(&[
            (
                "products",
                "CREATE TRIGGER products AFTER INSERT ON other BEGIN SELECT 1; END",
            ),
            ("products", "CREATE TABLE products (code TEXT PRIMARY KEY)"),
            ("products_id", "CREATE INDEX products_id ON products (code)"),
        ]);
        assert!(compare(file, &renamed_column, &with_trigger)
            .problems
            .is_empty());
        // An index whose table cannot be read is compared as written (and is not taken for a table)
        let odd = "CREATE INDEX odd";
        assert_eq!(
            compare(odd, &[], &[]).problems,
            ["odd is not in the database"]
        );
    }

    /// Making a table again (new table, copy, drop the old one, rename): the old one is gone, the new one must be in the
    /// database under its last name with the definition it was made with
    #[test]
    fn a_table_made_again_is_looked_for_under_its_last_name() {
        let file = "CREATE TABLE notes_new (id INTEGER PRIMARY KEY, body TEXT NOT NULL);\nINSERT INTO notes_new SELECT id, body FROM notes;\nDROP TABLE notes;\nALTER TABLE notes_new RENAME TO notes;";
        // Nothing in the database: refused
        let found = compare(file, &[], &[]);
        assert_eq!(found.problems, ["notes is not in the database"]);
        // As SQLite stores a renamed table (its new name in quotes)
        let renamed = live(&[(
            "notes",
            "CREATE TABLE \"notes\" (id INTEGER PRIMARY KEY, body TEXT NOT NULL)",
        )]);
        let found = compare(file, &[], &renamed);
        assert!(
            found.problems.is_empty() && found.same == ["notes"] && found.not_checked == 3,
            "{:?} {:?}",
            found.problems,
            found.same
        );
        // The old table, still as the earlier file made it (this file was not run): another definition
        let old = live(&[(
            "notes",
            "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT)",
        )]);
        assert!(compare(file, &[], &old).problems[0].contains("notes is defined differently"));
        // The earlier file, with this one following: its table is dropped later, so it is not looked for; its index went with it
        let following = statements(file);
        let found = compare("CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT);\nCREATE INDEX notes_body ON notes (body);", &following, &renamed);
        assert!(
            found.problems.is_empty() && found.dropped_later == ["notes", "notes_body"],
            "{:?} {:?}",
            found.problems,
            found.dropped_later
        );
        // An index on a table renamed later is looked for (not compared: SQLite rewrites it)
        let file =
            "CREATE TABLE a (x TEXT);\nCREATE INDEX a_x ON a (x);\nALTER TABLE a RENAME TO b;";
        assert_eq!(
            compare(file, &[], &live(&[("b", "CREATE TABLE \"b\" (x TEXT)")]))
                .problems
                .len(),
            1
        );
        let found = compare(
            file,
            &[],
            &live(&[
                ("b", "CREATE TABLE \"b\" (x TEXT)"),
                ("a_x", "CREATE INDEX a_x ON \"b\" (x)"),
            ]),
        );
        assert!(
            found.problems.is_empty() && found.same == ["b"] && found.altered_later == ["a_x"],
            "{:?}",
            found.problems
        );
    }

    /// With what a real SQLite keeps (tests/fixtures/mark-applied-sqlite.json, written by the script next to it): for each
    /// set of files, the database after all of them is accepted, and the database after only the first k of them is
    /// refused whenever its tables and indexes differ from the final ones. The cases this cannot tell are listed, with
    /// why; a case that starts being told must leave the list.
    #[test]
    fn a_database_that_holds_less_than_the_files_leave_is_refused() {
        // (case, files applied): what --mark-applied does not see
        // - A view made again under its name with another text: a view is looked for by name, its text is not compared
        // - A table renamed away and back, with only the first file run: the same tables as after all three, and the
        //   texts differ only in the quotes SQLite writes around a name it renamed, which are not compared
        const NOT_TOLD: [(&str, usize); 2] = [
            ("a view dropped and made again with another text", 1),
            ("a table that others refer to is renamed away and back", 1),
        ];
        let json =
            crate::json::Json::parse(include_str!("../tests/fixtures/mark-applied-sqlite.json"))
                .unwrap();
        let mut wrong = Vec::new();
        let cases = json.get("cases").unwrap().list();
        // The samples' own files are among the cases
        assert!(
            cases.len() >= 42
                && cases
                    .iter()
                    .filter(|c| c
                        .get("name")
                        .and_then(|n| n.str())
                        .is_some_and(|n| n.starts_with("examples/")))
                    .count()
                    == 3
        );
        for case in cases {
            let name = case.get("name").unwrap().str().unwrap();
            let files: Vec<String> = case
                .get("files")
                .unwrap()
                .list()
                .iter()
                .map(|f| f.str().unwrap().to_string())
                .collect();
            // A sample's files are copied into the fixture: when they change, the fixture is written again
            if let Some(sample) = name.strip_prefix("examples/") {
                let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../examples")
                    .join(sample)
                    .join("db/migrations/DB");
                let now: Vec<String> = read_folder(&folder)
                    .unwrap()
                    .into_iter()
                    .map(|m| m.sql)
                    .collect();
                assert!(now == files, "the migration files of examples/{sample} changed: run node crates/hermet-cli/tests/fixtures/mark-applied-sqlite.mjs");
            }
            let states: Vec<Vec<(String, String)>> = case
                .get("states")
                .unwrap()
                .list()
                .iter()
                .map(|st| {
                    st.list()
                        .iter()
                        .map(|row| {
                            (
                                row.list()[0].str().unwrap().to_string(),
                                row.list()[1].str().unwrap().to_string(),
                            )
                        })
                        .collect()
                })
                .collect();
            let last = states.last().unwrap();
            let migrations: Vec<Migration> = files
                .iter()
                .enumerate()
                .map(|(i, sql)| m(i as u64 + 1, &format!("{:04}_file.sql", i + 1), sql))
                .collect();
            for (k, state) in states.iter().enumerate() {
                // As mark_applied compares: every file, whichever of them are recorded already
                let problems: Vec<String> = compare_all(&migrations, state)
                    .into_iter()
                    .flat_map(|(_, found)| found.problems)
                    .collect();
                let differs = state != last;
                let told = !problems.is_empty();
                let listed = NOT_TOLD.contains(&(name, k));
                if told != differs && !listed {
                    wrong.push(format!("{name}, {k} of {} file(s) applied: the database {} the final one, but {} problem(s) {:?}", files.len(), if differs { "differs from" } else { "is" }, problems.len(), problems));
                }
                if listed && told == differs {
                    wrong.push(format!("{name}, {k} file(s) applied: listed as not told, but it is told now (take it off the list)"));
                }
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    #[test]
    fn file_names() {
        assert_eq!(migration_number("0001_snapshots.sql"), Some(1));
        assert_eq!(migration_number("20261127_add-index_2.sql"), Some(20261127));
        for bad in [
            "001_x.sql",
            "0001_.sql",
            "0001.sql",
            "0001_X.sql",
            "0001_a b.sql",
            "0001_x.SQL",
            "x_0001.sql",
            "0001_x'.sql",
        ] {
            assert_eq!(migration_number(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_folder_is_read_in_number_order_and_unclear_order_stops() {
        let dir = std::env::temp_dir().join(format!("hermet-d1-folder-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("0010_b.sql"), "CREATE TABLE b (x);").unwrap();
        fs::write(dir.join("0002_a.sql"), "CREATE TABLE a (x);").unwrap();
        fs::write(dir.join("README.md"), "not SQL").unwrap();
        let got = read_folder(&dir).unwrap();
        assert_eq!(
            got.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["0002_a.sql", "0010_b.sql"]
        );
        assert_eq!(got[0].sha256.len(), 64);
        fs::write(dir.join("0002_c.sql"), "CREATE TABLE c (x);").unwrap();
        assert!(read_folder(&dir).unwrap_err().contains("same number (2)"));
        fs::remove_file(dir.join("0002_c.sql")).unwrap();
        fs::write(dir.join("schema.sql"), "CREATE TABLE s (x);").unwrap();
        assert!(read_folder(&dir)
            .unwrap_err()
            .contains("schema.sql: a migration file is named"));
        fs::remove_file(dir.join("schema.sql")).unwrap();
        fs::write(dir.join("0003_empty.sql"), " \n").unwrap();
        assert!(read_folder(&dir)
            .unwrap_err()
            .contains("0003_empty.sql is empty"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_is_split_into_statements_and_definitions_are_compared_in_one_form() {
        let file = "-- the products; and a note\nCREATE TABLE IF NOT EXISTS products (\n  id TEXT PRIMARY KEY, -- the key; not a split\n  name TEXT NOT NULL DEFAULT 'a;b'\n);\n/* rows */ INSERT INTO products VALUES ('1', 'it''s; here');\nCREATE INDEX IF NOT EXISTS by_name ON products (name);\n";
        let parts = statements(file);
        assert_eq!(parts.len(), 3, "{parts:?}");
        assert!(
            parts[0].starts_with("CREATE TABLE")
                && parts[0].contains("'a;b'")
                && !parts[0].contains("the key"),
            "{}",
            parts[0]
        );
        assert_eq!(parts[1], "INSERT INTO products VALUES ('1', 'it''s; here')");
        assert_eq!(
            definition(&parts[0]),
            Some((
                "products".into(),
                "CREATE TABLE products(id TEXT PRIMARY KEY,name TEXT NOT NULL DEFAULT 'a;b')"
                    .into()
            ))
        );
        assert_eq!(definition(&parts[1]), None);
        // As sqlite_master holds them: on one line, a renamed table's name in quotes
        assert_eq!(
            definition(
                "CREATE TABLE \"products\" (id TEXT PRIMARY KEY, name TEXT NOT NULL DEFAULT 'a;b')"
            ),
            definition(&parts[0])
        );
        assert_eq!(
            definition("create unique index u on t(a , b)").unwrap(),
            (
                "u".to_string(),
                "CREATE UNIQUE INDEX u on t(a,b)".to_string()
            )
        );
        // Inside quotes nothing is made alike: these are three different defaults, and a quoted name keeps its spaces
        let with = |default: &str| {
            definition(&format!("CREATE TABLE t (a TEXT DEFAULT {default})"))
                .unwrap()
                .1
        };
        assert_eq!(with("'a, b'"), "CREATE TABLE t(a TEXT DEFAULT 'a, b')");
        assert!(
            with("'a, b'") != with("'a,b'")
                && with("'a  b'") != with("'a b'")
                && with("'( x )'") != with("'(x)'")
        );
        assert_eq!(
            with("'it''s , here'"),
            "CREATE TABLE t(a TEXT DEFAULT 'it''s , here')"
        );
        assert_eq!(
            normalized("  CREATE   TABLE t ( \"a  b\" TEXT ,\n  c TEXT )  "),
            "CREATE TABLE t(\"a  b\" TEXT,c TEXT)"
        );
        // What a later statement changes
        assert_eq!(
            changes("drop table if exists \"drafts\""),
            Some(Change::DropTable("drafts".to_string()))
        );
        assert_eq!(
            changes("ALTER TABLE notes ADD COLUMN body TEXT"),
            Some(Change::AddColumn {
                table: "notes".to_string(),
                column: "body".to_string()
            })
        );
        assert_eq!(
            changes("alter table notes add \"my col\" TEXT"),
            Some(Change::AddColumn {
                table: "notes".to_string(),
                column: "my col".to_string()
            })
        );
        assert_eq!(
            changes("ALTER TABLE main.new_notes RENAME TO notes"),
            Some(Change::RenameTable {
                from: "new_notes".to_string(),
                to: "notes".to_string()
            })
        );
        let (notes, body) = ("notes".to_string(), "body".to_string());
        assert_eq!(
            changes("ALTER TABLE notes DROP COLUMN body"),
            Some(Change::DropColumn {
                table: notes.clone(),
                column: body.clone()
            })
        );
        assert_eq!(
            changes("ALTER TABLE notes DROP body"),
            Some(Change::DropColumn {
                table: notes.clone(),
                column: body.clone()
            })
        );
        assert_eq!(
            changes("ALTER TABLE notes RENAME body TO \"the text\""),
            Some(Change::RenameColumn {
                table: notes.clone(),
                from: body.clone(),
                to: "the text".to_string()
            })
        );
        assert_eq!(
            changes("ALTER TABLE notes ALTER COLUMN body SET DEFAULT 1"),
            None
        );
        assert_eq!(
            changes("ALTER TABLE notes RENAME COLUMN body TO text"),
            Some(Change::RenameColumn {
                table: "notes".to_string(),
                from: "body".to_string(),
                to: "text".to_string()
            })
        );
        assert_eq!(
            changes("DROP INDEX by_name"),
            Some(Change::DropIndex("by_name".to_string()))
        );
        assert_eq!(changes("INSERT INTO t VALUES ('DROP TABLE t')"), None);
        // Names: quoted with spaces, bracketed, with a schema
        assert_eq!(
            leading_name("\"my table\" (a TEXT)"),
            ("my table".to_string(), " (a TEXT)")
        );
        assert_eq!(
            leading_name("[my table](a TEXT)"),
            ("my table".to_string(), "(a TEXT)")
        );
        assert_eq!(
            leading_name("main.products(a TEXT)"),
            ("products".to_string(), "(a TEXT)")
        );
        assert_eq!(
            leading_name("\"main\".\"a \"\"b\"\"\" x"),
            ("a \"b\"".to_string(), " x")
        );
        assert_eq!(
            definition("CREATE TABLE main.\"my table\" (a TEXT)"),
            Some((
                "my table".to_string(),
                "CREATE TABLE my table(a TEXT)".to_string()
            ))
        );
        assert_eq!(
            index_table("CREATE INDEX by_name ON products(name)", "by_name"),
            Some("products".to_string())
        );
        assert_eq!(index_table("CREATE TABLE t(a TEXT)", "t"), None);

        let live = vec![
            (
                "products".to_string(),
                "CREATE TABLE products (id TEXT PRIMARY KEY, name TEXT NOT NULL DEFAULT 'a;b')"
                    .to_string(),
            ),
            (
                "by_name".to_string(),
                "CREATE INDEX by_name ON products (name)".to_string(),
            ),
        ];
        let found = compare(file, &[], &live);
        assert_eq!(
            (
                found.same.as_slice(),
                found.problems.len(),
                found.not_checked
            ),
            (&["products".to_string(), "by_name".to_string()][..], 0, 1)
        );
        // sqlite_master keeps the comments the table was created with (here, another comment than the file's)
        let commented = vec![("products".to_string(), "CREATE TABLE products (\n  id TEXT PRIMARY KEY,\n  -- 名前; a note of its time\n  name TEXT NOT NULL DEFAULT 'a;b'\n)".to_string()), live[1].clone()];
        assert!(compare(file, &[], &commented).problems.is_empty());
        // A column the database does not have, and an index it lacks
        let found = compare("CREATE TABLE products (id TEXT PRIMARY KEY, name TEXT NOT NULL DEFAULT 'a;b', price INTEGER);\nCREATE INDEX by_price ON products (price);", &[], &live);
        assert!(
            found.same.is_empty()
                && found.problems.len() == 2
                && found.problems[0].contains("products is defined differently")
                && found.problems[1] == "by_price is not in the database",
            "{:?}",
            found.problems
        );
        // A table dropped by a later statement of the same file, and an index dropped by a following file: not looked for.
        // An index is compared whether or not its table gets a column later
        let following = vec![
            "DROP INDEX by_name".to_string(),
            "ALTER TABLE other ADD COLUMN x".to_string(),
        ];
        let found = compare("CREATE TABLE tmp (id TEXT);\nCREATE INDEX by_name ON products (name);\nCREATE INDEX o ON other (x);\nCREATE INDEX missing ON products (id);\nDROP TABLE tmp;", &following, &live);
        assert_eq!(found.dropped_later, ["tmp"]);
        // by_name is in this database, though the following file drops it: that file was not run
        assert_eq!(found.problems, ["by_name is still in the database, though a later statement drops it: that statement was not run", "o is not in the database", "missing is not in the database"]);
        let without: Vec<(String, String)> = live
            .iter()
            .filter(|(n, _)| n != "by_name")
            .cloned()
            .collect();
        assert_eq!(
            compare(
                "CREATE INDEX by_name ON products (name);",
                &following,
                &without
            )
            .dropped_later,
            ["by_name"]
        );
        // The columns of a stored definition: names only, table constraints left out
        assert_eq!(columns_of("CREATE TABLE t(id TEXT PRIMARY KEY,\"my col\" TEXT DEFAULT 'a, b',n NUMERIC(10,2) CHECK (n > 0),other_id TEXT REFERENCES other(id),PRIMARY KEY(id),FOREIGN KEY(other_id) REFERENCES other(id))"), ["id", "my col", "n", "other_id"]);
        // The name is found whatever its letter case; a definition that differs only in the name's case is still different
        let found = compare(
            "CREATE TABLE Products (id TEXT PRIMARY KEY, name TEXT NOT NULL DEFAULT 'a;b');",
            &[],
            &live,
        );
        assert!(
            found.problems.len() == 1
                && found.problems[0].contains("Products is defined differently"),
            "{:?}",
            found.problems
        );
    }

    /// The foreign-key targets of a definition, as SQLite rewrites them (#54): the word inside quotes is not one, a
    /// name in any quotes is read without them, and the rest of the text is left as it is.
    #[test]
    fn foreign_key_targets_are_read_and_follow_later_renames() {
        let def = |sql: &str| definition(sql).unwrap().1;
        let targets = |sql: &str| {
            references(&def(sql))
                .into_iter()
                .map(|r| (r.table, r.columns))
                .collect::<Vec<_>>()
        };
        let t = |table: &str, columns: &[&str]| {
            (
                table.to_string(),
                columns.iter().map(|c| c.to_string()).collect::<Vec<_>>(),
            )
        };
        assert_eq!(
            targets("CREATE TABLE c (a REFERENCES a(id), b INT references  \"b c\" , d REFERENCES [d](`x`, \"y z\"), FOREIGN KEY (a) REFERENCES a (id) ON DELETE CASCADE, e REFERENCES e)"),
            [t("a", &["id"]), t("b c", &[]), t("d", &["x", "y z"]), t("a", &["id"]), t("e", &[])]
        );
        // Not targets: the word in a default's text, in a quoted name, as part of a longer name; a name in another script is read
        assert_eq!(targets("CREATE TABLE c (t TEXT DEFAULT 'REFERENCES a(id)', \"REFERENCES x\" INT, my_references INT, references_to INT, k REFERENCES 表(名前))"), [t("表", &["名前"])]);
        assert!(targets("CREATE TABLE c (id INTEGER PRIMARY KEY)").is_empty());

        // Later statements: a rename by name, twice; a column the target lists; nothing for a column it does not list
        let later = [
            "ALTER TABLE a RENAME TO b".to_string(),
            "ALTER TABLE b RENAME COLUMN id TO code".to_string(),
            "ALTER TABLE b RENAME COLUMN n TO m".to_string(),
            "ALTER TABLE b RENAME TO \"c d\"".to_string(),
        ];
        let later: Vec<&String> = later.iter().collect();
        let as_made = def("CREATE TABLE child (x REFERENCES a(id), y REFERENCES other(id))");
        assert_eq!(
            with_references(&as_made, |r| {
                let (t, c, _) = reference_after(r, &later);
                (t, c)
            }),
            "CREATE TABLE child(x REFERENCES \"c d\"(\"code\"),y REFERENCES \"other\"(\"id\"))"
        );

        // In compare: the database after the renames is the same; before them, or with another target, it is not
        let files = ["CREATE TABLE a (id INTEGER PRIMARY KEY, n INT);\nCREATE TABLE child (x REFERENCES a(id), y TEXT DEFAULT 'a, b')".to_string()];
        let following = [
            "ALTER TABLE a RENAME TO b".to_string(),
            "ALTER TABLE b RENAME COLUMN id TO code".to_string(),
        ];
        let live = |child: &str| {
            vec![
                (
                    "b".to_string(),
                    "CREATE TABLE \"b\" (code INTEGER PRIMARY KEY, n INT)".to_string(),
                ),
                ("child".to_string(), child.to_string()),
            ]
        };
        let found = compare(
            &files[0],
            &following,
            &live("CREATE TABLE child (x REFERENCES \"b\"(code), y TEXT DEFAULT 'a, b')"),
        );
        assert!(
            found.problems.is_empty() && found.same == ["child"] && found.altered_later == ["b"],
            "{:?} {:?}",
            found.problems,
            found.same
        );
        for other in ["CREATE TABLE child (x REFERENCES a(id), y TEXT DEFAULT 'a, b')", "CREATE TABLE child (x REFERENCES \"b\"(id), y TEXT DEFAULT 'a, b')", "CREATE TABLE child (x REFERENCES \"b\"(code), y TEXT DEFAULT 'a,b')", "CREATE TABLE child (x REFERENCES \"b\"(code) ON DELETE CASCADE, y TEXT DEFAULT 'a, b')"] {
            let found = compare(&files[0], &following, &live(other));
            assert!(found.problems.len() == 1 && found.problems[0].starts_with("child is defined differently"), "{other}: {:?}", found.problems);
        }
        // With no rename later, a target quoted another way is still a difference, as before
        let found = compare(
            &files[0],
            &[],
            &[
                (
                    "a".to_string(),
                    "CREATE TABLE a (id INTEGER PRIMARY KEY, n INT)".to_string(),
                ),
                (
                    "child".to_string(),
                    "CREATE TABLE child (x REFERENCES \"a\"(id), y TEXT DEFAULT 'a, b')"
                        .to_string(),
                ),
            ],
        );
        assert_eq!(found.problems.len(), 1, "{:?}", found.problems);
    }

    /// The review of 940b065: a round trip of a name, single quotes, a trigger on a view, a DROP of what no file makes.
    #[test]
    fn round_trips_single_quotes_and_what_no_file_makes() {
        let migrations = |files: &[&str]| {
            files
                .iter()
                .enumerate()
                .map(|(i, sql)| m(i as u64 + 1, &format!("{:04}_file.sql", i + 1), sql))
                .collect::<Vec<_>>()
        };
        let live = |rows: &[(&str, &str)]| {
            rows.iter()
                .map(|(n, s)| (n.to_string(), s.to_string()))
                .collect::<Vec<_>>()
        };
        let problems = |files: &[&str], rows: &[(&str, &str)]| {
            compare_all(&migrations(files), &live(rows))
                .into_iter()
                .flat_map(|(_, f)| f.problems)
                .collect::<Vec<_>>()
        };

        // A table renamed away and back: SQLite leaves the target in quotes. Rewritten, though the names are the same
        let files = [
            "CREATE TABLE a (id INTEGER PRIMARY KEY);\nCREATE TABLE child (x REFERENCES a(id));",
            "ALTER TABLE a RENAME TO tmp;",
            "ALTER TABLE tmp RENAME TO a;",
        ];
        assert!(problems(
            &files,
            &[
                ("a", "CREATE TABLE \"a\" (id INTEGER PRIMARY KEY)"),
                ("child", "CREATE TABLE child (x REFERENCES \"a\"(id))")
            ]
        )
        .is_empty());
        let reference = &references("CREATE TABLE child(x REFERENCES a(id))")[0];
        let later = [
            "ALTER TABLE a RENAME TO tmp".to_string(),
            "ALTER TABLE tmp RENAME TO a".to_string(),
        ];
        assert_eq!(
            reference_after(reference, &later.iter().collect::<Vec<_>>()),
            ("a".to_string(), vec!["id".to_string()], true)
        );
        assert!(!reference_after(reference, &[&"ALTER TABLE other RENAME TO a2".to_string()]).2);

        // A column renamed and renamed back: the definition as the file made it is what every statement run leaves
        let files = [
            "CREATE TABLE a (id INTEGER PRIMARY KEY);",
            "ALTER TABLE a RENAME COLUMN id TO tmp;",
            "ALTER TABLE a RENAME COLUMN tmp TO id;",
        ];
        assert!(problems(&files, &[("a", "CREATE TABLE a (id INTEGER PRIMARY KEY)")]).is_empty());
        // Not so for a column added: as made means the ALTER was not run
        let p = problems(
            &[
                "CREATE TABLE a (id INTEGER PRIMARY KEY);",
                "ALTER TABLE a ADD COLUMN n INT;",
            ],
            &[("a", "CREATE TABLE a (id INTEGER PRIMARY KEY)")],
        );
        assert!(p.len() == 1 && p[0].contains("has no column n"), "{p:?}");

        // Single quotes around a target's names
        let targets = references("CREATE TABLE child(x REFERENCES 'a'(id),y REFERENCES 'it''s'('i d'),z REFERENCES a('id'))").into_iter().map(|r| (r.table, r.columns)).collect::<Vec<_>>();
        assert_eq!(
            targets,
            [
                ("a".to_string(), vec!["id".to_string()]),
                ("it's".to_string(), vec!["i d".to_string()]),
                ("a".to_string(), vec!["id".to_string()])
            ]
        );

        // An INSTEAD OF trigger goes with its view
        let files = ["CREATE TABLE a (id);\nCREATE VIEW v AS SELECT id FROM a;\nCREATE TRIGGER t INSTEAD OF INSERT ON v BEGIN SELECT 1; END;", "DROP VIEW v;"];
        assert!(problems(&files, &[("a", "CREATE TABLE a (id)")]).is_empty());
        let p = problems(
            &files,
            &[
                ("a", "CREATE TABLE a (id)"),
                (
                    "t",
                    "CREATE TRIGGER t INSTEAD OF INSERT ON v BEGIN SELECT 1; END",
                ),
            ],
        );
        assert!(
            p.len() == 1 && p[0].starts_with("the trigger t is still in the database"),
            "{p:?}"
        );

        // A DROP of what no file makes (made by hand): it must be gone. As what it is: a trigger of the name is not the table
        let files = ["CREATE TABLE kept (id);", "DROP TABLE IF EXISTS legacy;\nDROP VIEW old_view;\nDROP INDEX old_index;\nDROP TRIGGER old_trigger;\nALTER TABLE by_hand ADD COLUMN y INT;"];
        let kept = ("kept", "CREATE TABLE kept (id)");
        assert!(problems(&files, &[kept]).is_empty());
        assert!(problems(
            &files,
            &[
                kept,
                (
                    "legacy",
                    "CREATE TRIGGER legacy AFTER INSERT ON kept BEGIN SELECT 1; END"
                )
            ]
        )
        .is_empty());
        let p = problems(
            &files,
            &[
                kept,
                ("legacy", "CREATE TABLE legacy (x)"),
                ("old_view", "CREATE VIEW old_view AS SELECT 1"),
                ("old_index", "CREATE INDEX old_index ON kept (id)"),
                (
                    "old_trigger",
                    "CREATE TRIGGER old_trigger AFTER INSERT ON kept BEGIN SELECT 1; END",
                ),
            ],
        );
        assert_eq!(p.len(), 4, "{p:?}");
        assert!(p[0].starts_with("the table legacy is still in the database, though a statement of this file drops it and no statement leaves that name") && p[1].starts_with("the view old_view") && p[2].starts_with("the index old_index") && p[3].starts_with("the trigger old_trigger"), "{p:?}");
        // One that a file makes is told once, from the statement that made it; one made again later is not told
        let p = problems(
            &["CREATE TABLE t (x);", "DROP TABLE t;"],
            &[("t", "CREATE TABLE t (x)")],
        );
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(problems(
            &["DROP TABLE IF EXISTS t;\nCREATE TABLE t (x);"],
            &[("t", "CREATE TABLE t (x)")]
        )
        .is_empty());
        // The ALTER of a table no file makes is counted as not checked, with the four DROPs
        assert_eq!(
            compare_all(&migrations(&files), &live(&[kept]))[1]
                .1
                .not_checked,
            5
        );
    }

    /// The review of 3dba84f: a trigger's name is not a table's, the word ON inside a quoted name, names in single quotes.
    #[test]
    fn a_trigger_named_as_a_table_the_word_on_in_a_name_and_single_quotes() {
        let migrations = |files: &[&str]| {
            files
                .iter()
                .enumerate()
                .map(|(i, sql)| m(i as u64 + 1, &format!("{:04}_file.sql", i + 1), sql))
                .collect::<Vec<_>>()
        };
        let live = |rows: &[(&str, &str)]| {
            rows.iter()
                .map(|(n, s)| (n.to_string(), s.to_string()))
                .collect::<Vec<_>>()
        };
        let problems = |files: &[&str], rows: &[(&str, &str)]| {
            compare_all(&migrations(files), &live(rows))
                .into_iter()
                .flat_map(|(_, f)| f.problems)
                .collect::<Vec<_>>()
        };

        // 1. A table made by hand, which a file drops, while another file makes a trigger of its name: the DROP is
        // still checked (the trigger does not make the table), before and after the trigger's file
        let other = ("other", "CREATE TABLE other (y)");
        let trigger = (
            "legacy",
            "CREATE TRIGGER legacy AFTER INSERT ON other BEGIN SELECT 1; END",
        );
        for files in [["CREATE TABLE other (y);\nCREATE TRIGGER legacy AFTER INSERT ON other BEGIN SELECT 1; END;", "DROP TABLE legacy;"], ["DROP TABLE legacy;", "CREATE TABLE other (y);\nCREATE TRIGGER legacy AFTER INSERT ON other BEGIN SELECT 1; END;"]] {
            let p = problems(&files, &[other, trigger, ("legacy", "CREATE TABLE legacy (x)")]);
            assert!(p.len() == 1 && p[0].starts_with("the table legacy is still in the database, though a statement of this file drops it"), "{p:?}");
            assert!(problems(&files, &[other, trigger]).is_empty());
        }
        // The other way: a trigger made by hand and dropped, a table of its name made by a file
        let files = ["CREATE TABLE t (x);", "DROP TRIGGER t;"];
        let p = problems(
            &files,
            &[
                ("t", "CREATE TABLE t (x)"),
                (
                    "t",
                    "CREATE TRIGGER t AFTER INSERT ON t BEGIN SELECT 1; END",
                ),
            ],
        );
        assert!(
            p.len() == 1 && p[0].starts_with("the trigger t is still in the database"),
            "{p:?}"
        );
        assert!(problems(&files, &[("t", "CREATE TABLE t (x)")]).is_empty());
        // A view of the name made by a file does make it (tables, indexes and views share their names)
        assert!(problems(
            &["DROP TABLE IF EXISTS v;\nCREATE VIEW v AS SELECT 1;"],
            &[("v", "CREATE VIEW v AS SELECT 1")]
        )
        .is_empty());

        // A name used again for a while (review of 82303f7): a view of the name made and dropped again leaves nothing,
        // so the table made by hand must be gone. With the view left there, the view's own statement is the check
        let files = [
            "DROP TABLE legacy;",
            "CREATE VIEW legacy AS SELECT 1;",
            "DROP VIEW legacy;",
        ];
        let p = problems(&files, &[("legacy", "CREATE TABLE legacy (x)")]);
        assert!(
            p.len() == 1 && p[0].starts_with("the table legacy is still in the database"),
            "{p:?}"
        );
        assert!(problems(&files, &[]).is_empty());
        let p = problems(&files[..2], &[("legacy", "CREATE TABLE legacy (x)")]);
        assert_eq!(p, ["the view legacy is not in the database"]);
        assert!(problems(&files[..2], &[("legacy", "CREATE VIEW legacy AS SELECT 1")]).is_empty());
        // Renamed away is taken away; what holds the name is named as what it is
        let p = problems(
            &["DROP VIEW old;\nCREATE TABLE old (x);\nALTER TABLE old RENAME TO new;"],
            &[
                ("old", "CREATE VIEW old AS SELECT 1"),
                ("new", "CREATE TABLE \"new\" (x)"),
            ],
        );
        assert!(
            p.iter().any(|p| p.starts_with(
                "the view old is still in the database, though a statement of this file drops it"
            )),
            "{p:?}"
        );

        // 2. The table a trigger or an index is on: the ON outside quotes
        let on = |sql: &str| other_object(sql).unwrap().2;
        assert_eq!(
            on("CREATE TRIGGER t AFTER UPDATE OF \"posted on date\" ON notes BEGIN SELECT 1"),
            Some("notes".to_string())
        );
        assert_eq!(on("CREATE TRIGGER t AFTER UPDATE OF [x on y], `a on b` ON\"my notes\" WHEN old.x = 'on on' BEGIN SELECT 1"), Some("my notes".to_string()));
        assert_eq!(
            on("create trigger t after insert on notes begin select 1"),
            Some("notes".to_string())
        );
        assert_eq!(
            on("CREATE TRIGGER t AFTER UPDATE OF on_date, date_on ON notes BEGIN SELECT 1"),
            Some("notes".to_string())
        );
        // An unquoted name may end in the letters: any character outside ASCII and `$` are part of a name
        assert_eq!(
            on("CREATE TRIGGER t AFTER UPDATE OF 項目on, price$on ON notes BEGIN SELECT 1"),
            Some("notes".to_string())
        );
        assert_eq!(
            on("CREATE TRIGGER t AFTER UPDATE OF 項目on ON 日本on BEGIN SELECT 1"),
            Some("日本on".to_string())
        );
        assert_eq!(
            references(
                "CREATE TABLE 子(x INT,親references INT,y$references INT REFERENCES 親(id))"
            )
            .into_iter()
            .map(|r| r.table)
            .collect::<Vec<_>>(),
            ["親"]
        );
        let (name, index) = definition("CREATE INDEX \"notes on d\" ON notes (d)").unwrap();
        assert_eq!(index_table(&index, &name), Some("notes".to_string()));
        let files = ["CREATE TABLE notes (id, \"posted on date\" TEXT);\nCREATE TRIGGER n AFTER UPDATE OF \"posted on date\" ON notes BEGIN SELECT 1; END;", "DROP TABLE notes;"];
        assert!(problems(&files, &[]).is_empty());

        // 3. A name in single quotes is the name
        assert_eq!(
            other_object("CREATE VIEW 'summary' AS SELECT 1").map(|(_, n, _)| n),
            Some("summary".to_string())
        );
        assert_eq!(
            definition("CREATE TABLE 'q t' (x)").map(|(n, _)| n),
            Some("q t".to_string())
        );
        assert_eq!(
            definition("CREATE INDEX 'it''s' ON 'q t' (x)").map(|(n, _)| n),
            Some("it's".to_string())
        );
        assert_eq!(
            changes("ALTER TABLE 'q t' RENAME TO 'r t'"),
            Some(Change::RenameTable {
                from: "q t".to_string(),
                to: "r t".to_string()
            })
        );
        let files = ["CREATE TABLE 'q t' (x TEXT DEFAULT 'a, b');\nCREATE INDEX 'q i' ON 'q t' (x);\nCREATE VIEW 'summary' AS SELECT 1;"];
        let rows = [
            ("q t", "CREATE TABLE 'q t' (x TEXT DEFAULT 'a, b')"),
            ("q i", "CREATE INDEX 'q i' ON 'q t' (x)"),
            ("summary", "CREATE VIEW 'summary' AS SELECT 1"),
        ];
        assert!(problems(&files, &rows).is_empty());
        // What is inside a string is still compared exactly
        let p = problems(
            &files,
            &[
                ("q t", "CREATE TABLE 'q t' (x TEXT DEFAULT 'a,b')"),
                rows[1],
                rows[2],
            ],
        );
        assert!(
            p.len() == 1 && p[0].starts_with("q t is defined differently"),
            "{p:?}"
        );
    }

    /// Views, triggers and virtual tables are read by name, and a trigger's body is not counted as statements (#54).
    #[test]
    fn views_triggers_and_virtual_tables_are_read_by_name() {
        let o = |kind: Kind, name: &str, on: Option<&str>| {
            Some((kind, name.to_string(), on.map(str::to_string)))
        };
        assert_eq!(
            other_object("create view if not exists \"my view\" AS SELECT 1"),
            o(Kind::View, "my view", None)
        );
        assert_eq!(other_object("CREATE TRIGGER main.t AFTER UPDATE OF body ON posts WHEN new.id > 0 BEGIN SELECT 1"), o(Kind::Trigger, "t", Some("posts")));
        assert_eq!(
            other_object("CREATE TRIGGER t INSTEAD OF INSERT ON [a view] BEGIN SELECT 1"),
            o(Kind::Trigger, "t", Some("a view"))
        );
        assert_eq!(
            other_object("CREATE VIRTUAL TABLE IF NOT EXISTS f USING fts5(body)"),
            o(Kind::VirtualTable, "f", None)
        );
        for not in [
            "CREATE TEMP VIEW v AS SELECT 1",
            "CREATE TEMPORARY TRIGGER t AFTER INSERT ON a BEGIN SELECT 1",
            "CREATE TABLE v (x)",
            "DROP VIEW v",
            "CREATE VIEW",
        ] {
            assert_eq!(other_object(not), None, "{not}");
        }
        assert_eq!(
            changes("DROP VIEW IF EXISTS main.v"),
            Some(Change::DropView("v".to_string()))
        );
        assert_eq!(
            changes("drop trigger \"t 1\""),
            Some(Change::DropTrigger("t 1".to_string()))
        );

        // The trigger's body (two statements and END) is not counted; the INSERT after it is
        let file = "CREATE TABLE a (x);\nCREATE TRIGGER t AFTER INSERT ON a BEGIN SELECT 1; UPDATE a SET x = CASE WHEN x IS NULL THEN 0 ELSE x END; END;\nINSERT INTO a VALUES (1);\nCREATE VIEW v AS SELECT x FROM a;";
        let live = vec![
            ("a".to_string(), "CREATE TABLE a (x)".to_string()),
            (
                "t".to_string(),
                "CREATE TRIGGER t AFTER INSERT ON a BEGIN SELECT 1; UPDATE a SET x = 0; END"
                    .to_string(),
            ),
            (
                "v".to_string(),
                "CREATE VIEW v AS SELECT x FROM a".to_string(),
            ),
        ];
        let found = compare(file, &[], &live);
        assert!(
            found.problems.is_empty()
                && found.same == ["a"]
                && found.by_name == ["trigger t", "view v"]
                && found.not_checked == 1,
            "{:?} {:?} {}",
            found.problems,
            found.by_name,
            found.not_checked
        );
        // A definition after a trigger that never ends is still compared
        let found = compare(
            "CREATE TRIGGER t AFTER INSERT ON a BEGIN SELECT 1;\nCREATE TABLE b (x);",
            &[],
            &live,
        );
        assert!(
            found
                .problems
                .iter()
                .any(|p| p == "b is not in the database"),
            "{:?}",
            found.problems
        );
        // An index named as the view, a view dropped later and still there
        let found = compare(
            "CREATE VIEW v AS SELECT 1;",
            &[],
            &[("v".to_string(), "CREATE INDEX v ON a (x)".to_string())],
        );
        assert_eq!(found.problems, ["the view v is not in the database"]);
        let found = compare(
            "CREATE VIEW v AS SELECT 1;",
            &["DROP VIEW v".to_string()],
            &live,
        );
        assert!(
            found.problems.len() == 1
                && found.problems[0].starts_with("the view v is still in the database"),
            "{:?}",
            found.problems
        );
    }

    /// Names in other scripts and names that spell a keyword (review of 817269a): a statement is read, not a panic.
    #[test]
    fn names_in_any_script_and_quoted_keywords() {
        // The bytes where RENAME TO or COLUMN would end fall inside a three-byte character
        assert_eq!(
            changes("ALTER TABLE t ADD 商品名 TEXT"),
            Some(Change::AddColumn {
                table: "t".to_string(),
                column: "商品名".to_string()
            })
        );
        assert_eq!(
            changes("ALTER TABLE t RENAME 名前 TO x"),
            Some(Change::RenameColumn {
                table: "t".to_string(),
                from: "名前".to_string(),
                to: "x".to_string()
            })
        );
        assert_eq!(
            changes("ALTER TABLE t DROP 列 "),
            Some(Change::DropColumn {
                table: "t".to_string(),
                column: "列".to_string()
            })
        );
        assert_eq!(
            changes("ALTER TABLE 表 RENAME TO 新しい表"),
            Some(Change::RenameTable {
                from: "表".to_string(),
                to: "新しい表".to_string()
            })
        );
        assert_eq!(
            changes("ALTER TABLE t ADD COLUMN 備考 TEXT"),
            Some(Change::AddColumn {
                table: "t".to_string(),
                column: "備考".to_string()
            })
        );
        // A quoted column named like a constraint keyword is a column; the bare keyword still starts a constraint
        assert_eq!(columns_of("CREATE TABLE t(id TEXT, \"check\" TEXT, `primary` INT, [unique] INT, CHECK (id <> ''), PRIMARY KEY (id))"), ["id", "check", "primary", "unique"]);
    }

    #[test]
    fn the_plan_stops_on_a_new_file_numbered_before_an_applied_one() {
        let files = vec![
            m(1, "0001_a.sql", "CREATE TABLE a (x);"),
            m(2, "0002_late.sql", "ALTER TABLE a ADD y;"),
            m(3, "0003_c.sql", "CREATE TABLE c (x);"),
        ];
        let rec = |name: &str, sql: &str| {
            (
                name.to_string(),
                hermet_syntax::hex(&hermet_syntax::sha256(sql.as_bytes())),
            )
        };
        let applied = [
            rec("0001_a.sql", "CREATE TABLE a (x);"),
            rec("0003_c.sql", "CREATE TABLE c (x);"),
        ];
        let why = plan(files.clone(), &applied).unwrap_err();
        assert!(
            why.contains("0002_late.sql") && why.contains("numbered before 0003_c.sql"),
            "{why}"
        );
        // The same answer when the files are not in number order
        let why = plan(files.iter().rev().cloned().collect(), &applied).unwrap_err();
        assert!(
            why.contains("0002_late.sql") && why.contains("numbered before 0003_c.sql"),
            "{why}"
        );
        // A record with no file (another folder's history, a removed file) does not count as the last applied number
        let p = plan(
            files[..2].to_vec(),
            &[
                rec("0001_a.sql", "CREATE TABLE a (x);"),
                rec("0009_gone.sql", "x"),
            ],
        )
        .unwrap();
        assert_eq!(
            p.pending
                .iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>(),
            ["0002_late.sql"]
        );
    }

    #[test]
    fn the_plan_skips_applied_files_and_stops_on_a_changed_one() {
        let files = vec![
            m(1, "0001_a.sql", "CREATE TABLE a (x);"),
            m(2, "0002_b.sql", "CREATE TABLE b (x);"),
        ];
        let rec = |name: &str, sql: &str| {
            (
                name.to_string(),
                hermet_syntax::hex(&hermet_syntax::sha256(sql.as_bytes())),
            )
        };
        // An empty database: both, in order
        let p = plan(files.clone(), &[]).unwrap();
        assert_eq!(
            p.pending
                .iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>(),
            ["0001_a.sql", "0002_b.sql"]
        );
        // Run again after the first: only the second
        let p = plan(files.clone(), &[rec("0001_a.sql", "CREATE TABLE a (x);")]).unwrap();
        assert_eq!(
            (p.applied.as_slice(), p.pending.len()),
            (&["0001_a.sql".to_string()][..], 1)
        );
        // Everything applied: nothing to do
        let all = [
            rec("0001_a.sql", "CREATE TABLE a (x);"),
            rec("0002_b.sql", "CREATE TABLE b (x);"),
        ];
        assert!(plan(files.clone(), &all).unwrap().pending.is_empty());
        // A recorded file whose content changed stops everything, even with other files pending
        let why = plan(files.clone(), &[rec("0001_a.sql", "CREATE TABLE a (y);")]).unwrap_err();
        assert!(
            why.contains("0001_a.sql") && why.contains("new numbered file"),
            "{why}"
        );
        // A record with no file is reported, not an error
        let p = plan(files, &[rec("0000_gone.sql", "x")]).unwrap();
        assert_eq!(p.unknown, ["0000_gone.sql"]);
    }

    #[test]
    fn a_file_and_its_record_are_two_elements_of_one_batch() {
        let a = m(1, "0001_a.sql", "CREATE TABLE a (x);\n");
        assert_eq!(
            apply_body(&a),
            format!("{{\"batch\":[{{\"sql\":\"CREATE TABLE a (x);\\n\"}},{{\"sql\":\"INSERT INTO hermet_d1_migrations (name, sha256) VALUES (?1, ?2)\",\"params\":[\"0001_a.sql\",\"{}\"]}}]}}", a.sha256)
        );
        // A file ending inside a comment cannot swallow the record: the record is an element of its own (and D1 refuses
        // such a file whole)
        let b = m(2, "0002_b.sql", "CREATE TABLE b (x); /* never closed");
        assert!(
            apply_body(&b)
                .contains("/* never closed\"},{\"sql\":\"INSERT INTO hermet_d1_migrations"),
            "{}",
            apply_body(&b)
        );
    }

    #[test]
    fn mark_applied_batches_include_create_history_when_needed_and_chunk_at_limit() {
        let a = m(1, "0001_a.sql", "CREATE TABLE a (x);\n");
        let b = m(2, "0002_b.sql", "CREATE TABLE b (x);\n");
        let with_create = mark_applied_body(true, &[a.clone(), b.clone()]);
        assert_eq!(
            with_create,
            format!(
                "{{\"batch\":[{{\"sql\":{}}},{{\"sql\":\"INSERT INTO hermet_d1_migrations (name, sha256) VALUES (?1, ?2)\",\"params\":[\"0001_a.sql\",\"{}\"]}},{{\"sql\":\"INSERT INTO hermet_d1_migrations (name, sha256) VALUES (?1, ?2)\",\"params\":[\"0002_b.sql\",\"{}\"]}}]}}",
                json_string(CREATE_HISTORY),
                a.sha256,
                b.sha256
            )
        );
        let without_create = mark_applied_body(false, &[a.clone()]);
        assert_eq!(
            without_create,
            format!(
                "{{\"batch\":[{{\"sql\":\"INSERT INTO hermet_d1_migrations (name, sha256) VALUES (?1, ?2)\",\"params\":[\"0001_a.sql\",\"{}\"]}}]}}",
                a.sha256
            )
        );

        let many: Vec<Migration> = (1..=100)
            .map(|i| m(i, &format!("{i:04}_m.sql"), "SELECT 1;"))
            .collect();
        // Without existing history: CREATE_HISTORY takes 1 slot in the first batch (99 inserts + 1 create = 100), then 1 insert
        let chunks = mark_applied_chunks(&many, false, MARK_APPLIED_BATCH_LIMIT);
        assert_eq!(chunks.len(), 2);
        assert_eq!((chunks[0].0, chunks[0].1.len()), (true, 99));
        assert_eq!((chunks[1].0, chunks[1].1.len()), (false, 1));
        // With existing history: all 100 inserts fit in 1 batch
        let chunks = mark_applied_chunks(&many, true, MARK_APPLIED_BATCH_LIMIT);
        assert_eq!(chunks.len(), 1);
        assert_eq!((chunks[0].0, chunks[0].1.len()), (false, 100));
        // Empty pending list yields no chunks
        assert!(mark_applied_chunks(&[], false, MARK_APPLIED_BATCH_LIMIT).is_empty());
    }

    #[test]
    fn history_entry_lookup_is_parameterized_by_name() {
        assert_eq!(
            read_history_entry_body("0005_lost.sql"),
            "{\"sql\":\"SELECT name, sha256 FROM hermet_d1_migrations WHERE name = ?1\",\"params\":[\"0005_lost.sql\"]}"
        );
    }

    #[test]
    fn mark_applied_failure_reports_table_creation_and_chunk_range() {
        let a = m(1, "0001_a.sql", "CREATE TABLE a (x);\n");
        let b = m(2, "0002_b.sql", "CREATE TABLE b (x);\n");
        let refused = Failure::Refused("HTTP 200: err".to_string());
        let lost = Failure::NoAnswer("connection closed".to_string());

        assert_eq!(
            mark_applied_failure(true, &[a.clone(), b.clone()], &refused, 0),
            "Failed: creating the history table hermet_d1_migrations and recording 0001_a.sql to 0002_b.sql (HTTP 200: err). Nothing was recorded"
        );
        assert_eq!(
            mark_applied_failure(false, &[a.clone(), b.clone()], &refused, 99),
            "Failed: recording 0001_a.sql to 0002_b.sql (HTTP 200: err). The chunk (0001_a.sql to 0002_b.sql) was not recorded; 99 file(s) were recorded before it; run the command again to see what is left"
        );
        assert_eq!(
            mark_applied_failure(false, &[a.clone()], &refused, 99),
            "Failed: recording 0001_a.sql (HTTP 200: err). 99 file(s) were recorded before it; run the command again to see what is left"
        );
        assert_eq!(
            mark_applied_failure(false, &[a, b], &lost, 0),
            "Failed: recording 0001_a.sql to 0002_b.sql (no answer: connection closed). The result of the chunk (0001_a.sql to 0002_b.sql) is unknown; 0 file(s) were recorded before it; run the command again to see what is left"
        );
    }

    #[test]
    fn only_a_real_database_id_reaches_the_api() {
        assert!(d1_id_ok("c69ee500-800e-41dd-ad0c-00bb662d0f83"));
        for bad in [
            "local-checks-catalog",
            "STATUS_DB_ID",
            "c69ee500800e41ddad0c00bb662d0f83",
            "c69ee500-800e-41dd-ad0c-00bb662d0f8",
            "c69ee500-800e-41dd-ad0c-00bb662d0f8g",
            "../x",
        ] {
            assert!(!d1_id_ok(bad), "{bad}");
        }
    }

    #[test]
    fn compare_all_scales_with_many_migration_files() {
        let count = 200usize;
        let mut files = Vec::with_capacity(count);
        let mut live_rows = Vec::new();
        for i in 0..count {
            let mut sql = format!(
                "CREATE TABLE t_{i} (id INTEGER PRIMARY KEY, val TEXT NOT NULL);\n\
                 CREATE INDEX idx_{i} ON t_{i} (val);\n"
            );
            if i > 0 {
                let prev = i - 1;
                sql.push_str(&format!(
                    "CREATE TABLE child_{i} (id INTEGER PRIMARY KEY, ref_id INTEGER REFERENCES t_{prev}(id));\n"
                ));
            }
            if i % 10 == 5 {
                let target = i - 5;
                sql.push_str(&format!(
                    "ALTER TABLE t_{target} ADD COLUMN extra_{i} TEXT;\n\
                     CREATE VIEW v_{i} AS SELECT id FROM t_{i};\n\
                     CREATE TRIGGER tr_{i} AFTER INSERT ON t_{i} BEGIN SELECT 1; END;\n"
                ));
            }
            if i % 20 == 15 {
                let target = i - 10;
                sql.push_str(&format!(
                    "ALTER TABLE t_{target} RENAME TO t_{target}_renamed;\n\
                     DROP INDEX idx_{target};\n\
                     DROP VIEW v_{target};\n\
                     DROP TRIGGER tr_{target};\n"
                ));
            }
            if i % 25 == 20 {
                sql.push_str(&format!("DROP TABLE IF EXISTS legacy_{i};\n"));
            }
            files.push(m(i as u64 + 1, &format!("{:04}_step.sql", i + 1), &sql));
        }

        // Build matching final live sqlite_master state
        for i in 0..count {
            let is_altered = i % 10 == 0 && i + 5 < count;
            let is_renamed = i % 20 == 5 && i + 10 < count;
            let table_name = if is_renamed {
                format!("t_{i}_renamed")
            } else {
                format!("t_{i}")
            };
            let table_sql = if is_altered {
                format!("CREATE TABLE {table_name} (id INTEGER PRIMARY KEY, val TEXT NOT NULL, extra_{} TEXT)", i + 5)
            } else if is_renamed {
                format!("CREATE TABLE \"{table_name}\" (id INTEGER PRIMARY KEY, val TEXT NOT NULL)")
            } else {
                format!("CREATE TABLE {table_name} (id INTEGER PRIMARY KEY, val TEXT NOT NULL)")
            };
            live_rows.push((table_name, table_sql));
            if !is_renamed {
                live_rows.push((
                    format!("idx_{i}"),
                    format!("CREATE INDEX idx_{i} ON t_{i} (val)"),
                ));
            }
            if i > 0 {
                let prev = i - 1;
                let prev_renamed = prev % 20 == 5 && prev + 10 < count;
                let child_sql = if prev_renamed {
                    format!("CREATE TABLE child_{i} (id INTEGER PRIMARY KEY, ref_id INTEGER REFERENCES \"t_{prev}_renamed\"(id))")
                } else {
                    format!("CREATE TABLE child_{i} (id INTEGER PRIMARY KEY, ref_id INTEGER REFERENCES t_{prev}(id))")
                };
                live_rows.push((format!("child_{i}"), child_sql));
            }
            if i % 10 == 5 && !is_renamed {
                live_rows.push((
                    format!("v_{i}"),
                    format!("CREATE VIEW v_{i} AS SELECT id FROM t_{i}"),
                ));
                live_rows.push((
                    format!("tr_{i}"),
                    format!("CREATE TRIGGER tr_{i} AFTER INSERT ON t_{i} BEGIN SELECT 1; END"),
                ));
            }
        }

        let start = std::time::Instant::now();
        let results = compare_all(&files, &live_rows);
        let elapsed = start.elapsed();
        eprintln!(
            "compare_all(200 files, {} live rows) took {:?}",
            live_rows.len(),
            elapsed
        );
        assert_eq!(results.len(), count);
        let problems: Vec<String> = results
            .into_iter()
            .flat_map(|(name, c)| c.problems.into_iter().map(move |p| format!("{name}: {p}")))
            .collect();
        assert!(
            problems.is_empty(),
            "unexpected problems:\n{}",
            problems.join("\n")
        );
    }

    #[test]
    fn rename_cycles_self_renames_and_same_name_live_rows() {
        let migrations = |files: &[&str]| {
            files
                .iter()
                .enumerate()
                .map(|(i, sql)| m(i as u64 + 1, &format!("{:04}_file.sql", i + 1), sql))
                .collect::<Vec<_>>()
        };
        let rows = |items: &[(&str, &str)]| {
            items
                .iter()
                .map(|(n, s)| (n.to_string(), s.to_string()))
                .collect::<Vec<_>>()
        };
        let problems = |files: &[&str], items: &[(&str, &str)]| {
            compare_all(&migrations(files), &rows(items))
                .into_iter()
                .flat_map(|(_, f)| f.problems)
                .collect::<Vec<_>>()
        };

        // Rename cycle A -> B -> A with column alter after returning to A: must terminate and track final columns
        let cycle = [
            "CREATE TABLE a (id INTEGER PRIMARY KEY);\nCREATE TABLE child (ref_id INTEGER REFERENCES a(id));",
            "ALTER TABLE a RENAME TO b;",
            "ALTER TABLE b RENAME TO a;\nALTER TABLE a ADD COLUMN note TEXT;",
        ];
        assert!(problems(
            &cycle,
            &[
                (
                    "a",
                    "CREATE TABLE \"a\" (id INTEGER PRIMARY KEY, note TEXT)"
                ),
                (
                    "child",
                    "CREATE TABLE child (ref_id INTEGER REFERENCES \"a\"(id))"
                ),
            ]
        )
        .is_empty());
        let p = problems(
            &cycle,
            &[
                ("a", "CREATE TABLE \"a\" (id INTEGER PRIMARY KEY)"),
                (
                    "child",
                    "CREATE TABLE child (ref_id INTEGER REFERENCES \"a\"(id))",
                ),
            ],
        );
        assert!(
            p.len() == 1 && p[0].contains("a has no column note"),
            "{p:?}"
        );

        // Self-rename: must not loop in fate_of_table_indexed, and `makes` takes precedence over `unmakes` in compare_all
        let self_rename_created = ["CREATE TABLE t (x INT);", "ALTER TABLE t RENAME TO t;"];
        let p = problems(&self_rename_created, &[("t", "CREATE TABLE \"t\" (x INT)")]);
        assert!(
            p.len() == 1
                && p[0].contains("t is still in the database, though a later statement renames it"),
            "{p:?}"
        );
        let drop_then_self_rename = ["DROP TABLE t;", "ALTER TABLE t RENAME TO t;"];
        assert!(problems(&drop_then_self_rename, &[("t", "CREATE TABLE t (x INT)")]).is_empty());
        let self_rename_then_drop = ["ALTER TABLE t RENAME TO t;", "DROP TABLE t;"];
        assert!(problems(&self_rename_then_drop, &[("t", "CREATE TABLE t (x INT)")]).is_empty());

        // Same-name trigger and table in LiveSchema: row order is preserved regardless of which appears first
        let trigger = (
            "shared",
            "CREATE TRIGGER shared AFTER INSERT ON other BEGIN SELECT 1; END",
        );
        let table = ("shared", "CREATE TABLE shared (id INT)");
        let other = ("other", "CREATE TABLE other (id INT)");
        let files = ["CREATE TABLE other (id INT);\nCREATE TABLE shared (id INT);\nCREATE TRIGGER shared AFTER INSERT ON other BEGIN SELECT 1; END;"];
        assert!(problems(&files, &[other, trigger, table]).is_empty());
        assert!(problems(&files, &[other, table, trigger]).is_empty());
    }
}
