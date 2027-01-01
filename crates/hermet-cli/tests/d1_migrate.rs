//! `hermet d1 migrate` against a local mock Cloudflare API (127.0.0.1). Nothing is sent to a real account.
//!
//! The mock keeps the history table the way D1 would (the names and hashes the command records), and treats a batch the
//! way D1 does (checked on a real D1 on 2026-11-27): one that contains `FAIL_HERE` is refused and leaves nothing. A batch
//! with `LOSE_ANSWER` is applied but its answer never arrives; one with `LOSE_ALL` is not applied, its answer never arrives,
//! and the history cannot be read afterwards; one with `LOSE_PENDING` gets no answer and is not in the history yet (D1 still
//! applying it), and the test adds its record later. What the tests show is what the command sends, in which order, and what it
//! concludes; D1's own all-or-nothing batches were checked on a real database.
//!
//! 1. An empty database: --plan writes nothing (not even the history table); then every file in number order, each as one
//!    batch of its SQL and its record, each record read back by name
//! 2. Run again: nothing applied and nothing written
//! 3. A file that fails: the files after it are not sent, and running again after fixing it applies it and the rest
//! 4. A lost answer: the history shows the file was applied, and the command goes on; a lost answer and an unreadable
//!    history: "the result is unknown"; a lost answer and no record yet: "the result is unknown" too (not "not applied"),
//!    and once the record shows up, --plan reports the file as applied
//! 5. A recorded file whose content changed: stops before any write
//! 6. A binding the mode does not have, a local-only D1 ID, a misnamed file: no API call at all; a database with Wrangler's
//!    history and not Hermet's: stops before any write
#![cfg(unix)]

use std::{
    collections::VecDeque,
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
};

use hermet_build::{diag::json_string, json::Json};

const DB: &str = "11111111-2222-3333-4444-555555555555";
const PREVIEW_DB: &str = "aaaaaaaa-2222-3333-4444-555555555555";
const STAGING_DB: &str = "bbbbbbbb-2222-3333-4444-555555555555";

enum MarkBatchFail {
    /// D1 refuses the batch (rolled back; nothing committed)
    Refuse,
    /// D1 commits the batch, then the HTTP response is dropped
    LoseAfterCommit,
}

#[derive(Default)]
struct State {
    /// Every request's SQL, in order (a batch as `<file SQL> || <record SQL>` or `BATCH ...`)
    queries: Vec<String>,
    /// Number of statements in each `--mark-applied` batch request received
    mark_batch_sizes: Vec<usize>,
    /// Optional per-call failure injection for `--mark-applied` batches (popped in order)
    mark_batch_fails: VecDeque<Option<MarkBatchFail>>,
    /// Whether the history table exists, and its rows: (name, sha256)
    created: bool,
    history: Vec<(String, String)>,
    /// Whether the database has Wrangler's history table
    wrangler: bool,
    /// Whether reading the history fails (after LOSE_ALL)
    broken: bool,
    /// The record of a LOSE_PENDING batch, not in the history yet: (name, sha256)
    pending: Option<(String, String)>,
    /// The ID of the database of every D1 request, in order
    databases: Vec<String>,
    /// What is asked about the Worker that serves production: (the end of the path, the answer)
    production: Vec<(&'static str, String)>,
    /// The paths of those requests, in order
    asked: Vec<String>,
    /// What the database already has, for --mark-applied: (name, the SQL sqlite_master holds)
    schema: Vec<(String, String)>,
}

/// What the mock does with a request
enum Answer {
    Json(String),
    /// Close the connection without answering
    Lost,
}

struct Mock {
    base: String,
    state: Arc<Mutex<State>>,
}

impl Mock {
    fn start() -> Mock {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let state = Arc::new(Mutex::new(State::default()));
        let shared = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let Some((path, body)) = read_request(&mut stream) else {
                    continue;
                };
                match answer(&shared, &path, &body) {
                    Answer::Json(reply) => {
                        let status = if reply.contains("\"code\":7999") {
                            "500 X"
                        } else {
                            "200 X"
                        };
                        let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
                    }
                    Answer::Lost => drop(stream),
                }
            }
        });
        Mock { base, state }
    }

    fn queries(&self) -> Vec<String> {
        self.state.lock().unwrap().queries.clone()
    }

    fn applied(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap()
            .history
            .iter()
            .map(|(n, _)| n.clone())
            .collect()
    }

    fn clear_log(&self) {
        let mut s = self.state.lock().unwrap();
        s.queries.clear();
        s.mark_batch_sizes.clear();
    }

    fn mark_batch_sizes(&self) -> Vec<usize> {
        self.state.lock().unwrap().mark_batch_sizes.clone()
    }

    /// The requests that write (everything but reads)
    fn writes(&self) -> Vec<String> {
        self.queries()
            .into_iter()
            .filter(|q| !q.starts_with("SELECT "))
            .collect()
    }
}

fn answer(state: &Arc<Mutex<State>>, path: &str, body: &str) -> Answer {
    let ok = |results: &str| {
        Answer::Json(format!("{{\"success\":true,\"errors\":[],\"result\":[{{\"results\":[{results}],\"success\":true}}]}}"))
    };
    if let Some(of_worker) = path
        .split_once("/accounts/acct123/workers/scripts/migrate-site/")
        .map(|(_, end)| end)
    {
        let mut s = state.lock().unwrap();
        s.asked.push(of_worker.to_string());
        if let Some((_, reply)) = s.production.iter().find(|(end, _)| *end == of_worker) {
            return Answer::Json(reply.clone());
        }
    }
    if ![DB, PREVIEW_DB, STAGING_DB]
        .iter()
        .any(|db| path.ends_with(&format!("/accounts/acct123/d1/database/{db}/query")))
    {
        return Answer::Json("{\"success\":false,\"errors\":[{\"code\":7003,\"message\":\"unexpected path\"}],\"result\":null}".to_string());
    }
    let database = path.rsplit('/').nth(1).unwrap_or_default().to_string();
    state.lock().unwrap().databases.push(database);
    let req = Json::parse(body).unwrap_or_else(|| panic!("invalid JSON request body: {body}"));
    let mut s = state.lock().unwrap();
    let insert_sql = "INSERT INTO hermet_d1_migrations (name, sha256) VALUES (?1, ?2)";
    if let Some(batch) = req.get("batch").map(Json::list) {
        let is_mark_batch = !batch.is_empty()
            && batch.iter().enumerate().all(|(i, item)| {
                let sql = item.get("sql").and_then(Json::str).unwrap_or_default();
                sql == insert_sql
                    || (i == 0
                        && sql.starts_with("CREATE TABLE IF NOT EXISTS hermet_d1_migrations"))
            });
        if is_mark_batch {
            let mut parts = Vec::with_capacity(batch.len());
            let mut will_create = false;
            let mut records = Vec::new();
            for item in batch {
                let sql = item.get("sql").and_then(Json::str).unwrap();
                if sql.starts_with("CREATE TABLE IF NOT EXISTS hermet_d1_migrations") {
                    will_create = true;
                    parts.push("CREATE TABLE IF NOT EXISTS hermet_d1_migrations".to_string());
                } else {
                    assert_eq!(sql, insert_sql);
                    let params: Vec<&str> = item
                        .get("params")
                        .map(Json::list)
                        .unwrap_or_default()
                        .iter()
                        .filter_map(Json::str)
                        .collect();
                    assert_eq!(
                        params.len(),
                        2,
                        "expected [name, sha256] params, got {params:?}"
                    );
                    parts.push(format!("RECORD {}", params[0]));
                    records.push((params[0].to_string(), params[1].to_string()));
                }
            }
            s.queries.push(format!("BATCH {}", parts.join(" || ")));
            s.mark_batch_sizes.push(batch.len());
            let injected = s.mark_batch_fails.pop_front().flatten();
            if matches!(injected, Some(MarkBatchFail::Refuse)) {
                return Answer::Json("{\"success\":false,\"errors\":[{\"code\":7500,\"message\":\"injected mark batch failure\"}],\"result\":null}".to_string());
            }
            if will_create {
                s.created = true;
            }
            for (name, sha) in records {
                assert!(
                    !s.history.iter().any(|(existing, _)| existing == &name),
                    "duplicate primary key in hermet_d1_migrations: {name}"
                );
                s.history.push((name, sha));
            }
            if matches!(injected, Some(MarkBatchFail::LoseAfterCommit)) {
                return Answer::Lost;
            }
            return ok("");
        }
        // Normal apply batch: [{"sql": file}, {"sql": record, "params": [name, sha]}]
        assert_eq!(batch.len(), 2, "expected 2-element apply batch, got {body}");
        let file = batch[0].get("sql").and_then(Json::str).unwrap().to_string();
        let record = batch[1].get("sql").and_then(Json::str).unwrap();
        let params: Vec<&str> = batch[1]
            .get("params")
            .map(Json::list)
            .unwrap_or_default()
            .iter()
            .filter_map(Json::str)
            .collect();
        assert_eq!(record, insert_sql);
        assert_eq!(
            params.len(),
            2,
            "expected [name, sha256] params, got {params:?}"
        );
        let (name, sha) = (params[0].to_string(), params[1].to_string());
        s.queries.push(format!("{file} || {record}"));
        if file.contains("FAIL_MESSAGE") {
            return Answer::Json(r#"{"success":false,"errors":[{"code":7500,"message":"bad\nvalue\u001b\u009b"}],"result":null}"#.to_string());
        }
        if file.contains("FAIL_HERE") {
            return Answer::Json("{\"success\":false,\"errors\":[{\"code\":7500,\"message\":\"no such table: nope: SQLITE_ERROR\"}],\"result\":null}".to_string());
        }
        if file.contains("LOSE_ALL") {
            s.broken = true;
            return Answer::Lost;
        }
        if file.contains("LOSE_PENDING") {
            s.pending = Some((name, sha));
            return Answer::Lost;
        }
        s.history.push((name, sha));
        if file.contains("LOSE_ANSWER") {
            return Answer::Lost;
        }
        return ok("");
    }
    let sql = req
        .get("sql")
        .and_then(Json::str)
        .unwrap_or(body)
        .to_string();
    let params: Vec<&str> = req
        .get("params")
        .map(Json::list)
        .unwrap_or_default()
        .iter()
        .filter_map(Json::str)
        .collect();
    if sql == insert_sql {
        let name = params.first().copied().unwrap_or_default();
        s.queries.push(format!("UNBATCHED_RECORD {name}"));
        s.history.push((
            name.to_string(),
            params.get(1).copied().unwrap_or_default().to_string(),
        ));
        return ok("");
    }
    if sql == "SELECT name, sha256 FROM hermet_d1_migrations WHERE name = ?1" {
        assert_eq!(params.len(), 1, "expected [name] param, got {params:?}");
        let target = params[0];
        s.queries.push(format!("{sql} [{target}]"));
        if s.broken {
            return Answer::Json("{\"success\":false,\"errors\":[{\"code\":7999,\"message\":\"internal error\"}],\"result\":null}".to_string());
        }
        let rows: Vec<String> = s
            .history
            .iter()
            .filter(|(n, _)| n == target)
            .map(|(n, h)| format!("{{\"name\":{},\"sha256\":\"{h}\"}}", json_string(n)))
            .collect();
        return ok(&rows.join(","));
    }
    s.queries.push(sql.clone());
    if sql.starts_with("SELECT name, sql FROM sqlite_master") {
        let rows: Vec<String> = s
            .schema
            .iter()
            .map(|(n, d)| format!("{{\"name\":{},\"sql\":{}}}", json_string(n), json_string(d)))
            .collect();
        return ok(&rows.join(","));
    }
    if sql.starts_with("SELECT name FROM sqlite_master") {
        let mut rows = Vec::new();
        if s.created {
            rows.push("{\"name\":\"hermet_d1_migrations\"}");
        }
        if s.wrangler {
            rows.push("{\"name\":\"d1_migrations\"}");
        }
        return ok(&rows.join(","));
    }
    if sql.starts_with("CREATE TABLE IF NOT EXISTS hermet_d1_migrations") {
        s.created = true;
        return ok("");
    }
    if sql.starts_with("SELECT name, sha256 FROM hermet_d1_migrations") {
        if s.broken {
            return Answer::Json("{\"success\":false,\"errors\":[{\"code\":7999,\"message\":\"internal error\"}],\"result\":null}".to_string());
        }
        let rows: Vec<String> = s
            .history
            .iter()
            .map(|(n, h)| format!("{{\"name\":{},\"sha256\":\"{h}\"}}", json_string(n)))
            .collect();
        return ok(&rows.join(","));
    }
    ok("")
}

fn read_request(stream: &mut TcpStream) -> Option<(String, String)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 65536];
    let head_end = loop {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let path = head.split("\r\n").next()?.split(' ').nth(1)?.to_string();
    let len = head
        .split("\r\n")
        .find_map(|l| {
            l.split_once(':')
                .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                .map(|(_, v)| v.trim().parse::<usize>().ok())
        })
        .flatten()
        .unwrap_or(0);
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < len {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    Some((path, String::from_utf8_lossy(&body).to_string()))
}

/// A site made by `hermet new`, with a D1 binding in both modes: default (a real-looking ID) and local (a local-only ID)
fn site(case: &str) -> (PathBuf, PathBuf) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let base =
        std::env::temp_dir().join(format!("hermet-d1-migrate-{case}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["new", "migrate-site", "--hermet-path"])
        .arg(&repo)
        .current_dir(&base)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let site = base.join("migrate-site");
    fs::copy(repo.join("Cargo.lock"), site.join("Cargo.lock")).unwrap();
    fs::write(
        site.join("cloudflare.rs"),
        format!(
            r#"use hermet_config::*;
pub const APP_DB: D1 = D1::binding("APP_DB");
pub fn site() -> Site {{ Site::new(default).mode("local", local) }}
fn base() -> Config {{ Config::new() }}
fn default(_: &Ctx) -> Result<Config, ConfigError> {{ Ok(base().worker(Worker::new("migrate-site").compatibility_date("2026-11-13").env(APP_DB, bindings::d1().id("{DB}").name("migrate-site-db")))) }}
fn local(_: &Ctx) -> Result<Config, ConfigError> {{ Ok(base().worker(Worker::new("migrate-site-local").compatibility_date("2026-11-13").env(APP_DB, bindings::d1().id("local-app-db").name("migrate-site-db")))) }}
"#
        ),
    )
    .unwrap();
    fs::create_dir_all(site.join("db/migrations/APP_DB")).unwrap();
    (site, repo)
}

fn hermet(site: &Path, repo: &Path, mock: &Mock, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(args)
        .current_dir(site)
        .env("CLOUDFLARE_API_TOKEN", "hermet-test-account-token")
        .env("CLOUDFLARE_ACCOUNT_ID", "acct123")
        .env("HERMET_TEST_API_BASE", &mock.base)
        .env("CARGO_TARGET_DIR", repo.join("target"))
        .env_remove("HERMET_MODE")
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr),
    )
}

#[test]
fn token_helper_waits_for_a_valid_d1_target() {
    use std::os::unix::fs::PermissionsExt;
    let (site, repo) = site("late-token");
    fs::write(
        site.join("db/migrations/APP_DB/0001_items.sql"),
        "CREATE TABLE items (id INTEGER PRIMARY KEY);",
    )
    .unwrap();
    let base = site.parent().unwrap();
    let helper = base.join("get-token");
    fs::write(
        &helper,
        "#!/bin/sh\nset -eu\necho called >> called\necho hermet-test-account-token\n",
    )
    .unwrap();
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
    let mock = Mock::start();
    for mode in ["local", "default"] {
        let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args([
                "d1",
                "migrate",
                "APP_DB",
                "--plan",
                "--mode",
                mode,
                "--token-helper",
            ])
            .arg(&helper)
            .current_dir(&site)
            .env_remove("CLOUDFLARE_API_TOKEN")
            .env_remove("CF_API_TOKEN")
            .env("CLOUDFLARE_ACCOUNT_ID", "acct123")
            .env("HERMET_TEST_API_BASE", &mock.base)
            .env("CARGO_TARGET_DIR", repo.join("target"))
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string()
            + &String::from_utf8_lossy(&out.stderr);
        assert!(!text.contains("hermet-test-account-token"));
        if mode == "local" {
            assert_eq!(out.status.code(), Some(1), "{text}");
            assert!(
                !base.join("called").exists() && mock.queries().is_empty(),
                "{text}"
            );
        } else {
            assert!(out.status.success(), "{text}");
            assert_eq!(fs::read_to_string(base.join("called")).unwrap(), "called\n");
            assert!(!mock.queries().is_empty() && mock.writes().is_empty());
        }
    }
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn migration_output_escapes_data_but_compares_and_sends_the_original_sql() {
    let (site, repo) = site("display");
    let file = site.join("db/migrations/APP_DB/0001_items.sql");
    let sql = "CREATE TABLE items (id TEXT DEFAULT 'a\nb'); -- FAIL_MESSAGE\n";
    fs::write(&file, sql).unwrap();
    let mock = Mock::start();
    {
        let mut s = mock.state.lock().unwrap();
        s.created = true;
        s.history
            .push(("old\r\n項目\u{9b}.sql".into(), "1234".into()));
        s.schema.push((
            "items".into(),
            r"CREATE TABLE items (id TEXT DEFAULT 'a\nb')".into(),
        ));
    }
    // A literal backslash and n are different from a newline, even if they look alike in the diagnostic.
    let (code, out) = hermet(
        &site,
        &repo,
        &mock,
        &["d1", "migrate", "APP_DB", "--mark-applied", "--plan"],
    );
    assert_eq!(code, Some(1), "{out:?}");
    assert!(
        out.contains(r"recorded, no file: old\r\n項目\u009b.sql"),
        "{out:?}"
    );
    assert!(
        out.contains("defined differently in the database\n      file:")
            && out.contains("\n      database:"),
        "{out:?}"
    );
    assert_eq!(out.matches(r"'a\nb'").count(), 2, "{out:?}");
    assert!(mock.writes().is_empty());
    let (code, out) = hermet(&site, &repo, &mock, &["d1", "migrate", "APP_DB"]);
    assert_eq!(code, Some(1), "{out:?}");
    assert!(out.contains(r"bad\nvalue\u001b\u009b (7500)"), "{out:?}");
    assert!(mock.writes().iter().any(|q| q.starts_with(sql)));
    let _ = fs::remove_dir_all(site.parent().unwrap());
}

#[test]
fn migrations_apply_in_order_once_with_their_records_and_stop_where_they_should() {
    let (site, repo) = site("apply");
    let dir = site.join("db/migrations/APP_DB");
    fs::write(
        dir.join("0001_items.sql"),
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL);\n",
    )
    .unwrap();
    fs::write(
        dir.join("0002_items_note.sql"),
        "ALTER TABLE items ADD COLUMN note TEXT NOT NULL DEFAULT ''\n-- no final semicolon",
    )
    .unwrap();
    let mock = Mock::start();
    let migrate = |extra: &[&str]| {
        let mut args = vec!["d1", "migrate", "APP_DB"];
        args.extend_from_slice(extra);
        hermet(&site, &repo, &mock, &args)
    };

    // 1. An empty database. --plan first: the resolved database and both files, and nothing written (no history table)
    let (code, out) = migrate(&["--plan"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("Database: APP_DB -> migrate-site-db (11111111-2222-3333-4444-555555555555), mode default"), "{out}");
    assert!(
        out.contains("hermet_d1_migrations does not exist yet")
            && out.contains("to apply: 0001_items.sql")
            && out.contains("to apply: 0002_items_note.sql")
            && out.contains("Plan: 2 file(s) to apply. Nothing was written"),
        "{out}"
    );
    assert!(
        mock.writes().is_empty(),
        "--plan wrote: {:?}",
        mock.writes()
    );
    // --check: the same plan, nothing written, and exit status 1 while files are not applied
    mock.clear_log();
    let (code, out) = migrate(&["--check"]);
    assert_eq!(code, Some(1), "{out}");
    assert!(out.contains("Plan: 2 file(s) to apply") && out.contains("Not applied yet: 0001_items.sql, 0002_items_note.sql. Apply with: hermet d1 migrate APP_DB"), "{out}");
    assert!(
        mock.writes().is_empty(),
        "--check wrote: {:?}",
        mock.writes()
    );
    mock.clear_log();
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("applied: 0001_items.sql")
            && out.contains("applied: 0002_items_note.sql")
            && out.contains("Applied 2 file(s)"),
        "{out}"
    );
    let q = mock.queries();
    assert!(q[0].starts_with("SELECT name FROM sqlite_master"), "{q:?}");
    assert!(
        q[1].starts_with("CREATE TABLE IF NOT EXISTS hermet_d1_migrations"),
        "{q:?}"
    );
    // Each file is one batch with its record (an element of its own), and its record is read back by name before the next file
    assert_eq!(q[2], "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL);\n || INSERT INTO hermet_d1_migrations (name, sha256) VALUES (?1, ?2)");
    assert_eq!(
        q[3],
        "SELECT name, sha256 FROM hermet_d1_migrations WHERE name = ?1 [0001_items.sql]"
    );
    assert!(q[4].starts_with("ALTER TABLE items ADD COLUMN note") && q[4].ends_with("-- no final semicolon || INSERT INTO hermet_d1_migrations (name, sha256) VALUES (?1, ?2)"), "{}", q[4]);
    assert_eq!(
        q[5],
        "SELECT name, sha256 FROM hermet_d1_migrations WHERE name = ?1 [0002_items_note.sql]"
    );
    assert_eq!(q.len(), 6, "{q:?}");
    assert!(
        !q.iter().any(|x| x.contains("ORDER BY name")),
        "unexpected full-table history read: {q:?}"
    );
    assert_eq!(mock.applied(), ["0001_items.sql", "0002_items_note.sql"]);

    // 2. Run again: nothing to apply, nothing written
    mock.clear_log();
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("applied already: 0001_items.sql") && out.contains("Nothing to apply"),
        "{out}"
    );
    assert!(mock.writes().is_empty(), "{:?}", mock.writes());
    // Everything applied: --check passes, and writes nothing
    let (code, out) = migrate(&["--check"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("Plan: 0 file(s) to apply") && !out.contains("Not applied yet"),
        "{out}"
    );
    assert!(mock.writes().is_empty(), "{:?}", mock.writes());

    // 3. A file that fails: neither it nor the files after it are applied
    fs::write(
        dir.join("0003_bad.sql"),
        "CREATE TABLE ok_part (x);\nINSERT INTO nope VALUES (1); -- FAIL_HERE\n",
    )
    .unwrap();
    fs::write(dir.join("0004_after.sql"), "CREATE TABLE after_bad (x);\n").unwrap();
    mock.clear_log();
    let (code, out) = migrate(&["--plan"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("to apply: 0003_bad.sql")
            && out.contains("to apply: 0004_after.sql")
            && out.contains("Nothing was written"),
        "{out}"
    );
    assert!(mock.writes().is_empty(), "{:?}", mock.writes());
    mock.clear_log();
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(1), "{out}");
    assert!(out.contains("Failed: 0003_bad.sql (D1 refused it: HTTP 200: no such table: nope: SQLITE_ERROR (7500)). It was not applied"), "{out}");
    assert!(out.contains("neither were the 1 file(s) after it"), "{out}");
    assert!(
        !mock.queries().iter().any(|q| q.contains("after_bad")),
        "0004 was sent: {:?}",
        mock.queries()
    );
    // Error recovery queries only the single failed migration row by name
    let q = mock.queries();
    assert_eq!(q.len(), 4, "{q:?}");
    assert_eq!(
        q[3],
        "SELECT name, sha256 FROM hermet_d1_migrations WHERE name = ?1 [0003_bad.sql]"
    );
    assert_eq!(mock.applied(), ["0001_items.sql", "0002_items_note.sql"]);
    // Fixed, run again: 0003 and 0004, once each, with targeted single-row read-backs (no extra full-table scan)
    fs::write(dir.join("0003_bad.sql"), "CREATE TABLE ok_part (x);\n").unwrap();
    mock.clear_log();
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("applied: 0003_bad.sql") && out.contains("applied: 0004_after.sql"),
        "{out}"
    );
    let q = mock.queries();
    assert_eq!(
        q.len(),
        6,
        "expected 2 startup reads + 2 apply batches + 2 targeted read-backs: {q:?}"
    );
    assert_eq!(
        q.iter().filter(|x| x.contains("ORDER BY name")).count(),
        1,
        "{q:?}"
    );
    assert_eq!(
        q[3],
        "SELECT name, sha256 FROM hermet_d1_migrations WHERE name = ?1 [0003_bad.sql]"
    );
    assert_eq!(
        q[5],
        "SELECT name, sha256 FROM hermet_d1_migrations WHERE name = ?1 [0004_after.sql]"
    );
    assert_eq!(
        mock.applied(),
        [
            "0001_items.sql",
            "0002_items_note.sql",
            "0003_bad.sql",
            "0004_after.sql"
        ]
    );

    // 4. The answer is lost after the batch was applied: targeted lookup finds the record, and the next file follows
    fs::write(
        dir.join("0005_lost.sql"),
        "CREATE TABLE lost (x); -- LOSE_ANSWER\n",
    )
    .unwrap();
    fs::write(dir.join("0006_next.sql"), "CREATE TABLE next_one (x);\n").unwrap();
    mock.clear_log();
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("applied: 0005_lost.sql (the answer was lost")
            && out.contains("applied: 0006_next.sql"),
        "{out}"
    );
    let q = mock.queries();
    assert_eq!(q.len(), 6, "expected 2 startup reads + 0005 batch + targeted lookup + 0006 batch + targeted read-back: {q:?}");
    assert_eq!(
        q[3],
        "SELECT name, sha256 FROM hermet_d1_migrations WHERE name = ?1 [0005_lost.sql]"
    );
    assert_eq!(
        q[5],
        "SELECT name, sha256 FROM hermet_d1_migrations WHERE name = ?1 [0006_next.sql]"
    );
    assert_eq!(
        mock.applied()
            .iter()
            .filter(|n| *n == "0005_lost.sql")
            .count(),
        1
    );
    // Lost, and the history cannot be read: the result is unknown
    fs::write(
        dir.join("0007_unknown.sql"),
        "CREATE TABLE unknown (x); -- LOSE_ALL\n",
    )
    .unwrap();
    mock.clear_log();
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("Failed: 0007_unknown.sql")
            && out.contains("The result is unknown: run hermet d1 migrate APP_DB --plan"),
        "{out}"
    );
    assert_eq!(
        mock.queries().last().map(String::as_str),
        Some("SELECT name, sha256 FROM hermet_d1_migrations WHERE name = ?1 [0007_unknown.sql]")
    );
    mock.state.lock().unwrap().broken = false;
    fs::remove_file(dir.join("0007_unknown.sql")).unwrap();
    // Lost, and no record yet (D1 may still be applying it): unknown as well, not "not applied"
    fs::write(
        dir.join("0007_pending.sql"),
        "CREATE TABLE pending (x); -- LOSE_PENDING\n",
    )
    .unwrap();
    fs::write(
        dir.join("0008_after_pending.sql"),
        "CREATE TABLE after_pending (x);\n",
    )
    .unwrap();
    mock.clear_log();
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("Failed: 0007_pending.sql (no answer:")
            && out.contains("There is no record of it yet, but D1 may still be applying it"),
        "{out}"
    );
    assert!(
        out.contains(
            "The result is unknown: run hermet d1 migrate APP_DB --plan before anything else"
        ) && out.contains("The 1 file(s) after it were not sent"),
        "{out}"
    );
    assert!(!out.contains("It was not applied"), "{out}");
    assert!(
        !mock.queries().iter().any(|q| q.contains("after_pending")),
        "0008 was sent: {:?}",
        mock.queries()
    );
    assert_eq!(
        mock.queries().last().map(String::as_str),
        Some("SELECT name, sha256 FROM hermet_d1_migrations WHERE name = ?1 [0007_pending.sql]")
    );
    // D1 finishes it: --plan shows it applied, and the next run goes on from the file after it
    {
        let mut s = mock.state.lock().unwrap();
        let record = s.pending.take().unwrap();
        s.history.push(record);
    }
    let (code, out) = migrate(&["--plan"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("applied already: 0007_pending.sql")
            && out.contains("to apply: 0008_after_pending.sql"),
        "{out}"
    );
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("applied: 0008_after_pending.sql")
            && !out.contains("applied: 0007_pending.sql"),
        "{out}"
    );
    assert_eq!(
        mock.applied()
            .iter()
            .filter(|n| *n == "0007_pending.sql")
            .count(),
        1
    );

    // 5. A recorded file whose content changed: stops before any write
    fs::write(
        dir.join("0001_items.sql"),
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT);\n",
    )
    .unwrap();
    fs::write(dir.join("0009_more.sql"), "CREATE TABLE more (x);\n").unwrap();
    mock.clear_log();
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("already applied, but the file changed since: 0001_items.sql")
            && out.contains("No migration was applied"),
        "{out}"
    );
    assert!(mock.writes().is_empty(), "{:?}", mock.writes());
    let _ = fs::remove_dir_all(site.parent().unwrap());
}

/// `--mark-applied`: a database whose tables were made some other way gets the files recorded without running them, and
/// only when every table and index the files create is the same in the database.
#[test]
fn files_are_marked_as_applied_only_when_the_database_already_has_what_they_create() {
    let (site, repo) = site("mark");
    let dir = site.join("db/migrations/APP_DB");
    fs::write(dir.join("0001_items.sql"), "-- the items\nCREATE TABLE IF NOT EXISTS items (\n  id INTEGER PRIMARY KEY,\n  name TEXT NOT NULL\n);\nCREATE INDEX IF NOT EXISTS items_name ON items (name);\n").unwrap();
    fs::write(
        dir.join("0002_rows.sql"),
        "INSERT INTO items (id, name) VALUES (1, 'first');\n",
    )
    .unwrap();
    let mock = Mock::start();
    let migrate = |extra: &[&str]| {
        let mut args = vec!["d1", "migrate", "APP_DB", "--mark-applied"];
        args.extend_from_slice(extra);
        hermet(&site, &repo, &mock, &args)
    };
    let set_schema = |schema: &[(&str, &str)]| {
        mock.state.lock().unwrap().schema = schema
            .iter()
            .map(|(n, d)| (n.to_string(), d.to_string()))
            .collect()
    };

    // 1. The database lacks the index, and its table has another column list: nothing is recorded
    set_schema(&[(
        "items",
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT)",
    )]);
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("items is defined differently in the database")
            && out.contains("items_name is not in the database")
            && out.contains("2 problem(s). Nothing was recorded"),
        "{out}"
    );
    assert!(
        mock.writes().is_empty() && mock.applied().is_empty(),
        "{:?}",
        mock.writes()
    );

    // 2. The same definitions (one line, the name quoted, as sqlite_master may hold them). --plan: the comparison, no write
    set_schema(&[
        (
            "items",
            "CREATE TABLE \"items\" (id INTEGER PRIMARY KEY, name TEXT NOT NULL)",
        ),
        ("items_name", "CREATE INDEX items_name ON items (name)"),
    ]);
    mock.clear_log();
    let (code, out) = migrate(&["--plan"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("0001_items.sql: 2 definition(s) the same in the database (items, items_name)") && out.contains("0002_rows.sql: 0 definition(s) the same in the database; 1 other statement(s) not checked"), "{out}");
    assert!(
        out.contains(
            "Plan: 2 file(s) to record as applied, without running them. Nothing was written"
        ),
        "{out}"
    );
    assert!(mock.writes().is_empty(), "{:?}", mock.writes());

    // 3. Recorded in a single batched write: CREATE_HISTORY + both records, and none of the files' SQL
    mock.clear_log();
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("recorded as applied (not run): 0001_items.sql")
            && out.contains("recorded as applied (not run): 0002_rows.sql")
            && out.contains("Recorded 2 file(s)"),
        "{out}"
    );
    let writes = mock.writes();
    assert_eq!(writes, ["BATCH CREATE TABLE IF NOT EXISTS hermet_d1_migrations || RECORD 0001_items.sql || RECORD 0002_rows.sql"]);
    assert_eq!(mock.mark_batch_sizes(), [3]);
    assert!(
        !mock
            .queries()
            .iter()
            .any(|q| q.starts_with("UNBATCHED_RECORD")),
        "{:?}",
        mock.queries()
    );
    assert_eq!(mock.applied(), ["0001_items.sql", "0002_rows.sql"]);

    // 3b. Files after those: a table one file makes and a later one drops, a table a later file alters, an index on the
    // dropped table. The database holds what all of them leave, so those are not compared (and not refused)
    fs::write(dir.join("0003_drafts.sql"), "CREATE TABLE drafts (id INTEGER PRIMARY KEY);\nCREATE INDEX drafts_id ON drafts (id);\nCREATE TABLE notes (id INTEGER PRIMARY KEY);\nCREATE TABLE kept (id INTEGER PRIMARY KEY);\n").unwrap();
    fs::write(
        dir.join("0004_changes.sql"),
        "DROP TABLE IF EXISTS drafts;\nALTER TABLE notes ADD COLUMN body TEXT;\n",
    )
    .unwrap();
    set_schema(&[
        (
            "items",
            "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL)",
        ),
        ("items_name", "CREATE INDEX items_name ON items (name)"),
        (
            "notes",
            "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT)",
        ),
        ("kept", "CREATE TABLE kept (id INTEGER PRIMARY KEY)"),
    ]);
    mock.clear_log();
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("0003_drafts.sql: 1 definition(s) the same in the database (kept); 1 altered by a later statement: in the database, definition not compared (notes); 2 dropped by a later statement, and gone (drafts, drafts_id)"),
        "{out}"
    );
    assert_eq!(
        mock.writes(),
        ["BATCH RECORD 0003_drafts.sql || RECORD 0004_changes.sql"]
    );
    assert_eq!(
        mock.applied(),
        [
            "0001_items.sql",
            "0002_rows.sql",
            "0003_drafts.sql",
            "0004_changes.sql"
        ]
    );

    // 3c. A table a later file alters must still be in the database, with the column that file adds. A database
    // without it (a new one, or the wrong binding) gets nothing recorded (before 2026-11-29 the files were recorded)
    fs::write(
        dir.join("0005_things.sql"),
        "CREATE TABLE things (id INTEGER PRIMARY KEY);\n",
    )
    .unwrap();
    fs::write(
        dir.join("0006_things_note.sql"),
        "ALTER TABLE things ADD COLUMN note TEXT;\n",
    )
    .unwrap();
    let with = |things: Option<&str>| {
        let mut schema = vec![
            (
                "items",
                "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL)",
            ),
            ("items_name", "CREATE INDEX items_name ON items (name)"),
            (
                "notes",
                "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT)",
            ),
            ("kept", "CREATE TABLE kept (id INTEGER PRIMARY KEY)"),
        ];
        schema.extend(things.map(|t| ("things", t)));
        set_schema(&schema);
    };
    for (things, said) in [
        (None, "things is not in the database"),
        (
            Some("CREATE TABLE things (id INTEGER PRIMARY KEY)"),
            "things has no column note in the database",
        ),
    ] {
        with(things);
        mock.clear_log();
        let (code, out) = migrate(&[]);
        assert_eq!(code, Some(1), "{out}");
        assert!(
            out.contains(said) && out.contains("Nothing was recorded"),
            "{out}"
        );
        assert!(mock.writes().is_empty(), "{:?}", mock.writes());
    }
    with(Some(
        "CREATE TABLE things (id INTEGER PRIMARY KEY, note TEXT)",
    ));
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("0005_things.sql: 0 definition(s) the same in the database; 1 altered by a later statement: in the database, definition not compared (things)"), "{out}");
    assert_eq!(mock.applied().len(), 6);

    // 3d. A file made of an ALTER alone, when every file before it is recorded: what it does is checked from the file
    // that made the table, recorded or not. The column it drops is still in the database: nothing is recorded
    // (before 2026-11-29 only the files to record were compared, and this one has nothing to compare)
    fs::write(
        dir.join("0007_things_drop_note.sql"),
        "ALTER TABLE things DROP COLUMN note;\n",
    )
    .unwrap();
    mock.clear_log();
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("0005_things.sql (recorded already)")
            && out.contains("things still has the column note in the database")
            && out.contains("Nothing was recorded"),
        "{out}"
    );
    assert!(mock.writes().is_empty(), "{:?}", mock.writes());
    // Dropped in the database too: recorded, and the recorded files are not listed again
    with(Some("CREATE TABLE things (id INTEGER PRIMARY KEY)"));
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("0007_things_drop_note.sql: 0 definition(s) the same in the database; 1 other statement(s) not checked") && !out.contains("recorded already"), "{out}");
    assert_eq!(mock.applied().len(), 7);
    // A table one of the recorded files made, missing from the database: refused, though the file to record has no definition
    fs::write(
        dir.join("0008_rows.sql"),
        "INSERT INTO kept (id) VALUES (1);\n",
    )
    .unwrap();
    set_schema(&[
        (
            "items",
            "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL)",
        ),
        ("items_name", "CREATE INDEX items_name ON items (name)"),
        (
            "notes",
            "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT)",
        ),
        ("things", "CREATE TABLE things (id INTEGER PRIMARY KEY)"),
    ]);
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("0003_drafts.sql (recorded already)")
            && out.contains("kept is not in the database"),
        "{out}"
    );
    fs::remove_file(dir.join("0008_rows.sql")).unwrap();
    with(Some("CREATE TABLE things (id INTEGER PRIMARY KEY)"));

    // 4. After that the ordinary command has nothing to apply, and --mark-applied nothing to record
    mock.clear_log();
    let (code, out) = hermet(&site, &repo, &mock, &["d1", "migrate", "APP_DB"]);
    assert!(code == Some(0) && out.contains("Nothing to apply"), "{out}");
    let (code, out) = migrate(&[]);
    assert!(
        code == Some(0) && out.contains("Nothing to record"),
        "{out}"
    );
    assert!(mock.writes().is_empty(), "{:?}", mock.writes());
    let _ = fs::remove_dir_all(site.parent().unwrap());
}

/// `--mark-applied` on a database where a table that others refer to was renamed, and that has a view, a trigger and
/// a full-text table (#54). SQLite rewrote the other table's `REFERENCES`; before, that table was "defined
/// differently" and nothing could be recorded. A view, a trigger and a virtual table were recorded without a look.
#[test]
fn a_renamed_table_that_others_refer_to_is_accepted_and_views_triggers_and_virtual_tables_are_looked_for(
) {
    let (site, repo) = site("mark-refs");
    let dir = site.join("db/migrations/APP_DB");
    fs::write(dir.join("0001_tables.sql"), "CREATE TABLE authors (id INTEGER PRIMARY KEY);\nCREATE TABLE posts (id INTEGER PRIMARY KEY, author INTEGER REFERENCES authors(id), body TEXT);\n").unwrap();
    fs::write(
        dir.join("0002_rename.sql"),
        "ALTER TABLE authors RENAME TO people;\n",
    )
    .unwrap();
    fs::write(dir.join("0003_more.sql"), "CREATE VIEW recent AS SELECT id FROM posts;\nCREATE TRIGGER posts_added AFTER INSERT ON posts BEGIN SELECT 1; SELECT 2; END;\nCREATE VIRTUAL TABLE posts_fts USING fts5(body);\n").unwrap();
    let mock = Mock::start();
    let migrate = |extra: &[&str]| {
        let mut args = vec!["d1", "migrate", "APP_DB", "--mark-applied"];
        args.extend_from_slice(extra);
        hermet(&site, &repo, &mock, &args)
    };
    let set_schema = |schema: &[(&str, &str)]| {
        mock.state.lock().unwrap().schema = schema
            .iter()
            .map(|(n, d)| (n.to_string(), d.to_string()))
            .collect()
    };
    // What a real SQLite holds after the three files (the shadow tables of the full-text table left out)
    let tables = [("people", "CREATE TABLE \"people\" (id INTEGER PRIMARY KEY)"), ("posts", "CREATE TABLE posts (id INTEGER PRIMARY KEY, author INTEGER REFERENCES \"people\"(id), body TEXT)")];
    let others = [
        ("recent", "CREATE VIEW recent AS SELECT id FROM posts"),
        (
            "posts_added",
            "CREATE TRIGGER posts_added AFTER INSERT ON posts BEGIN SELECT 1; SELECT 2; END",
        ),
        (
            "posts_fts",
            "CREATE VIRTUAL TABLE posts_fts USING fts5(body)",
        ),
    ];

    // 1. All of it there: the comparison names what was looked for by name, and a trigger's body is not counted
    set_schema(&[&tables[..], &others[..]].concat());
    let (code, out) = migrate(&["--plan"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("0001_tables.sql: 2 definition(s) the same in the database (people, posts)"),
        "{out}"
    );
    assert!(out.contains("0003_more.sql: 0 definition(s) the same in the database; 3 in the database by name, text not compared (view recent, trigger posts_added, virtual table posts_fts)"), "{out}");
    assert!(!out.contains("0003_more.sql: 0 definition(s) the same in the database; 3 in the database by name, text not compared (view recent, trigger posts_added, virtual table posts_fts);"), "{out}");
    assert!(mock.writes().is_empty(), "{:?}", mock.writes());

    // 2. The rename not run (the database as the first file left it): refused
    set_schema(&[&[("authors", "CREATE TABLE authors (id INTEGER PRIMARY KEY)"), ("posts", "CREATE TABLE posts (id INTEGER PRIMARY KEY, author INTEGER REFERENCES authors(id), body TEXT)")][..], &others[..]].concat());
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("authors is still in the database")
            && out.contains("posts is defined differently in the database")
            && out.contains("REFERENCES \"people\"(\"id\")"),
        "{out}"
    );
    assert!(mock.writes().is_empty(), "{:?}", mock.writes());

    // 3. Each of the view, the trigger and the full-text table missing in turn: refused, and named. A table of the
    // view's name is not the view
    for (missing, said) in [
        (0, "the view recent is not in the database"),
        (1, "the trigger posts_added is not in the database"),
        (2, "the virtual table posts_fts is not in the database"),
    ] {
        let rest: Vec<(&str, &str)> = others
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != missing)
            .map(|(_, o)| *o)
            .collect();
        set_schema(&[&tables[..], &rest[..]].concat());
        let (code, out) = migrate(&[]);
        assert_eq!(code, Some(1), "{out}");
        assert!(
            out.contains(said) && out.contains("1 problem(s). Nothing was recorded"),
            "{out}"
        );
    }
    set_schema(
        &[
            &tables[..],
            &others[1..],
            &[("recent", "CREATE TABLE recent (id INTEGER)")][..],
        ]
        .concat(),
    );
    let (code, out) = migrate(&[]);
    assert!(
        code == Some(1) && out.contains("the view recent is not in the database"),
        "{out}"
    );
    assert!(mock.writes().is_empty(), "{:?}", mock.writes());

    // 4. Recorded
    set_schema(&[&tables[..], &others[..]].concat());
    let (code, out) = migrate(&[]);
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(
        mock.applied(),
        ["0001_tables.sql", "0002_rename.sql", "0003_more.sql"]
    );
    let _ = fs::remove_dir_all(site.parent().unwrap());
}

#[test]
fn nothing_is_sent_for_an_unknown_binding_a_local_database_or_a_misnamed_file() {
    let (site, repo) = site("refused");
    let dir = site.join("db/migrations/APP_DB");
    fs::write(
        dir.join("0001_items.sql"),
        "CREATE TABLE items (id INTEGER PRIMARY KEY);\n",
    )
    .unwrap();
    let mock = Mock::start();
    // A binding the mode does not have
    fs::create_dir_all(site.join("db/migrations/OTHER")).unwrap();
    fs::write(
        site.join("db/migrations/OTHER/0001_x.sql"),
        "CREATE TABLE x (y);",
    )
    .unwrap();
    let (code, out) = hermet(&site, &repo, &mock, &["d1", "migrate", "OTHER"]);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("mode default binds no D1 database to OTHER (its D1 bindings: APP_DB)")
            && out.contains("No Cloudflare API was called"),
        "{out}"
    );
    // A local-only database ID
    let (code, out) = hermet(
        &site,
        &repo,
        &mock,
        &["d1", "migrate", "APP_DB", "--mode", "local"],
    );
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("(local-app-db) is not a real database's (a UUID)"),
        "{out}"
    );
    // A misnamed file: stops before the checks
    fs::write(dir.join("schema.sql"), "CREATE TABLE s (x);").unwrap();
    let (code, out) = hermet(&site, &repo, &mock, &["d1", "migrate", "APP_DB"]);
    assert_eq!(code, Some(2), "{out}");
    assert!(
        out.contains("schema.sql: a migration file is named NNNN_name.sql"),
        "{out}"
    );
    assert!(mock.queries().is_empty(), "{:?}", mock.queries());
    fs::remove_file(dir.join("schema.sql")).unwrap();
    // A database with Wrangler's history and not Hermet's: stops before any write
    mock.state.lock().unwrap().wrangler = true;
    let (code, out) = hermet(&site, &repo, &mock, &["d1", "migrate", "APP_DB"]);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("has Wrangler's migration history (d1_migrations) and none of Hermet's")
            && out.contains("--mark-applied"),
        "{out}"
    );
    assert!(mock.writes().is_empty(), "{:?}", mock.writes());
    // --check stops there too (exit 1), and writes nothing
    let (code, _) = hermet(&site, &repo, &mock, &["d1", "migrate", "APP_DB", "--check"]);
    assert_eq!(code, Some(1));
    // --mark-applied is the way onto such a database: it compares, runs nothing, and records
    fs::write(
        dir.join("0001_items.sql"),
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL DEFAULT 'a, b');\n",
    )
    .unwrap();
    // A default that differs only by a space inside its quotes is another definition: nothing is recorded
    mock.state.lock().unwrap().schema = vec![(
        "items".to_string(),
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL DEFAULT 'a,b')".to_string(),
    )];
    let (code, out) = hermet(
        &site,
        &repo,
        &mock,
        &["d1", "migrate", "APP_DB", "--mark-applied"],
    );
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("items is defined differently in the database"),
        "{out}"
    );
    assert!(mock.writes().is_empty(), "{:?}", mock.writes());
    mock.state.lock().unwrap().schema = vec![(
        "items".to_string(),
        "CREATE TABLE items (id INTEGER PRIMARY KEY,  name TEXT NOT NULL DEFAULT 'a, b')"
            .to_string(),
    )];
    let (code, out) = hermet(
        &site,
        &repo,
        &mock,
        &["d1", "migrate", "APP_DB", "--mark-applied"],
    );
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("Wrangler's table is left as it is")
            && out.contains("recorded as applied (not run): 0001_items.sql"),
        "{out}"
    );
    assert_eq!(mock.applied(), ["0001_items.sql"]);
    // With Hermet's history there, the ordinary command and --check work again
    let (code, out) = hermet(&site, &repo, &mock, &["d1", "migrate", "APP_DB", "--check"]);
    assert_eq!(code, Some(0), "{out}");
    // --check and --mark-applied together are refused as arguments (exit 2), before anything is read
    mock.clear_log();
    let (code, out) = hermet(
        &site,
        &repo,
        &mock,
        &["d1", "migrate", "APP_DB", "--check", "--mark-applied"],
    );
    assert_eq!(code, Some(2), "{out}");
    assert!(
        out.contains("--check and --mark-applied cannot be used together")
            && mock.queries().is_empty(),
        "{out}"
    );
    let _ = fs::remove_dir_all(site.parent().unwrap());
}

/// `--mark-applied` chunks large migration sets at 100 statements per batch (including `CREATE_HISTORY` in the first
/// batch) and stays idempotent when retried after a refused or dropped batch.
#[test]
fn mark_applied_chunks_large_batches_and_retries_without_duplicates() {
    let (site, repo) = site("mark-chunk");
    let dir = site.join("db/migrations/APP_DB");
    fs::write(
        dir.join("0001_items.sql"),
        "CREATE TABLE items (id INTEGER PRIMARY KEY);\n",
    )
    .unwrap();
    for i in 2..=105 {
        fs::write(
            dir.join(format!("{i:04}_row.sql")),
            format!("INSERT INTO items (id) VALUES ({i});\n"),
        )
        .unwrap();
    }
    let mock = Mock::start();
    mock.state.lock().unwrap().schema = vec![(
        "items".to_string(),
        "CREATE TABLE items (id INTEGER PRIMARY KEY)".to_string(),
    )];
    let migrate = || {
        hermet(
            &site,
            &repo,
            &mock,
            &["d1", "migrate", "APP_DB", "--mark-applied"],
        )
    };

    // 0. If the first batch (with CREATE_HISTORY) is refused, report the table creation and chunk range
    mock.state
        .lock()
        .unwrap()
        .mark_batch_fails
        .push_back(Some(MarkBatchFail::Refuse));
    let (code, out) = migrate();
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("Failed: creating the history table hermet_d1_migrations and recording 0001_items.sql to 0099_row.sql") && out.contains("Nothing was recorded"),
        "{out}"
    );
    assert!(mock.applied().is_empty());

    // 1. First batch succeeds (CREATE_HISTORY + 99 INSERTs = 100 statements); second batch is refused
    mock.clear_log();
    {
        let mut s = mock.state.lock().unwrap();
        s.mark_batch_fails.push_back(None);
        s.mark_batch_fails.push_back(Some(MarkBatchFail::Refuse));
    }
    let (code, out) = migrate();
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("Failed: recording 0100_row.sql to 0105_row.sql")
            && out.contains("The chunk (0100_row.sql to 0105_row.sql) was not recorded")
            && out.contains("99 file(s) were recorded before it"),
        "{out}"
    );
    assert_eq!(mock.writes().len(), 2);
    assert_eq!(mock.mark_batch_sizes(), [100, 6]);
    assert_eq!(mock.applied().len(), 99);

    // 2. Retry records only the remaining 6 files in 1 batch (no CREATE_HISTORY, no duplicates)
    mock.clear_log();
    let (code, out) = migrate();
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("recorded as applied (not run): 0100_row.sql")
            && out.contains("recorded as applied (not run): 0105_row.sql")
            && out.contains("Recorded 6 file(s)"),
        "{out}"
    );
    assert_eq!(mock.writes().len(), 1);
    assert_eq!(mock.mark_batch_sizes(), [6]);
    assert!(
        !mock.writes()[0].contains("CREATE TABLE"),
        "{:?}",
        mock.writes()
    );
    assert_eq!(mock.applied().len(), 105);

    // 3. Dropped response after commit: add 2 more files, lose the batch answer after commit, then re-run
    fs::write(
        dir.join("0106_row.sql"),
        "INSERT INTO items (id) VALUES (106);\n",
    )
    .unwrap();
    fs::write(
        dir.join("0107_row.sql"),
        "INSERT INTO items (id) VALUES (107);\n",
    )
    .unwrap();
    mock.clear_log();
    mock.state
        .lock()
        .unwrap()
        .mark_batch_fails
        .push_back(Some(MarkBatchFail::LoseAfterCommit));
    let (code, out) = migrate();
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("Failed: recording 0106_row.sql to 0107_row.sql (no answer:")
            && out.contains("The result of the chunk (0106_row.sql to 0107_row.sql) is unknown")
            && out.contains("0 file(s) were recorded before it"),
        "{out}"
    );
    assert_eq!(mock.applied().len(), 107);

    // Add 1 more file and retry: 0106 and 0107 are already recorded, so only 0108 is sent
    fs::write(
        dir.join("0108_row.sql"),
        "INSERT INTO items (id) VALUES (108);\n",
    )
    .unwrap();
    mock.clear_log();
    let (code, out) = migrate();
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("recorded as applied (not run): 0108_row.sql")
            && out.contains("Recorded 1 file(s)"),
        "{out}"
    );
    assert_eq!(mock.writes(), ["BATCH RECORD 0108_row.sql"]);
    assert_eq!(mock.applied().len(), 108);
    let _ = fs::remove_dir_all(site.parent().unwrap());
}

/// `--preview`: the database for Previews. What production has deployed now is read first, and nothing is read from or written
/// to a database it has, or when it cannot be read.
#[test]
fn previews_have_their_own_database_and_productions_is_never_touched() {
    let (site, repo) = site("preview");
    let config = |production: &str, call: &str| {
        fs::write(
            site.join("cloudflare.rs"),
            format!(
                r#"use hermet_config::*;
pub const APP_DB: D1 = D1::binding("APP_DB");
pub fn site() -> Site {{ Site::new(default).mode("staging", staging){call} }}
fn default(_: &Ctx) -> Result<Config, ConfigError> {{ Ok(Config::new().worker(Worker::new("migrate-site").compatibility_date("2026-11-13").env(APP_DB, bindings::d1().id("{production}").name("migrate-site-db")))) }}
fn staging(_: &Ctx) -> Result<Config, ConfigError> {{ Ok(Config::new().worker(Worker::new("migrate-site-staging").compatibility_date("2026-11-13").env(APP_DB, bindings::d1().id("{STAGING_DB}")))) }}
#[allow(dead_code)]
fn preview(_: &Ctx) -> Result<Preview, ConfigError> {{ Ok(Preview::new().env(APP_DB, bindings::d1().id("{PREVIEW_DB}").name("for-previews"))) }}
"#
            ),
        )
        .unwrap();
    };
    let preview = ".preview(preview)";
    fs::write(
        site.join("db/migrations/APP_DB/0001_items.sql"),
        "CREATE TABLE items (id INTEGER PRIMARY KEY);",
    )
    .unwrap();
    let mock = Mock::start();
    let production = |answers: Vec<(&'static str, String)>| {
        let mut s = mock.state.lock().unwrap();
        s.production = answers;
        s.asked.clear();
    };
    let asked = || mock.state.lock().unwrap().asked.clone();
    let good = |result: &str| format!("{{\"success\":true,\"errors\":[],\"result\":{result}}}");
    let bad = |code: u32| {
        format!("{{\"success\":false,\"errors\":[{{\"code\":{code},\"message\":\"x\"}}],\"result\":null}}")
    };
    let deployments = good(
        r#"{"deployments":[{"versions":[{"version_id":"a1","percentage":90},{"version_id":"b2","percentage":10}]},{"versions":[{"version_id":"c3","percentage":100}]}]}"#,
    );
    let version =
        |bindings: &str| good(&format!("{{\"resources\":{{\"bindings\":[{bindings}]}}}}"));
    let d1 =
        |name: &str, id: &str| format!("{{\"type\":\"d1\",\"name\":\"{name}\",\"id\":\"{id}\"}}");
    let run = |args: &[&str]| {
        let mut all = vec!["d1", "migrate", "APP_DB"];
        all.extend(args);
        hermet(&site, &repo, &mock, &all)
    };

    // Stopped before any API call: with a mode, with no database for Previews, and with production's in cloudflare.rs
    for (own, call, args, said) in [
        (
            DB,
            preview,
            &["--preview", "--mode", "default"][..],
            "--preview and --mode cannot be used together",
        ),
        (
            DB,
            "",
            &["--preview"],
            "the Previews of this site need what they use in place of production's APP_DB (a D1 database)",
        ),
        (
            PREVIEW_DB,
            preview,
            &["--preview"],
            "APP_DB in Site::preview connects to what production's APP_DB does",
        ),
    ] {
        config(own, call);
        let (code, out) = run(args);
        assert!(code != Some(0) && out.contains(said), "{code:?} {out}");
        assert!(asked().is_empty() && mock.queries().is_empty(), "{out}");
    }
    config(DB, preview);

    // Deployed, in a version that has a part of the traffic, under another name and in other letters
    let shared = vec![
        ("deployments", deployments.clone()),
        ("versions/a1", version(&d1("APP_DB", DB))),
        (
            "versions/b2",
            version(&format!(
                "{{\"type\":\"ai\",\"name\":\"AI\"}},{}",
                d1("OLD_DB", &PREVIEW_DB.to_uppercase())
            )),
        ),
    ];
    for args in [
        &["--preview"][..],
        &["--preview", "--plan"],
        &["--preview", "--check"],
        &["--preview", "--mark-applied"],
    ] {
        production(shared.clone());
        let (code, out) = run(args);
        assert_eq!(code, Some(1), "{out}");
        assert!(out.contains("APP_DB in Site::preview is the D1 database (aaaaaaaa-2222-3333-4444-555555555555) that production has now: the deployed Worker migrate-site binds it to OLD_DB"), "{out}");
        assert_eq!(asked(), ["deployments", "versions/a1", "versions/b2"]);
        assert!(mock.queries().is_empty(), "{out}");
    }

    // Not known is not "no": a refusal, an answer in another form, a version that is not there
    for answers in [
        vec![("deployments", bad(10000))],
        vec![("deployments", good("{}"))],
        vec![("deployments", good(r#"{"deployments":[{"versions":[]}]}"#))],
        vec![
            ("deployments", deployments.clone()),
            ("versions/a1", bad(7999)),
        ],
        vec![
            ("deployments", deployments.clone()),
            ("versions/a1", bad(10007)),
        ],
        vec![
            ("deployments", deployments.clone()),
            ("versions/a1", good("{}")),
        ],
        vec![
            ("deployments", deployments.clone()),
            ("versions/a1", version(r#"{"type":"d1","name":"APP_DB"}"#)),
        ],
        // An ID that is not one: it differs from every database's, which says nothing
        vec![
            ("deployments", deployments.clone()),
            ("versions/a1", version(&d1("APP_DB", ""))),
        ],
        vec![
            ("deployments", deployments.clone()),
            ("versions/a1", version(&d1("APP_DB", DB))),
            ("versions/b2", version(&d1("APP_DB", "aaaaaaaa22223333"))),
        ],
    ] {
        production(answers.clone());
        let (code, out) = run(&["--preview"]);
        assert_eq!(code, Some(1), "{answers:?} {out}");
        assert!(
            out.contains("whether production uses this database is not known")
                && out.contains("No migration was applied"),
            "{answers:?} {out}"
        );
        assert!(mock.queries().is_empty(), "{out}");
    }

    // Production has another: applied to the database for Previews, and --check says how to apply
    let apart = vec![
        ("deployments", deployments.clone()),
        ("versions/a1", version(&d1("APP_DB", DB))),
        ("versions/b2", version("")),
    ];
    production(apart);
    let (code, out) = run(&["--preview", "--check"]);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("Apply with: hermet d1 migrate APP_DB --preview"),
        "{out}"
    );
    let (code, out) = run(&["--preview"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains(&format!(
            "Database: APP_DB -> for-previews ({PREVIEW_DB}), Previews"
        )),
        "{out}"
    );
    assert_eq!(mock.applied(), ["0001_items.sql"]);

    // Recorded without running, in the same database
    {
        let mut s = mock.state.lock().unwrap();
        s.history.clear();
        s.schema = vec![(
            "items".into(),
            "CREATE TABLE items (id INTEGER PRIMARY KEY)".into(),
        )];
    }
    let (code, out) = run(&["--preview", "--mark-applied"]);
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(mock.applied(), ["0001_items.sql"]);

    // Never deployed, as Cloudflare says it: nothing to compare with
    for none in [bad(10007), good(r#"{"deployments":[]}"#)] {
        production(vec![("deployments", none)]);
        let (code, out) = run(&["--preview", "--check"]);
        assert_eq!(code, Some(0), "{out}");
    }

    // A command that is suggested is about the same database: for Previews, and for a mode that is named. The history of
    // Wrangler, an answer that was lost with the file not in the history, and a history that cannot be read after it
    // The folder of the files and the site go with it, as words a shell reads back as they were given
    let elsewhere = site.join("db/it's custom");
    fs::create_dir(&elsewhere).unwrap();
    fs::copy(
        site.join("db/migrations/APP_DB/0001_items.sql"),
        elsewhere.join("0001_items.sql"),
    )
    .unwrap();
    let dir = site.to_str().unwrap();
    let usual = site.join("db/migrations/APP_DB");
    for (target, flag, folder) in [
        (&["--preview"][..], "--preview".to_string(), &usual),
        (&["--mode", "staging"], "--mode staging".to_string(), &usual),
        (
            &["--dir", dir, "--from", "db/it's custom", "--preview"],
            format!(r"--preview --from 'db/it'\''s custom' --dir {dir}"),
            &elsewhere,
        ),
    ] {
        let file = folder.join("0002_more.sql");
        {
            let mut s = mock.state.lock().unwrap();
            (s.created, s.wrangler) = (false, true);
            s.history.clear();
        }
        let (code, out) = run(target);
        assert_eq!(code, Some(1), "{out}");
        assert!(
            out.contains(&format!("hermet d1 migrate APP_DB {flag} --mark-applied")),
            "{out}"
        );
        for (sql, after) in [("LOSE_PENDING", "before"), ("LOSE_ALL", "once")] {
            fs::write(&file, format!("CREATE TABLE more (id INTEGER); -- {sql}\n")).unwrap();
            mock.state.lock().unwrap().wrangler = false;
            let mut check = target.to_vec();
            check.push("--check");
            if after == "before" {
                let (code, out) = run(&check);
                assert_eq!(code, Some(1), "{out}");
                assert!(
                    out.ends_with(&format!("Apply with: hermet d1 migrate APP_DB {flag}\n")),
                    "{out}"
                );
            }
            let (code, out) = run(target);
            assert_eq!(code, Some(1), "{out}");
            assert!(
                out.contains(&format!(
                    "run hermet d1 migrate APP_DB {flag} --plan {after}"
                )),
                "{out}"
            );
        }
        let mut s = mock.state.lock().unwrap();
        s.broken = false;
        s.pending = None;
        // Each of them reached its own database, and no other
        let own = if flag.starts_with("--preview") {
            PREVIEW_DB
        } else {
            STAGING_DB
        };
        let databases = std::mem::take(&mut s.databases);
        assert!(
            !databases.is_empty() && databases.iter().all(|db| db == own),
            "{flag}: {databases:?}"
        );
        fs::remove_file(&file).unwrap();
    }

    // Without --preview the Worker is not asked about, and the database is production's
    production(Vec::new());
    assert_eq!(run(&["--plan"]).0, Some(0));
    assert!(asked().is_empty());
    let databases = mock.state.lock().unwrap().databases.clone();
    assert!(!databases.is_empty() && databases.iter().all(|db| db == DB));
    let _ = fs::remove_dir_all(site.parent().unwrap());
}
