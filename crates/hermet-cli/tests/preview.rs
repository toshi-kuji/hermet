//! Runs `hermet preview` against a local mock of Cloudflare's API (127.0.0.1): what is sent, in which order, and that none of
//! it changes production. Nothing is sent to a real account.
//!
//! It builds a real site (examples/login: D1, KV, Rate Limiting, email, sessions, a cron trigger, public files), so it runs
//! only with HERMET_DEPLOY_MOCK_TEST=1, like `deploy_mock`. What is read and compared before the first write is tested
//! without a build in `src/preview.rs`.
#![cfg(unix)]

use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
};

const PRODUCTION_DB: &str = "11111111-2222-3333-4444-555555555555";
const PREVIEW_DB: &str = "aaaaaaaa-2222-3333-4444-555555555555";
const PRODUCTION_KV: &str = "11111111111111111111111111111111";
const PREVIEW_KV: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// What the account has, as the mock answers it.
#[derive(Default)]
struct Account {
    /// The requests: the method and what follows the account in the path, and the body
    log: Vec<(String, String)>,
    worker: bool,
    deployed: bool,
    preview: bool,
    /// `env` of the Preview's last deployment
    latest: Option<&'static str>,
    /// The next deployment is refused, with a message that repeats what was sent
    refuse: bool,
    /// The Preview was made while the Worker had a Previews Base
    based: bool,
    /// `env` in the answer to a deployment
    env: Option<&'static str>,
}

fn answer(account: &mut Account, route: &str, body: &str) -> (u16, String) {
    let good = |result: String| {
        (
            200,
            format!("{{\"success\":true,\"errors\":[],\"result\":{result}}}"),
        )
    };
    let bad = |code: u32, message: &str| {
        (400, format!("{{\"success\":false,\"errors\":[{{\"code\":{code},\"message\":{message:?}}}],\"result\":null}}"))
    };
    let preview = |account: &Account| {
        let deployed = match account.latest {
            Some(_) => "\"2027-01-01T00:00:00Z\"",
            None => "null",
        };
        format!("{{\"id\":\"p1\",\"name\":\"fix/Login\",\"slug\":\"fix-login\",\"urls\":[\"https://fix-login-hermet-login.x.workers.dev\"],\"deployed_on\":{deployed}}}")
    };
    match route {
        "GET /workers/workers/hermet-login" if account.worker => good(format!(
            "{{\"subdomain\":{{\"enabled\":true,\"previews_enabled\":true}},\"deployed_on\":{}}}",
            if account.deployed {
                "\"2027-01-01T00:00:00Z\""
            } else {
                "null"
            }
        )),
        "GET /workers/scripts/hermet-login/deployments" if account.worker => {
            good(if account.deployed {
                "{\"deployments\":[{\"versions\":[{\"version_id\":\"a1\"}]}]}".to_string()
            } else {
                "{\"deployments\":[]}".to_string()
            })
        }
        "GET /workers/workers/hermet-login" | "GET /workers/scripts/hermet-login/deployments" => {
            bad(10007, "This Worker does not exist on your account.")
        }
        "GET /workers/scripts/hermet-login/versions/a1" => good(format!(
            "{{\"resources\":{{\"bindings\":[{{\"type\":\"d1\",\"name\":\"DB\",\"id\":\"{PRODUCTION_DB}\"}}]}}}}"
        )),
        "GET /workers/scripts/hermet-login/secrets" => good(
            "[{\"name\":\"LOGIN_KEY\"},{\"name\":\"API_TOKEN\"},{\"name\":\"HERMET_SESSION_KEY_1\"}]".to_string(),
        ),
        "GET /workers/workers/hermet-login/previews?page=1&per_page=100" => good(format!(
            "[{}]",
            if account.preview {
                preview(account)
            } else {
                String::new()
            }
        )),
        "GET /workers/workers/hermet-login/previews/p1/deployments/latest" => {
            good(format!("{{\"env\":{}}}", account.latest.unwrap()))
        }
        "POST /workers/workers" => {
            account.worker = true;
            good("{\"id\":\"w1\"}".to_string())
        }
        "POST /workers/scripts/hermet-login/assets-upload-session" => {
            good("{\"jwt\":\"assets-jwt\",\"buckets\":[]}".to_string())
        }
        "POST /workers/workers/hermet-login/previews" => {
            account.preview = true;
            good(preview(account))
        }
        "POST /workers/workers/hermet-login/previews/p1/deployments" if account.refuse => {
            bad(10021, &format!("mock: {}", session_key(body).unwrap_or_default()))
        }
        // As Cloudflare does for a Preview that was made without a Previews Base
        "POST /workers/workers/hermet-login/previews/p1/deployments" if !account.based && body.contains(":null") => {
            bad(10021, "'env.OLD' must be an object")
        }
        "POST /workers/workers/hermet-login/previews/p1/deployments" => good(format!(
            "{{\"id\":\"d1\",\"urls\":[\"https://d1-hermet-login.x.workers.dev\"]{}}}",
            account.env.map(|env| format!(",\"env\":{env}")).unwrap_or_default()
        )),
        "DELETE /workers/workers/hermet-login/previews/p1" => {
            account.preview = false;
            good("null".to_string())
        }
        other => bad(7003, &format!("mock: {other}")),
    }
}

/// The session key in a deployment's metadata.
fn session_key(body: &str) -> Option<&str> {
    body.split_once("\"HERMET_SESSION_KEY_1\":{\"type\":\"secret_text\",\"text\":\"")?
        .1
        .split('"')
        .next()
}

fn serve(account: Arc<Mutex<Account>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let Some((route, body)) = request(&mut stream) else {
                continue;
            };
            let route = route.replace("/accounts/acct123", "");
            let mut account = account.lock().unwrap();
            let (status, text) = answer(&mut account, &route, &body);
            account.log.push((route, body));
            let _ = write!(stream, "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
        }
    });
    base
}

fn request(stream: &mut TcpStream) -> Option<(String, String)> {
    let (mut all, mut chunk) = (Vec::new(), [0u8; 65536]);
    let head = loop {
        let n = stream.read(&mut chunk).ok().filter(|n| *n > 0)?;
        all.extend_from_slice(&chunk[..n]);
        if let Some(at) = all.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
    };
    let text = String::from_utf8_lossy(&all[..head]).to_string();
    let length = text
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    while all.len() < head + 4 + length {
        let n = stream.read(&mut chunk).ok().filter(|n| *n > 0)?;
        all.extend_from_slice(&chunk[..n]);
    }
    let route = text.split(' ').take(2).collect::<Vec<_>>().join(" ");
    Some((route, String::from_utf8_lossy(&all[head + 4..]).to_string()))
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), to).unwrap();
        }
    }
}

/// examples/login in a folder of its own, with preview URLs on and a configuration for Previews
fn site(repo: &Path) -> PathBuf {
    let from = repo.join("examples/login");
    let dir = std::env::temp_dir().join(format!("hermet-preview-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for folder in ["src", "public", "db"] {
        copy(&from.join(folder), &dir.join(folder));
    }
    fs::copy(from.join("build.rs"), dir.join("build.rs")).unwrap();
    fs::copy(repo.join("Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    let root = fs::read_to_string(repo.join("Cargo.toml")).unwrap();
    let crates = format!("path = \"{}/", repo.join("crates").display());
    let mut toml = fs::read_to_string(from.join("Cargo.toml"))
        .unwrap()
        .replace("path = \"../../crates/", &crates);
    for line in root.lines() {
        if let Some((name, _)) = line.split_once(" = ") {
            toml = toml.replace(&format!("{name} = {{ workspace = true }}"), line);
        }
    }
    toml.push_str("\n[workspace]\n\n");
    toml.push_str(&root[root.find("[profile.release]").unwrap()..]);
    fs::write(dir.join("Cargo.toml"), toml).unwrap();
    let config = fs::read_to_string(from.join("cloudflare.rs")).unwrap();
    let mut edited = config
        .replace(".preview_urls(false)", ".preview_urls(true)")
        .replace(
            "Site::new(default)",
            "Site::new(default).preview(for_previews)",
        );
    edited.push_str(&format!(
        r#"
fn for_previews(_: &Ctx) -> Result<Preview, ConfigError> {{
    Ok(Preview::new()
        .env(MAIL, bindings::send_email().allowed_destination_addresses(["test@example.com"]))
        .env(DB, bindings::d1().id("{PREVIEW_DB}"))
        .env(SESSIONS, bindings::kv().id("{PREVIEW_KV}"))
        .env(BRAKE, bindings::rate_limit().namespace("1003").simple(30, 60))
        .env("LOGIN_FROM", bindings::text("preview@example.com")))
}}
"#
    ));
    assert!(edited.contains(".preview_urls(true)") && edited.contains(".preview(for_previews)"));
    fs::write(dir.join("cloudflare.rs"), edited).unwrap();
    dir
}

#[test]
fn a_preview_is_made_kept_and_deleted_without_a_change_to_production() {
    if std::env::var("HERMET_DEPLOY_MOCK_TEST").as_deref() != Ok("1") {
        eprintln!("skipped: HERMET_DEPLOY_MOCK_TEST=1 is not set");
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let dir = site(&repo);
    let account = Arc::new(Mutex::new(Account::default()));
    let base = serve(account.clone());
    let hermet = |args: &[&str]| -> (bool, String, Vec<(String, String)>) {
        account.lock().unwrap().log.clear();
        let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args(args)
            .arg("--dir")
            .arg(&dir)
            .env("CLOUDFLARE_API_TOKEN", "test-token")
            .env("CLOUDFLARE_ACCOUNT_ID", "acct123")
            .env("HERMET_TEST_API_BASE", &base)
            .env("CARGO_TARGET_DIR", repo.join("target"))
            .env("LOGIN_FROM", "shop@example.com")
            .env("LOGIN_DB_ID", PRODUCTION_DB)
            .env("LOGIN_SESSIONS_ID", PRODUCTION_KV)
            .env_remove("GITHUB_HEAD_REF")
            .env_remove("WORKERS_CI_BRANCH")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string()
            + &String::from_utf8_lossy(&out.stderr);
        let log = std::mem::take(&mut account.lock().unwrap().log);
        (out.status.success(), text, log)
    };
    let routes = |log: &[(String, String)]| -> Vec<String> {
        log.iter().map(|(route, _)| route.clone()).collect()
    };
    let writes = |log: &[(String, String)]| -> Vec<String> {
        let all = routes(log);
        // Everything is read before the first write
        let first = all.iter().position(|r| !r.starts_with("GET ")).unwrap();
        assert!(
            !all[first..].iter().any(|r| r.starts_with("GET ")),
            "{all:?}"
        );
        all[first..].to_vec()
    };
    const ASSETS: &str = "POST /workers/scripts/hermet-login/assets-upload-session";
    const DEPLOY: &str = "POST /workers/workers/hermet-login/previews/p1/deployments";

    // Not a branch, and a mode: nothing is asked
    let (ok, out, log) = hermet(&["preview"]);
    assert!(
        !ok && out.contains("hermet preview --name <name>") && log.is_empty(),
        "{out}"
    );
    let (ok, out, log) = hermet(&["preview", "--mode", "local"]);
    assert!(
        !ok && out.contains("--mode is not an option here") && log.is_empty(),
        "{out}"
    );

    // 1. Before the first deploy, on a branch. The Worker is made with the addresses a deploy would give it, and no version
    for args in [&["init", "-q"][..], &["checkout", "-q", "-b", "fix/Login"]] {
        let git = Command::new("git").args(args).current_dir(&dir).status();
        assert!(git.unwrap().success());
    }
    // What a build for production left: it must not be taken for the one of the Preview
    let (ok, out, _) = hermet(&["build"]);
    assert!(ok && out.contains("Build record: "), "{out}");
    let (ok, out, log) = hermet(&["preview"]);
    assert!(ok, "{out}");
    assert_eq!(
        writes(&log),
        [
            "POST /workers/workers",
            ASSETS,
            "POST /workers/workers/hermet-login/previews",
            DEPLOY
        ]
    );
    let sent = |log: &[(String, String)], of: &str| -> String {
        log.iter().find(|(route, _)| route == of).unwrap().1.clone()
    };
    assert_eq!(
        sent(&log, "POST /workers/workers"),
        r#"{"name":"hermet-login","subdomain":{"enabled":true,"previews_enabled":true}}"#
    );
    assert_eq!(
        sent(&log, "POST /workers/workers/hermet-login/previews"),
        r#"{"name":"fix/Login"}"#
    );
    let first = sent(&log, DEPLOY);
    for part in [
        r#""main_module":"hermet-preview.js""#,
        &format!(r#""DB":{{"type":"d1","id":"{PREVIEW_DB}"}}"#),
        &format!(r#""SESSIONS":{{"type":"kv_namespace","namespace_id":"{PREVIEW_KV}"}}"#),
        r#""LOGIN_FROM":{"type":"plain_text","text":"preview@example.com"}"#,
        r#""namespace_id":"1003""#,
        r#""allowed_destination_addresses":["test@example.com"]"#,
        r#""jwt":"assets-jwt""#,
        r#"import worker from "./index.js";"#,
        "filename=\"_headers\"",
        "/*\n  X-Robots-Tag: noindex\n",
        "name=\"files\"; filename=\"index_bg.wasm\"",
    ] {
        assert!(first.contains(part), "{part}");
    }
    for part in [
        PRODUCTION_DB,
        PRODUCTION_KV,
        "shop@example.com",
        "\"bindings\"",
        "keep_bindings",
        ":null",
    ] {
        assert!(
            !first[..first.find("filename=").unwrap()].contains(part),
            "{part}"
        );
    }
    let key = session_key(&first).expect("a session key").to_string();
    assert!(!out.contains(&key));
    for said in [
        "Preview: fix/Login, of the Worker hermet-login",
        "Created the Preview fix/Login",
        "the latest deployment: https://fix-login-hermet-login.x.workers.dev\n",
        "this deployment: https://d1-hermet-login.x.workers.dev\n",
        "session key: made for this Preview",
        "cron triggers do not run in a Preview",
    ] {
        assert!(out.contains(said), "{said}: {out}");
    }

    // The build in place is the Preview's, and no deploy sends it. What makes a Preview different is not in it
    assert!(!dir.join("build/hermet-preview.js").exists());
    let headers = fs::read_to_string(dir.join(".hermet/public/_headers")).unwrap();
    assert!(!headers.to_lowercase().contains("x-robots-tag"));
    let (ok, out, log) = hermet(&["deploy", "--no-build"]);
    assert!(
        !ok && out.contains("No Cloudflare API was called") && log.is_empty(),
        "{out}"
    );

    // 2. Production is deployed, and the Preview is updated: its key and its other secrets are taken over by name, and a
    //    binding that cloudflare.rs no longer names is taken off. Where Cloudflare refuses a removal, the binding is not sent
    {
        let mut account = account.lock().unwrap();
        account.deployed = true;
        account.env = Some(r#"{"DB":{"type":"d1"}}"#);
        account.latest = Some(
            r#"{"DB":{"type":"d1","id":"x"},"OLD":{"type":"kv_namespace","namespace_id":"y"},"HERMET_SESSION_KEY_1":{"type":"secret_text"},"API_TOKEN":{"type":"secret_text"}}"#,
        );
    }
    let (ok, out, log) = hermet(&["preview", "--name", "fix/Login"]);
    assert!(ok, "{out}");
    assert_eq!(writes(&log), [ASSETS, DEPLOY, DEPLOY]);
    let update = &log.last().unwrap().1;
    for name in ["HERMET_SESSION_KEY_1", "API_TOKEN"] {
        assert!(
            update.contains(&format!(r#""{name}":{{"type":"inherit"}}"#)),
            "{update}"
        );
    }
    assert!(!update.contains("\"OLD\"") && !update.contains("\"LOGIN_KEY\":{"));
    account.lock().unwrap().based = true;
    let (_, _, log) = hermet(&["preview", "--name", "fix/Login"]);
    assert_eq!(writes(&log), [ASSETS, DEPLOY]);
    let update = sent(&log, DEPLOY);
    assert!(
        update.contains(r#""OLD":null"#) && update.contains(r#""API_TOKEN":{"type":"inherit"}"#)
    );
    assert!(
        out.contains("Updated the Preview fix/Login")
            && out.contains("secrets that production has and this Preview does not: LOGIN_KEY\n")
            && !out.contains("session key: made"),
        "{out}"
    );
    // A binding that is still there, or an answer that does not say it: not a success. And a deployment that is refused for
    // another reason, with the same code, is not sent again without the removal
    for (env, refuse, said) in [
        (
            Some(r#"{"OLD":{"type":"kv_namespace"}}"#),
            false,
            "it still has OLD",
        ),
        (None, false, "does not say whether it still has OLD"),
        (None, true, "the Preview's deployment (HTTP 400"),
    ] {
        {
            let mut account = account.lock().unwrap();
            (account.env, account.refuse) = (env, refuse);
        }
        let (ok, out, log) = hermet(&["preview", "--name", "fix/Login"]);
        assert!(
            !ok && out.contains(said) && !out.contains("Updated the Preview"),
            "{out}"
        );
        assert_eq!(writes(&log), [ASSETS, DEPLOY]);
    }

    // 3. A first deployment that is refused: the key is not shown, and production is as it was
    {
        let mut account = account.lock().unwrap();
        (account.latest, account.refuse) = (None, true);
    }
    let (ok, out, log) = hermet(&["preview"]);
    let refused = sent(&log, DEPLOY);
    let second = session_key(&refused).expect("a session key");
    assert_ne!(second, key);
    assert!(
        !ok && !out.contains(second)
            && out.contains("error code 10021")
            && out.contains("Production was not changed")
            && out.contains("exists without a deployment"),
        "{out}"
    );
    assert_eq!(writes(&log), [ASSETS, DEPLOY]);

    // 4. The list, and the deletion of the one that is named
    let (ok, out, _) = hermet(&["preview", "list"]);
    assert!(
        ok && out.contains("Previews of the Worker hermet-login: 1\n  fix/Login (no deployment)"),
        "{out}"
    );
    for (args, said) in [
        (&["preview", "delete"][..], "--name <name> is missing"),
        (
            &["preview", "delete", "--name", "fix-login"],
            "has no Preview named fix-login",
        ),
    ] {
        let (ok, out, log) = hermet(args);
        assert!(!ok && out.contains(said), "{out}");
        assert!(log.iter().all(|(route, _)| route.starts_with("GET ")));
    }
    let (ok, out, log) = hermet(&["preview", "delete", "--name", "fix/Login"]);
    assert!(ok && out.contains("Deleted the Preview fix/Login"), "{out}");
    assert_eq!(
        writes(&log),
        ["DELETE /workers/workers/hermet-login/previews/p1"]
    );
    let _ = fs::remove_dir_all(&dir);
}
