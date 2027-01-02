//! `hermet deploy` and `hermet secret put` on a site configured in Rust (`cloudflare.rs`, no `wrangler.toml`), against a
//! local mock Cloudflare API (127.0.0.1). Nothing is sent to a real account.
//!
//! What is checked:
//! - The chosen mode's target is the one written to: `--mode dev` sends to dev's Worker, in the account dev names.
//! - The build is started with that mode (`HERMET_MODE`), whatever the caller's environment holds.
//! - The configuration is read only from exactly one result for the chosen mode. The site's own code runs when the
//!   configuration is evaluated and can print: a result for another mode, a second result for the same mode, or no result
//!   at all stops the command, and the mock API receives no request.
//!
//! The build is a stand-in `worker-build` (a shell script on PATH that records `HERMET_MODE` and writes `build/index.js`
//! and a Wasm file that says it answers the check of the manifest), and the check runs in a stand-in `workerd` (Node.js,
//! named by `HERMET_WORKERD_BIN`), so the tests need neither the real tools nor the wasm32 target.
#![cfg(unix)]

use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

mod free_port;
use free_port::free_port;

/// A request the mock API received: method, path, body.
type Req = (String, String, Vec<u8>);

/// The mock API: answers every request with success and records method and path.
struct Mock {
    base: String,
    log: Arc<Mutex<Vec<Req>>>,
}

impl Mock {
    fn start() -> Mock {
        Mock::start_with(false, |_| {})
    }

    /// `ask_for_files`: the upload session asks for every public file in its list (otherwise it has them all already).
    /// `on_request`: called with `METHOD path` when a request has arrived, before it is answered. The command is waiting
    /// for the answer then, so what this does to the site's files happens at a known point of the deploy.
    fn start_with(ask_for_files: bool, on_request: impl Fn(&str) + Send + 'static) -> Mock {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let log = Arc::new(Mutex::new(Vec::new()));
        let shared = log.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let Some(req) = read_request(&mut stream) else {
                    continue;
                };
                on_request(&format!("{} {}", req.0, req.1));
                let body = if req.1.ends_with("/secrets") {
                    "{\"success\":true,\"errors\":[],\"result\":[]}".to_string()
                } else if req.0 == "GET" && req.1.ends_with("/subdomain") {
                    "{\"success\":true,\"errors\":[],\"result\":{\"enabled\":true,\"previews_enabled\":true}}".to_string()
                } else if req.1.ends_with("/deployments") {
                    "{\"success\":true,\"errors\":[],\"result\":{\"deployments\":[{\"versions\":[{\"version_id\":\"a1\"}]}]}}".to_string()
                } else if req.1.ends_with("/versions/a1") {
                    "{\"success\":true,\"errors\":[],\"result\":{\"resources\":{\"bindings\":[]}}}"
                        .to_string()
                } else if req.1.ends_with("/assets-upload-session") && ask_for_files {
                    let text = String::from_utf8_lossy(&req.2).to_string();
                    let hashes: Vec<String> = text
                        .match_indices("\"hash\":\"")
                        .map(|(i, m)| format!("\"{}\"", &text[i + m.len()..i + m.len() + 32]))
                        .collect();
                    format!("{{\"success\":true,\"errors\":[],\"result\":{{\"jwt\":\"h.e30.s\",\"buckets\":[[{}]]}}}}", hashes.join(","))
                } else if req.1.ends_with("/assets-upload-session") {
                    // Every file is already there: the session's answer is the completion token
                    "{\"success\":true,\"errors\":[],\"result\":{\"jwt\":\"completion-jwt\",\"buckets\":[]}}".to_string()
                } else if req.1.contains("/workers/assets/upload") {
                    "{\"success\":true,\"errors\":[],\"result\":{\"jwt\":\"completion-jwt\"}}"
                        .to_string()
                } else {
                    "{\"success\":true,\"errors\":[],\"result\":{}}".to_string()
                };
                shared.lock().unwrap().push(req);
                let _ = write!(stream, "HTTP/1.1 200 X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        Mock { base, log }
    }

    /// Every request, as `METHOD path`
    fn requests(&self) -> Vec<String> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .map(|(m, p, _)| format!("{m} {p}"))
            .collect()
    }

    /// The requests that change something
    fn writes(&self) -> Vec<String> {
        self.requests()
            .into_iter()
            .filter(|r| !r.starts_with("GET "))
            .collect()
    }

    fn body_of(&self, request: &str) -> String {
        let log = self.log.lock().unwrap();
        let (_, _, body) = log
            .iter()
            .find(|(m, p, _)| format!("{m} {p}") == request)
            .unwrap_or_else(|| panic!("no request {request}"));
        String::from_utf8_lossy(body).to_string()
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Req> {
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
    let mut first = head.split("\r\n").next()?.split(' ');
    let (method, path) = (first.next()?.to_string(), first.next()?.to_string());
    let header = |name: &str| {
        head.split("\r\n").find_map(|l| {
            l.split_once(':')
                .filter(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.trim().to_string())
        })
    };
    let mut body = buf[head_end + 4..].to_vec();
    if let Some(len) = header("content-length").and_then(|l| l.parse::<usize>().ok()) {
        while body.len() < len {
            let n = stream.read(&mut chunk).ok()?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
    } else if header("transfer-encoding").is_some_and(|t| t.contains("chunked")) {
        // The chunk framing is left in: the tests only look for text inside the body
        while !body.ends_with(b"0\r\n\r\n") {
            let n = stream.read(&mut chunk).ok()?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
    }
    Some((method, path, body))
}

/// The folder of the stand-in tools.
fn tools() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("target/deploy-rust-tools")
}

/// A PATH that starts with a folder holding the stand-in `worker-build` (and the `cargo` Hermet starts before it): `--version` prints the version Hermet expects;
/// anything else is "the build", which records the mode it was started with, writes the Worker's main file and its Wasm
/// file and copies `static/` to the public directory (as the site's build script does in a real build); it fails if
/// `fail-build` exists. The Wasm file says it answers the check of the manifest, unless `old-hermet` exists (a Worker
/// built with a Hermet older than the check). It names the public files that `names-public-files` holds, if that exists.
fn path_with_worker_build() -> std::ffi::OsString {
    write_tools();
    let mut paths = vec![tools()];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    std::env::join_paths(paths).unwrap()
}

/// The stand-in `workerd` the check of the manifest runs in: it answers the check's path with the value in its
/// configuration, as the Shared Renderer of a real Worker does. In a site with `manifest-panics`, it prints a panic and answers
/// 500, as a Worker whose manifest stops; with `manifest-answers-wrong`, it answers another value; with
/// `manifest-redirects`, it answers with a redirect; with
/// `files-change-during-the-check`, it changes the site's `build/index.js` while it answers. The lines of
/// `manifest-headers` are headers of its answer.
fn fake_workerd() -> PathBuf {
    write_tools();
    tools().join("workerd")
}

const WORKER_BUILD: &str = "#!/bin/sh
if [ \"$1\" = \"--version\" ]; then echo 'worker-build 0.9.0'; exit 0; fi
printf '%s' \"${HERMET_MODE-unset}\" > built-with-mode
if [ -e fail-build ]; then exit 3; fi
mkdir -p build && printf 'import \"./index_bg.wasm\";\\nexport default {}; // %s\\n' \"$HERMET_MODE\" > build/index.js
if [ -e old-hermet ]; then printf '\\000asm\\001\\000\\000\\000' > build/index_bg.wasm
else printf '\\000asm\\001\\000\\000\\000\\000\\027\\025hermet_manifest_check\\002' > build/index_bg.wasm; fi
if [ -e names-public-files ]; then
  length=$(printf '%03o' $((20 + $(wc -c < names-public-files))))
  { printf \"\\\\000\\\\$length\\\\023hermet_public_files\"; cat names-public-files; } >> build/index_bg.wasm
fi
if [ -d static ]; then mkdir -p .hermet/public && cp static/* .hermet/public/; fi
";

/// The Cargo that Hermet starts before worker-build has nothing to compile here: the stand-in worker-build makes the Worker.
/// Every other Cargo command is the real one's.
const CARGO: &str = "#!/bin/sh
if [ \"$1 $2\" = 'build --lib' ]; then exit 0; fi
exec 'CARGO' \"$@\"
";

const WORKERD: &str = r#"#!/usr/bin/env node
const fs = require("node:fs");
const net = require("node:net");
const path = require("node:path");
const args = process.argv.slice(2);
if (args[0] === "--version") {
  console.log("workerd 2026-12-07");
  process.exit(0);
}
const value = fs.readFileSync("config.capnp", "utf8").match(/name = "HERMET_MANIFEST_CHECK", text = "([0-9a-f]+)"/)[1];
// The check runs in a folder of its own in .hermet/manifest-check of the site
const site = path.join("..", "..", "..");
const has = (name) => fs.existsSync(path.join(site, name));

function answer(conn) {
  let [status, body, extra] = [200, value, ""];
  if (has("manifest-panics")) {
    console.error("panicked at src/manifest.rs:9:10:\npage path /a has the same shape as /a, declared earlier\n    at stack");
    [status, body] = [500, "Internal Server Error"];
  } else if (has("manifest-answers-wrong")) {
    body = "0".repeat(32);
  } else if (has("manifest-redirects")) {
    [status, body, extra] = [307, "", "location: http://127.0.0.1:9/elsewhere\r\n"];
  }
  if (has("files-change-during-the-check")) fs.appendFileSync(path.join(site, "build", "index.js"), "// changed while the check ran\n");
  if (has("manifest-headers")) {
    for (const line of fs.readFileSync(path.join(site, "manifest-headers"), "utf8").split("\n").filter(Boolean)) extra += line + "\r\n";
  }
  conn.end(`HTTP/1.1 ${status} X\r\n${extra}content-length: ${body.length}\r\nconnection: close\r\n\r\n${body}`);
}

// Answers a request, and stays until it is stopped, as workerd does
const server = net.createServer((conn) => {
  let req = "";
  conn.on("data", (part) => {
    req += part;
    if (req.includes("\r\n\r\n")) answer(conn);
  });
});
server.listen({ fd: Number(args.find((arg) => arg.startsWith("--socket-fd=check=")).split("=")[2]) });
"#;

/// Writes the stand-in tools, once per test process (the tests run in parallel threads).
fn write_tools() {
    use std::os::unix::fs::PermissionsExt;
    static WRITTEN: std::sync::Once = std::sync::Once::new();
    WRITTEN.call_once(|| {
        let dir = tools();
        fs::create_dir_all(&dir).unwrap();
        let cargo = CARGO.replace("CARGO", env!("CARGO"));
        for (name, text) in [
            ("worker-build", WORKER_BUILD),
            ("cargo", &cargo),
            ("workerd", WORKERD),
        ] {
            let tmp = dir.join(format!("{name}.{}", std::process::id()));
            fs::write(&tmp, text).unwrap();
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)).unwrap();
            fs::rename(&tmp, dir.join(name)).unwrap();
        }
    });
}

/// Two modes with different Workers in different accounts. `EXTRA` is replaced by code that runs when dev is evaluated.
const CLOUDFLARE_RS: &str = r#"use hermet_config::*;
pub fn site() -> Site { Site::new(default).mode("dev", dev) }
fn base() -> Config { Config::new() }
fn default(_: &Ctx) -> Result<Config, ConfigError> { Ok(base().account_id("accountdefault").worker(Worker::new("deploy-site").compatibility_date("2026-11-13"))) }
fn dev(_: &Ctx) -> Result<Config, ConfigError> {
    EXTRA
    Ok(base().account_id("accountdev").worker(Worker::new("deploy-site-dev").compatibility_date("2026-11-13")))
}
"#;

struct Site(PathBuf);

impl Site {
    fn new(tag: &str, extra: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("hermet-deploy-rust-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src/pages")).unwrap();
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let dep = |name: &str| {
            format!(
                "{name} = {{ path = {:?} }}",
                crates.join(name).to_string_lossy()
            )
        };
        fs::write(
            dir.join("Cargo.toml"),
            format!("[package]\nname = \"deploy-site\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n\n[build-dependencies]\n{}\n{}\n\n[workspace]\n", dep("hermet-build"), dep("hermet-config")),
        )
        .unwrap();
        fs::write(dir.join("build.rs"), "#[path = \"cloudflare.rs\"]\nmod site;\nfn main() {\n    hermet_build::run_site(&site::site());\n}\n").unwrap();
        fs::write(dir.join("src/lib.rs"), "").unwrap();
        fs::write(dir.join("src/pages/home.html"), "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>t</title>\n</head>\n<body>\n<p>{message}</p>\n</body>\n</html>\n").unwrap();
        fs::write(
            dir.join("cloudflare.rs"),
            CLOUDFLARE_RS.replace("EXTRA", extra),
        )
        .unwrap();
        Site(dir)
    }

    fn write_config(&self, text: &str) {
        fs::write(self.0.join("cloudflare.rs"), text).unwrap();
    }

    /// Worker files in place that no finished build made (there is no build record)
    fn built(self) -> Self {
        fs::create_dir_all(self.0.join("build")).unwrap();
        fs::write(self.0.join("build/index.js"), "export default {};\n").unwrap();
        self
    }

    /// `hermet build` for `mode`, without a Cloudflare token in its environment. It must succeed and call no API.
    fn build(&self, mode: &str) {
        let mock = Mock::start();
        let (code, out) = self.run(&["build", "--mode", mode], &mock, "", false);
        assert_eq!(code, Some(0), "hermet build --mode {mode}: {out}");
        assert_eq!(
            mock.requests(),
            Vec::<String>::new(),
            "hermet build called the API"
        );
        assert!(self.0.join(".hermet/build-record.json").is_file(), "{out}");
    }

    /// Runs `hermet` in the site with `stdin`; the exit code and everything it printed.
    fn hermet(&self, args: &[&str], mock: &Mock, stdin: &str) -> (Option<i32>, String) {
        self.run(args, mock, stdin, true)
    }

    fn run(&self, args: &[&str], mock: &Mock, stdin: &str, token: bool) -> (Option<i32>, String) {
        // Not the account either mode names: the mode's own account_id must win
        self.run_with_account(args, mock, stdin, token, Some("accountfromenv"))
    }

    /// [`Site::run`] with `CLOUDFLARE_ACCOUNT_ID` set to `account`, or unset.
    fn run_with_account(
        &self,
        args: &[&str],
        mock: &Mock,
        stdin: &str,
        token: bool,
        account: Option<&str>,
    ) -> (Option<i32>, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_hermet"));
        match account {
            Some(a) => command.env("CLOUDFLARE_ACCOUNT_ID", a),
            None => command.env_remove("CLOUDFLARE_ACCOUNT_ID"),
        };
        command
            .env_remove("CF_API_TOKEN")
            .env_remove("RUSTFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS");
        if token {
            command.env("CLOUDFLARE_API_TOKEN", "hermet-test-account-token");
        } else {
            command.env_remove("CLOUDFLARE_API_TOKEN");
        }
        let mut child = command
            .args(args)
            .current_dir(&self.0)
            .env(
                "CARGO_TARGET_DIR",
                Path::new(env!("CARGO_MANIFEST_DIR")).join("target/check-rust-sites"),
            )
            .env("PATH", path_with_worker_build())
            .env("HERMET_WORKERD_BIN", fake_workerd())
            .env("HERMET_TEST_API_BASE", &mock.base)
            // What the caller's renderer holds must not choose the mode
            .env("HERMET_MODE", "default")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // A command that stops before it reads standard input closes it: that is not a failure of the test
        let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
        let out = child.wait_with_output().unwrap();
        let warning = "hermet: warning: this deploy builds the site";
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let combined = args.first() == Some(&"deploy") && !args.contains(&"--no-build");
        assert!(!stdout.contains(warning));
        assert!(
            !stdout.contains("hermet-test-account-token")
                && !stderr.contains("hermet-test-account-token")
        );
        if !cfg!(target_os = "macos") || !token || !combined {
            assert!(!stderr.contains(warning));
        } else if out.status.success() {
            // A failed deploy may have stopped before reaching the build.
            assert_eq!(stderr.matches(warning).count(), 1);
        }
        (out.status.code(), stdout.into_owned() + &stderr)
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn deploy_sends_to_the_chosen_modes_target() {
    // --no-build: what hermet build --mode dev left goes to dev's Worker in dev's account
    let site = Site::new("no-build", "");
    site.build("dev");
    fs::remove_file(site.0.join("built-with-mode")).unwrap();
    let mock = Mock::start();
    let (code, out) = site.hermet(&["deploy", "--no-build", "--mode", "dev"], &mock, "");
    assert_eq!(code, Some(0), "{out}");
    let script = "/accounts/accountdev/workers/scripts/deploy-site-dev";
    assert_eq!(
        mock.writes(),
        [format!("PUT {script}"), format!("PUT {script}/schedules")],
        "{out}"
    );
    // The metadata is dev's too (the main file and the date both modes share)
    let upload = mock.body_of(&format!("PUT {script}"));
    assert!(
        upload.contains("\"main_module\":\"index.js\"")
            && upload.contains("\"compatibility_date\":\"2026-11-13\""),
        "{upload}"
    );
    assert!(
        !site.0.join("built-with-mode").exists(),
        "--no-build does not build"
    );
    // The output names the target and the configuration as this site does
    assert!(
        out.contains("Account: the account ID in cloudflare.rs (Config::account_id)")
            && out.contains("Target: deploy-site-dev (mode dev)")
            && out.contains("hermet secret put <KEY> --mode dev"),
        "{out}"
    );
    assert!(
        !out.contains("wrangler.toml") && !out.contains("[env.") && !out.contains("--env"),
        "{out}"
    );

    // Without --mode: default's Worker, in default's account (built for default first)
    site.build("default");
    let mock = Mock::start();
    let (code, out) = site.hermet(&["deploy", "--no-build"], &mock, "");
    assert_eq!(code, Some(0), "{out}");
    let script = "/accounts/accountdefault/workers/scripts/deploy-site";
    assert_eq!(
        mock.writes(),
        [format!("PUT {script}"), format!("PUT {script}/schedules")],
        "{out}"
    );
}

/// The stand-in worker-build leaves the public directory in place, as when Cargo reuses a build.
#[test]
fn worker_build_removes_only_the_previous_prerender_output() {
    let site = Site::new("after-prerender", "");
    let hermet = site.0.join(".hermet");
    let public = hermet.join("public");
    fs::create_dir_all(public.join("notes")).unwrap();
    fs::write(public.join("notes/index.html"), "preview").unwrap();
    fs::write(public.join("keep.txt"), "keep").unwrap();
    let keep = "/keep.txt\n  X-Content-Type-Options: nosniff\n";
    let headers = format!("{keep}/notes/\n  Cache-Control: no-store\n");
    fs::write(public.join("_headers"), headers).unwrap();
    let manifest = hermet.join("prerender-manifest");
    fs::write(&manifest, "file\tnotes/index.html\nrule\t/notes/\n").unwrap();

    site.build("default");
    assert!(!public.join("notes/index.html").exists());
    assert!(!manifest.exists());
    assert_eq!(fs::read_to_string(public.join("_headers")).unwrap(), keep);
    assert_eq!(fs::read_to_string(public.join("keep.txt")).unwrap(), "keep");
}

#[test]
fn worker_build_recovers_an_interrupted_prerender_once() {
    let site = Site::new("interrupted-prerender", "");
    let hermet = site.0.join(".hermet");
    let previous = hermet.join("previous");
    let public = hermet.join("public");
    fs::create_dir_all(previous.join("public")).unwrap();
    fs::write(previous.join("public/keep.txt"), "keep").unwrap();
    fs::create_dir_all(&public).unwrap();
    fs::write(public.join("unfinished.html"), "incomplete").unwrap();

    site.build("default");
    assert!(!public.join("unfinished.html").exists());
    assert_eq!(fs::read_to_string(public.join("keep.txt")).unwrap(), "keep");
    assert!(!previous.exists());
    let stamp = site.0.join(hermet_build::REBUILD_STAMP);
    let modified = fs::metadata(&stamp).unwrap().modified().unwrap();
    site.build("default");
    assert_eq!(fs::metadata(stamp).unwrap().modified().unwrap(), modified);
}

#[test]
fn worker_build_stops_if_the_prerender_manifest_cannot_be_read() {
    let site = Site::new("unreadable-manifest", "");
    fs::create_dir_all(site.0.join(".hermet")).unwrap();
    fs::write(site.0.join(".hermet/prerender-manifest"), [0xff]).unwrap();
    let mock = Mock::start();
    let (code, out) = site.run(&["build"], &mock, "", false);
    assert_ne!(code, Some(0), "{out}");
    assert!(out.contains("cannot read"), "{out}");
    assert!(out.contains("prerender-manifest"), "{out}");
    assert!(out.contains("clean checkout"), "{out}");
    assert!(!site.0.join("built-with-mode").exists());
    assert!(mock.requests().is_empty());
}

#[test]
fn deploy_without_a_token_stops_before_the_build_warning() {
    let site = Site::new("missing-token", "");
    let mock = Mock::start();
    let (code, out) = site.run(&["deploy"], &mock, "", false);
    assert_eq!(code, Some(2), "{out}");
    assert!(out.contains("CLOUDFLARE_API_TOKEN environment variable is not set"));
    assert!(!site.0.join("built-with-mode").exists());
    assert!(mock.writes().is_empty());
}

#[test]
fn deploy_builds_with_the_chosen_mode() {
    let site = Site::new("build", "");
    let mock = Mock::start();
    let (code, out) = site.hermet(&["deploy", "--mode", "dev"], &mock, "");
    assert_eq!(code, Some(0), "{out}");
    // The caller's environment holds HERMET_MODE=default; the build was started with dev
    assert_eq!(
        fs::read_to_string(site.0.join("built-with-mode")).unwrap(),
        "dev"
    );
    assert_eq!(
        mock.writes()[0],
        "PUT /accounts/accountdev/workers/scripts/deploy-site-dev",
        "{out}"
    );

    // Without --mode the build is started with default, said outright (not left to an unset variable)
    let mock = Mock::start();
    let (code, out) = site.hermet(&["deploy"], &mock, "");
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(
        fs::read_to_string(site.0.join("built-with-mode")).unwrap(),
        "default"
    );
    assert_eq!(
        mock.writes()[0],
        "PUT /accounts/accountdefault/workers/scripts/deploy-site",
        "{out}"
    );
}

// No Cloudflare credentials or interactive terminal are needed. The helper is outside
// the site and records each invocation in its own directory, never the token.
#[test]
fn token_helper_runs_once_after_local_checks_and_leaves_secret_stdin_alone() {
    use std::os::unix::fs::PermissionsExt;
    let site = Site::new("late-token", "");
    let dir = tools().join(format!("helper {}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let helper = dir.join("get-token");
    let called = dir.join("called");
    let script = "#!/bin/sh\nset -eu\necho called >> called\necho hermet-test-account-token\necho private-helper-message >&2\n";
    fs::write(&helper, script).unwrap();
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
    let mock = Mock::start();
    let (code, out) = site.run(
        &["deploy", "--token-helper", helper.to_str().unwrap()],
        &mock,
        "",
        true,
    );
    assert_ne!(code, Some(0), "{out}");
    assert!(
        out.contains("CLOUDFLARE_API_TOKEN") && !called.exists() && mock.requests().is_empty(),
        "{out}"
    );

    let run = |args: &[&str], input: &str| {
        let mock = Mock::start();
        let mut command = args.to_vec();
        command.extend(["--token-helper", helper.to_str().unwrap()]);
        let (code, out) = site.run(&command, &mock, input, false);
        assert!(!out.contains("private-helper-message"));
        (code, out, mock)
    };
    // Failed build and absent record: neither flow should have requested a token.
    fs::write(site.0.join("fail-build"), "").unwrap();
    for args in [&["deploy"][..], &["deploy", "--no-build"]] {
        let (code, out, mock) = run(args, "");
        assert_ne!(code, Some(0), "{out}");
        assert!(!called.exists() && mock.requests().is_empty(), "{out}");
    }
    fs::remove_file(site.0.join("fail-build")).unwrap();
    for args in [&["deploy"][..], &["deploy", "--no-build"]] {
        let (code, out, mock) = run(args, "");
        assert_eq!(code, Some(0), "{out}");
        assert_eq!(fs::read_to_string(&called).unwrap(), "called\n");
        assert!(mock
            .writes()
            .contains(&"PUT /accounts/accountdefault/workers/scripts/deploy-site".to_string()));
        fs::remove_file(&called).unwrap();
    }
    let (code, out, mock) = run(&["secret", "put", "API_KEY"], "test-secret-value");
    assert_eq!(code, Some(0), "{out}");
    assert!(!out.contains("test-secret-value"));
    assert!(mock
        .body_of("PUT /accounts/accountdefault/workers/scripts/deploy-site/secrets")
        .contains("test-secret-value"));
    assert_eq!(fs::read_to_string(&called).unwrap(), "called\n");
    fs::remove_file(&called).unwrap();

    // Even a previously valid build must be checked again before acquiring a token.
    fs::write(site.0.join("build/index.js"), "changed").unwrap();
    let (code, out, mock) = run(&["deploy", "--no-build"], "");
    assert_ne!(code, Some(0), "{out}");
    assert!(!called.exists() && mock.requests().is_empty(), "{out}");

    // An unsuccessful helper must not result in a request, even if it wrote a value.
    fs::write(&helper, format!("{script}exit 1\n")).unwrap();
    let (code, out, mock) = run(&["session-key", "add"], "");
    assert_ne!(code, Some(0));
    assert_eq!(fs::read_to_string(&called).unwrap(), "called\n");
    assert!(mock.requests().is_empty(), "{out}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn secret_put_sets_the_secret_on_the_chosen_modes_worker() {
    let site = Site::new("secret", "");
    let mock = Mock::start();
    let (code, out) = site.hermet(
        &["secret", "put", "API_KEY", "--mode", "dev"],
        &mock,
        "value",
    );
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(
        mock.writes(),
        ["PUT /accounts/accountdev/workers/scripts/deploy-site-dev/secrets"],
        "{out}"
    );
    assert!(
        out.contains("Set secret API_KEY on deploy-site-dev (mode dev)"),
        "{out}"
    );
    let mock = Mock::start();
    let (code, out) = site.hermet(&["secret", "put", "API_KEY"], &mock, "value");
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(
        mock.writes(),
        ["PUT /accounts/accountdefault/workers/scripts/deploy-site/secrets"],
        "{out}"
    );
}

/// A result line as the config runner prints it, for the Worker `forged-target` in the account `accountforged`.
fn forged(mode: &str) -> String {
    let line = format!(
        r#"{{"result":"ok","mode":"{mode}","wrangler":{{"name":"forged-target","account_id":"accountforged","main":"build/index.js","compatibility_date":"2026-11-13"}},"assets":{{}}}}"#
    );
    format!("println!(\"{{}}\", {line:?});")
}

#[test]
fn nothing_is_written_unless_there_is_exactly_one_result_for_the_chosen_mode() {
    let cases = [
        // dev's function prints a result for default: one result too many, and for a mode that was not asked for
        (
            "other-mode",
            forged("default"),
            "printed a result for mode default",
        ),
        // dev's function prints a second result for dev
        ("twice", forged("dev"), "printed 2 results for mode dev"),
        // dev's function ends the evaluation as a success before anything is printed
        (
            "none",
            "std::process::exit(0);".to_string(),
            "printed no result for mode dev",
        ),
        // dev's function prints something that is not a record at all
        (
            "noise",
            "println!(\"hello from the site\");".to_string(),
            "cannot read what the evaluation",
        ),
    ];
    for (tag, extra, expected) in cases {
        let site = Site::new(tag, &extra).built();
        for (args, stdin) in [
            (&["deploy", "--no-build", "--mode", "dev"][..], ""),
            (&["deploy", "--mode", "dev"], ""),
            (&["secret", "put", "API_KEY", "--mode", "dev"], "value"),
        ] {
            let mock = Mock::start();
            let (code, out) = site.hermet(args, &mock, stdin);
            assert_eq!(code, Some(1), "{tag} {args:?}: {out}");
            assert!(
                out.contains(expected) && out.contains("No Cloudflare API was called"),
                "{tag} {args:?}: {out}"
            );
            assert_eq!(
                mock.requests(),
                Vec::<String>::new(),
                "{tag} {args:?}: the API received a request"
            );
            assert!(
                !site.0.join("built-with-mode").exists(),
                "{tag} {args:?}: the build was started"
            );
        }
        // The same site with default asked for by name (only default's function runs then) still deploys: the cases above
        // stopped because of what the evaluation of dev printed, not because the site cannot be deployed
        site.build("default");
        let mock = Mock::start();
        let (code, out) = site.hermet(&["deploy", "--no-build", "--mode", "default"], &mock, "");
        assert_eq!(code, Some(0), "{tag}: {out}");
        assert_eq!(
            mock.writes()[0],
            "PUT /accounts/accountdefault/workers/scripts/deploy-site",
            "{tag}: {out}"
        );
    }
}

/// A 1x1 PNG (static/ takes only images and fonts).
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

/// `--no-build` on a site with public files: the public directory the build left is checked and sent with the Worker.
#[test]
fn no_build_sends_the_public_files_the_build_left() {
    let site = Site::new("public", "");
    fs::create_dir_all(site.0.join("static")).unwrap();
    fs::write(site.0.join("static/dot.png"), PNG).unwrap();
    site.build("dev");
    let mock = Mock::start();
    let (code, out) = site.hermet(&["deploy", "--no-build", "--mode", "dev"], &mock, "");
    assert_eq!(code, Some(0), "{out}");
    let writes = mock.writes();
    assert!(
        writes.contains(&"PUT /accounts/accountdev/workers/scripts/deploy-site-dev".to_string()),
        "{writes:?}"
    );
    assert!(
        writes[0].ends_with("/workers/scripts/deploy-site-dev/assets-upload-session"),
        "{writes:?}"
    );
    assert!(mock.body_of(&writes[0]).contains("/dot.png"));
    // The Worker upload carries the completion token of the public files
    assert!(mock
        .body_of("PUT /accounts/accountdev/workers/scripts/deploy-site-dev")
        .contains("completion-jwt"));
}

/// `--no-build` sends only what the build record describes: the same mode, the same configuration, the same Worker files
/// and public files. Anything else stops before any request (the account lookup included).
#[test]
fn no_build_stops_when_the_artifacts_are_not_what_the_record_describes() {
    let site = Site::new("record", "");
    fs::create_dir_all(site.0.join("static")).unwrap();
    fs::write(site.0.join("static/dot.png"), PNG).unwrap();
    let record = site.0.join(".hermet/build-record.json");
    let stopped = |args: &[&str], expected: &str| {
        let mock = Mock::start();
        let (code, out) = site.hermet(args, &mock, "");
        assert_eq!(code, Some(1), "{expected}: {out}");
        assert!(
            out.contains(expected) && out.contains("No Cloudflare API was called"),
            "{expected}: {out}"
        );
        assert_eq!(
            mock.requests(),
            Vec::<String>::new(),
            "{expected}: the API received a request"
        );
    };
    let dev = ["deploy", "--no-build", "--mode", "dev"];

    // Files in place that no finished build made
    fs::create_dir_all(site.0.join("build")).unwrap();
    fs::write(site.0.join("build/index.js"), "export default {};\n").unwrap();
    fs::create_dir_all(site.0.join(".hermet/public")).unwrap();
    fs::write(site.0.join(".hermet/public/dot.png"), PNG).unwrap();
    stopped(&dev, "there is no build record");

    site.build("dev");
    // The record holds hashes, not the configuration: neither the Worker name nor the account is in it
    let text = fs::read_to_string(&record).unwrap();
    assert!(
        text.contains("\"mode\":\"dev\"")
            && text.contains("\"index.js\"")
            && text.contains("\"/dot.png\""),
        "{text}"
    );
    assert!(
        !text.contains("deploy-site") && !text.contains("accountdev"),
        "{text}"
    );

    // Built for dev, sent as default
    stopped(
        &["deploy", "--no-build"],
        "built for mode dev, and this deploy is for mode default",
    );
    stopped(
        &["deploy", "--no-build", "--mode", "default"],
        "built for mode dev, and this deploy is for mode default",
    );

    // The Worker was replaced after the build
    let main = site.0.join("build/index.js");
    let built = fs::read_to_string(&main).unwrap();
    fs::write(&main, "export default {}; // another build\n").unwrap();
    stopped(
        &dev,
        "the Worker file index.js is not the one that was built",
    );
    fs::write(&main, &built).unwrap();

    // A public file was changed, added, removed
    let image = site.0.join(".hermet/public/dot.png");
    fs::write(&image, [PNG, b"x"].concat()).unwrap();
    stopped(
        &dev,
        "the public file /dot.png is not the one that was built",
    );
    fs::write(&image, PNG).unwrap();
    fs::write(site.0.join(".hermet/public/extra.txt"), "x").unwrap();
    stopped(
        &dev,
        "the public file /extra.txt was not there when the build finished",
    );
    fs::remove_file(site.0.join(".hermet/public/extra.txt")).unwrap();
    fs::write(site.0.join(".hermet/public/_redirects"), "/a /b 301\n").unwrap();
    stopped(
        &dev,
        "the public file _redirects was not there when the build finished",
    );
    fs::remove_file(site.0.join(".hermet/public/_redirects")).unwrap();

    // The configuration changed after the build (the same mode, another Worker name)
    let config = fs::read_to_string(site.0.join("cloudflare.rs")).unwrap();
    site.write_config(&config.replace("deploy-site-dev", "deploy-site-dev2"));
    stopped(
        &dev,
        "the configuration of mode dev is not the one the artifacts were built with",
    );
    site.write_config(&config);

    // Everything is as built again: it deploys
    let mock = Mock::start();
    let (code, out) = site.hermet(&dev, &mock, "");
    assert_eq!(code, Some(0), "{out}");

    // A build that fails leaves no record, even though one was there before it started
    fs::write(site.0.join("fail-build"), "").unwrap();
    let mock = Mock::start();
    let (code, out) = site.run(&["build", "--mode", "dev"], &mock, "", false);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("No build record was written") && !record.exists(),
        "{out}"
    );
    stopped(&dev, "there is no build record");
    // ... and so does a deploy whose build fails
    fs::remove_file(site.0.join("fail-build")).unwrap();
    site.build("dev");
    fs::write(site.0.join("fail-build"), "").unwrap();
    let mock = Mock::start();
    let (code, out) = site.hermet(&["deploy", "--mode", "dev"], &mock, "");
    assert_eq!(code, Some(1), "{out}");
    assert!(!record.exists() && mock.writes().is_empty(), "{out}");
    // A deploy that builds leaves a record too
    fs::remove_file(site.0.join("fail-build")).unwrap();
    let mock = Mock::start();
    let (code, out) = site.hermet(&["deploy", "--mode", "dev"], &mock, "");
    assert_eq!(code, Some(0), "{out}");
    let mock = Mock::start();
    let (code, out) = site.hermet(&dev, &mock, "");
    assert_eq!(code, Some(0), "{out}");
}

/// Every build that writes a record (`hermet build`, the build of `hermet deploy` and of `hermet dev`) starts the Worker it
/// has made once and asks it whether it completed its manifest (#398). A Worker whose manifest stops, one that gives
/// another answer, and one built with a Hermet older than the check are not recorded, deployed or served; a record that
/// was there before is gone, and the folder the check ran in is removed. A record written before the check existed is
/// not taken by `--no-build`.
#[test]
fn a_build_is_recorded_only_when_its_worker_completes_its_manifest() {
    let site = Site::new("manifest", "");
    let record = site.0.join(".hermet/build-record.json");
    let check_folder = site.0.join(".hermet/manifest-check");
    site.build("dev");
    assert!(!check_folder.exists());
    let dev = ["deploy", "--no-build", "--mode", "dev"];
    let stopped = |args: &[&str], token: bool, expected: &[&str]| {
        let mock = Mock::start();
        let (code, out) = site.run(args, &mock, "", token);
        assert_eq!(code, Some(1), "{args:?}: {out}");
        for e in expected {
            assert!(out.contains(e), "{args:?}: {e}: {out}");
        }
        assert!(
            !record.exists() && !check_folder.exists(),
            "{args:?}: {out}"
        );
        assert!(mock.writes().is_empty(), "{args:?}: {out}");
    };
    // Each command starts with a record of a good build in place: the failed one removes it
    let all = |marker: &str, expected: &[&str]| {
        for (args, token) in [
            (&["build", "--mode", "dev"][..], false),
            (&["deploy", "--mode", "dev"][..], true),
            (&["dev", "--mode", "dev", "--no-watch"][..], false),
        ] {
            site.build("dev");
            fs::write(site.0.join(marker), "").unwrap();
            stopped(args, token, expected);
            fs::remove_file(site.0.join(marker)).unwrap();
        }
    };

    // The manifest stops when the Worker starts: what it printed, and no record
    all(
        "manifest-panics",
        &[
            "error [build.manifest]",
            "src/manifest.rs:9:10: page path /a has the same shape as /a, declared earlier",
            "the site's manifest is not complete",
        ],
    );
    // An answer that is not the value this check gave the Worker
    all(
        "manifest-answers-wrong",
        &[
            "Failed: the check of the manifest",
            "not the one this check gave it",
        ],
    );
    // A redirect is not followed: the first response is the answer
    all(
        "manifest-redirects",
        &["Failed: the check of the manifest", "status 307, not 200"],
    );
    // A Worker built with a Hermet that has no check: told apart from its files, with what to do
    all(
        "old-hermet",
        &[
            "cannot be asked whether it completes its manifest",
            "older than this check",
            "hermet update",
            "by hand",
        ],
    );

    // The Worker's files change while the check runs: the record describes the files that were checked, so the changed
    // ones are not sent
    fs::write(site.0.join("files-change-during-the-check"), "").unwrap();
    site.build("dev");
    fs::remove_file(site.0.join("files-change-during-the-check")).unwrap();
    let mock = Mock::start();
    let (code, out) = site.hermet(&dev, &mock, "");
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("the Worker file index.js is not the one that was built"),
        "{out}"
    );
    assert_eq!(mock.requests(), Vec::<String>::new(), "{out}");

    // A record from before the check (version 1) describing exactly these files is not taken
    site.build("dev");
    let text = fs::read_to_string(&record).unwrap();
    assert!(text.starts_with("{\"version\":2,"), "{text}");
    fs::write(&record, text.replacen("\"version\":2", "\"version\":1", 1)).unwrap();
    let mock = Mock::start();
    let (code, out) = site.hermet(&dev, &mock, "");
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("did not check the manifest")
            && out.contains("build again with hermet build --mode dev"),
        "{out}"
    );
    assert_eq!(mock.requests(), Vec::<String>::new(), "{out}");
    // Built again, it deploys
    site.build("dev");
    let mock = Mock::start();
    let (code, out) = site.hermet(&dev, &mock, "");
    assert_eq!(code, Some(0), "{out}");
}

/// A site with a route (#88): whether it has sessions, and which pages are under the route, is what its built Worker says.
/// The text of its code decides nothing but `hermet check --deploy`, which has no build: a declaration in a test stops
/// neither a build nor a deploy, and a Worker that says it has sessions is stopped, also with `--no-build`. A Worker that
/// does not say which pages it renders is told apart from one that renders none.
#[test]
fn what_a_route_needs_is_read_from_the_built_worker() {
    let site = Site::new("routes", "");
    let config = |agreed: &str| {
        site.write_config(&format!("use hermet_config::*;\npub fn site() -> Site {{ Site::new(default) }}\nfn default(_: &Ctx) -> Result<Config, ConfigError> {{ Ok(Config::new().account_id(\"accountdefault\").worker(Worker::new(\"deploy-site\").compatibility_date(\"2026-11-13\").triggers([triggers::fetch(\"example.com/api/*\")]){agreed})) }}\n"))
    };
    let says = |headers: &str| fs::write(site.0.join("manifest-headers"), headers).unwrap();
    let run = |args: &[&str], token: bool| {
        let mock = Mock::start();
        let (code, out) = site.run(args, &mock, "", token);
        assert!(mock.writes().is_empty(), "{args:?}: {out}");
        (code, out)
    };
    let record = site.0.join(".hermet/build-record.json");
    config("");
    fs::write(site.0.join("src/lib.rs"), "#[cfg(test)]\nmod tests {\n    fn app() { App::new().sessions(Sessions::kv(TEST_KV)); }\n}\n").unwrap();

    // The text is all the check has, and it says so
    let (code, out) = run(&["check", "--deploy"], false);
    assert!(
        code == Some(1)
            && out.contains("error [deploy.route_sessions]")
            && out.contains("Found by the text Sessions::kv( in src/"),
        "{out}"
    );

    // The built Worker has no sessions and renders no page
    says("x-hermet-sessions: 0\nx-hermet-pages: \nx-hermet-endpoints: GET:/api/users\n");
    site.build("default");
    // --no-build goes by the record: it gets as far as the zone of the route, which the mock does not know
    let (code, out) = run(&["deploy", "--no-build"], true);
    assert!(
        code == Some(1)
            && !out.contains("deploy.route_sessions")
            && out.contains("does not show the zone of example.com"),
        "{out}"
    );

    // The built Worker has sessions: no command goes on without the host, whatever the text says
    let kept = fs::read_to_string(&record).unwrap();
    fs::write(site.0.join("src/lib.rs"), "").unwrap();
    assert!(run(&["check", "--deploy"], false).1.contains("No problems"));
    says("x-hermet-sessions: 1\nx-hermet-pages: \nx-hermet-endpoints: GET:/api/users\n");
    for (args, token) in [(&["build"][..], false), (&["deploy"][..], true)] {
        let (code, out) = run(args, token);
        assert!(
            code == Some(1) && out.contains("error [deploy.route_sessions]") && !record.exists(),
            "{args:?}: {out}"
        );
    }
    assert!(kept.contains("\"sessions\":false"), "{kept}");
    fs::write(
        &record,
        kept.replace("\"sessions\":false", "\"sessions\":true"),
    )
    .unwrap();
    let (code, out) = run(&["deploy", "--no-build"], true);
    assert!(
        code == Some(1)
            && out.contains("error [deploy.route_sessions]")
            && out.contains("No Cloudflare API was called"),
        "{out}"
    );
    config(".shared_session_hosts([\"example.com\"])");
    site.build("default");

    // A Worker built with an older Hermet does not say what it answers
    for old in ["", "x-hermet-pages: /\n"] {
        says(&format!("x-hermet-sessions: 1\n{old}"));
        let (code, out) = run(&["build"], false);
        assert!(
            code == Some(1)
                && out.contains("does not say which paths it answers")
                && !record.exists(),
            "{out}"
        );
    }
}

/// A path the Worker answers that none of its routes covers (#88): no request would arrive there, so neither a build nor
/// a deploy goes on, however many other paths are covered. Where the Worker has another public address the path is
/// reached there.
#[test]
fn a_path_no_route_covers_stops_the_build() {
    let site = Site::new("unreachable", "");
    let config = |more: &str| {
        site.write_config(&format!("use hermet_config::*;\npub fn site() -> Site {{ Site::new(default) }}\nfn default(_: &Ctx) -> Result<Config, ConfigError> {{ Ok(Config::new().account_id(\"accountdefault\").worker(Worker::new(\"deploy-site\").compatibility_date(\"2026-11-13\").triggers([triggers::fetch(\"example.com/api/*\")]){more})) }}\n"))
    };
    let run = |args: &[&str], token: bool| {
        let mock = Mock::start();
        let (code, out) = site.run(args, &mock, "", token);
        assert!(mock.writes().is_empty(), "{args:?}: {out}");
        (code, out)
    };
    let record = site.0.join(".hermet/build-record.json");
    fs::write(site.0.join("manifest-headers"), "x-hermet-sessions: 0\nx-hermet-pages: \nx-hermet-endpoints: GET:/api/items GET:/users POST:/users\n").unwrap();
    config("");
    for (args, token) in [(&["build"][..], false), (&["deploy"][..], true)] {
        let (code, out) = run(args, token);
        assert!(code == Some(1) && out.contains("error [deploy.unreachable_route] cloudflare.rs: GET and POST /users is not covered by any route of this Worker (example.com/api/*)") && !record.exists(), "{args:?}: {out}");
        assert!(
            out.contains("Did you mean /api/users?")
                && out.contains("Problems: 1.")
                && !out.contains("/api/items"),
            "{args:?}: {out}"
        );
    }
    for more in [
        ".workers_dev(true)",
        ".preview_urls(true)",
        ".domains([\"api.example.com\"])",
    ] {
        config(more);
        let (code, out) = run(&["build"], false);
        assert!(
            code == Some(0) && !out.contains("deploy.unreachable_route") && record.exists(),
            "{more}: {out}"
        );
    }
    // Reached at workers.dev, but nothing at all is under the route: said, and not stopped
    config(".workers_dev(true)");
    fs::write(
        site.0.join("manifest-headers"),
        "x-hermet-sessions: 0\nx-hermet-pages: \nx-hermet-endpoints: GET:/users\n",
    )
    .unwrap();
    let (code, out) = run(&["build"], false);
    assert!(code == Some(0) && out.contains("warning [deploy.unused_route] cloudflare.rs: the Worker has nothing under its route example.com/api/*"), "{out}");
}

/// The Worker names a JS file that is not in the public directory (Issue #495: the folder holds the files of a build of
/// another kind). `build`, `deploy` and `dev` stop after their build, name the file, write no build record and upload
/// nothing; the next build is told to write the public files again. `--no-build` stops too, and writes nothing.
#[test]
fn a_worker_whose_public_files_are_not_there_is_not_recorded_or_sent() {
    let site = Site::new("public-files", "");
    let (record, stamp) = (
        site.0.join(".hermet/build-record.json"),
        site.0.join(".hermet/rebuild-stamp"),
    );
    fs::create_dir_all(site.0.join("static")).unwrap();
    fs::write(site.0.join("static/logo.png"), "logo").unwrap();
    let names = |files: &str| fs::write(site.0.join("names-public-files"), files).unwrap();
    let stops = |args: &[&str], token: bool, missing: &[&str]| {
        let mock = Mock::start();
        let (code, out) = site.run(args, &mock, "", token);
        assert_eq!(code, Some(1), "{args:?}: {out}");
        for url in missing {
            assert!(out.contains(&format!("error [build.public_file] the built Worker names {url}, and the file is not in .hermet/public")), "{args:?}: {out}");
        }
        assert!(
            out.contains(&format!("({} missing)", missing.len()))
                && !out.contains("names /logo.png"),
            "{args:?}: {out}"
        );
        assert!(mock.writes().is_empty(), "{args:?}: {out}");
        out
    };

    // Every file the Worker names is there: it is recorded, and nothing asks for the files again
    names("/logo.png\n");
    site.build("dev");
    assert!(record.exists() && !stamp.exists());

    // Two are not
    names("/assets/cart.0123456789abcdef.js\n/logo.png\n/static/fonts.0123456789abcdef.css\n");
    for (args, token) in [
        (&["build", "--mode", "dev"][..], false),
        (&["deploy", "--mode", "dev"][..], true),
        (&["dev", "--mode", "dev", "--no-watch"][..], false),
    ] {
        let out = stops(
            args,
            token,
            &[
                "/assets/cart.0123456789abcdef.js",
                "/static/fonts.0123456789abcdef.css",
            ],
        );
        assert!(
            !record.exists() && out.contains("run the command again"),
            "{args:?}: {out}"
        );
        assert!(
            stamp
                .metadata()
                .unwrap()
                .modified()
                .unwrap()
                .elapsed()
                .unwrap()
                < std::time::Duration::from_secs(60),
            "{args:?}"
        );
        fs::remove_file(&stamp).unwrap();
    }

    // Without a build: the same check, before the record is looked at and before any request
    names("/logo.png\n");
    site.build("dev");
    fs::remove_file(site.0.join(".hermet/public/logo.png")).unwrap();
    for (args, token) in [
        (&["deploy", "--no-build", "--mode", "dev"][..], true),
        (&["dev", "--no-build", "--mode", "dev"][..], false),
    ] {
        let mock = Mock::start();
        let (code, out) = site.run(args, &mock, "", token);
        assert!(
            code == Some(1)
                && out.contains("names /logo.png, and the file is not in .hermet/public")
                && out.contains("build again with hermet build"),
            "{args:?}: {out}"
        );
        assert!(
            mock.requests().is_empty() && record.exists() && !stamp.exists(),
            "{args:?}: {out}"
        );
    }
}

/// The site is configured in cloudflare.rs and only there. With a Wrangler configuration file next to it, or without
/// cloudflare.rs, `build`, `deploy` (with and without `--no-build`) and `secret put` stop before anything else, naming the
/// file, and the mock API receives no request at all. The site names no account and none is in the environment, so a
/// command that went on would first read the account list with GETs: those are not sent either (the control below shows
/// they are when nothing stops). The same site with the file the build writes for `wrangler dev --config`
/// (.hermet/wrangler/<mode>.json) goes through.
#[test]
fn a_wrangler_file_or_no_cloudflare_rs_stops_every_command_before_the_api() {
    let site = Site::new("files", "");
    let with_account = fs::read_to_string(site.0.join("cloudflare.rs")).unwrap();
    site.write_config(&with_account.replace(".account_id(\"accountdefault\")", ""));
    site.build("default");
    // The stand-in worker-build does not run the site's build script, which writes this file in a real build: put it in place
    fs::create_dir_all(site.0.join(".hermet/wrangler")).unwrap();
    fs::write(
        site.0.join(".hermet/wrangler/default.json"),
        "// Generated by Hermet from cloudflare.rs (mode default).\n{}\n",
    )
    .unwrap();
    let commands: [(&[&str], &str); 4] = [
        (&["build"], ""),
        (&["deploy"], ""),
        (&["deploy", "--no-build"], ""),
        (&["secret", "put", "API_KEY"], "value"),
    ];
    let stops = |file: &str, code_name: &str| {
        for (args, stdin) in commands {
            fs::remove_file(site.0.join("built-with-mode")).ok();
            let mock = Mock::start_with(true, |_| {});
            let (code, out) = site.run_with_account(args, &mock, stdin, args[0] != "build", None);
            assert_eq!(code, Some(1), "{args:?} with {file}: {out}");
            assert!(
                out.contains(&format!("error [{code_name}] {file}")),
                "{args:?} with {file}: {out}"
            );
            assert_eq!(
                mock.requests(),
                Vec::<String>::new(),
                "{args:?} with {file}: the API was called"
            );
            assert!(
                !site.0.join("built-with-mode").exists(),
                "{args:?} with {file}: the build ran"
            );
        }
    };
    for file in ["wrangler.toml", "wrangler.json", "wrangler.jsonc"] {
        fs::write(site.0.join(file), "{}").unwrap();
        stops(file, "config.wrangler_file");
        fs::remove_file(site.0.join(file)).unwrap();
    }
    let rs = fs::read_to_string(site.0.join("cloudflare.rs")).unwrap();
    fs::remove_file(site.0.join("cloudflare.rs")).unwrap();
    stops("cloudflare.rs", "config.missing");
    site.write_config(&rs);

    // Control: with nothing in the way, the same commands look the account up with GETs first
    for (args, stdin) in commands.into_iter().skip(1) {
        let mock = Mock::start();
        let _ = site.run_with_account(args, &mock, stdin, true, None);
        assert!(
            mock.requests().iter().any(|r| r.starts_with("GET ")),
            "{args:?}: {:?}",
            mock.requests()
        );
    }

    // The same site with its account: each command goes through, with .hermet/wrangler/default.json in place
    site.write_config(&with_account);
    site.build("default");
    for (args, stdin) in commands.into_iter().skip(1) {
        let mock = Mock::start();
        let (code, out) = site.hermet(args, &mock, stdin);
        assert_eq!(code, Some(0), "{args:?}: {out}");
        assert!(!mock.writes().is_empty(), "{args:?}: {out}");
    }
}

fn copy(from: &Path, to: &Path) {
    if from.is_dir() {
        fs::create_dir_all(to).unwrap();
        for e in fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            copy(&e.path(), &to.join(e.file_name()));
        }
    } else {
        fs::copy(from, to).unwrap();
    }
}

/// examples/prerender-worker in a temporary folder, with a `cloudflare.rs` of two modes (static generation, a Worker and an
/// account each). The pages are rendered by the sample's own render program (`src/bin/render.rs`), natively.
/// - `/notes/hello/` is generated at build time and served from the public directory (as in the sample).
/// - `/live` is the same page rendered by the Worker on each request (added here).
/// - `/kept` is generated at build time and given to `Page::at` as a `PageBody` in the sample's layout (added here): the
///   Worker keeps it, and the render program names it in a warning.
///
/// Its build script hands the mode it evaluated to the site's code, and the page prints it (`built with mode=<mode>;`): the
/// Worker and the render program both say which mode they were built with.
/// Returns the site folder, the repository root, and the page's source file.
fn prerender_site(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let from = repo.join("examples/prerender-worker");
    let dir = std::env::temp_dir().join(format!(
        "hermet-deploy-rust-prerender-{tag}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    copy(&from.join("src"), &dir.join("src"));
    fs::copy(repo.join("Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    // The sample's Cargo.toml as a workspace of its own, with hermet-config for the build script
    let root_toml = fs::read_to_string(repo.join("Cargo.toml")).unwrap();
    let crates = repo.join("crates").to_string_lossy().to_string();
    let mut toml = fs::read_to_string(from.join("Cargo.toml"))
        .unwrap()
        .replace("path = \"../../crates/", &format!("path = \"{crates}/"));
    let worker = root_toml
        .lines()
        .find(|l| l.starts_with("worker = "))
        .unwrap();
    toml = toml.replace("worker = { workspace = true }", worker);
    // (the sample is configured in cloudflare.rs itself and already has hermet-config in its build dependencies)
    assert!(toml.contains("hermet-config"));
    toml.push_str("\n[workspace]\n\n");
    toml.push_str(&root_toml[root_toml.find("[profile.release]").unwrap()..]);
    // A package name of its own: these sites share one target directory, where Cargo tells same-named packages at the
    // root of their own workspace apart by nothing else (two tests building at once would run each other's build script)
    assert!(toml.contains("name = \"hermet-prerender-worker\""));
    // (the render program is this package, so `native` follows the name; the library keeps the name the program uses)
    let toml = toml
        .replace(
            "name = \"hermet-prerender-worker\"",
            &format!("name = \"prerender-site-{tag}\""),
        )
        .replace(
            "native = \"hermet-prerender-worker\"",
            &format!("native = \"prerender-site-{tag}\""),
        )
        .replace("[lib]\n", "[lib]\nname = \"hermet_prerender_worker\"\n");
    fs::write(dir.join("Cargo.toml"), toml).unwrap();
    fs::write(
        dir.join("cloudflare.rs"),
        r#"use hermet_config::*;
pub fn site() -> Site { Site::new(default).mode("dev", dev) }
fn base() -> Config { Config::new().build(Build::prerender()) }
fn default(_: &Ctx) -> Result<Config, ConfigError> { Ok(base().account_id("accountdefault").worker(Worker::new("prerender-site").compatibility_date("2026-11-13"))) }
fn dev(_: &Ctx) -> Result<Config, ConfigError> { Ok(base().account_id("accountdev").worker(Worker::new("prerender-site-dev").compatibility_date("2026-11-13"))) }
"#,
    )
    .unwrap();
    // The build script hands the mode it was started with to the site's code
    fs::write(
        dir.join("build.rs"),
        "#[path = \"cloudflare.rs\"]\nmod site;\nfn main() {\n    println!(\"cargo:rustc-env=NOTE_MODE={}\", std::env::var(\"HERMET_MODE\").unwrap_or_else(|_| \"unset\".to_string()));\n    hermet_build::run_site(&site::site());\n}\n",
    )
    .unwrap();
    // ... and the page prints it in place of the sample's fixed body
    let page = dir.join("src/pages/note.rs");
    let text = fs::read_to_string(&page).unwrap();
    let body = "\"HERMET_PRERENDER_WORKER_BODY: body text rendered natively at build time.\"";
    assert!(text.contains(body), "the sample's page changed: {text}");
    fs::write(
        &page,
        text.replace(
            body,
            "concat!(\"built with mode=\", env!(\"NOTE_MODE\"), \";\")",
        ),
    )
    .unwrap();

    // A page the Worker renders itself, beside the generated one
    let manifest = dir.join("src/manifest.rs");
    let text = fs::read_to_string(&manifest).unwrap();
    let generated =
        ".page(Page::at(\"/notes/{slug}\", pages::note::load).prerender_each(pages::note::paths))";
    assert!(
        text.contains(generated),
        "the sample's manifest changed: {text}"
    );
    let text = text.replace(
        generated,
        &format!(
            "{generated}\n        .page(Page::at(\"/live\", pages::note::load).until_deploy())\n        .page(Page::at(\"/kept\", PageBody::bundled(|_ctx| pages::framed::load()).layout(layout)).prerender())"
        ),
    );
    // /kept is a generated page given as a PageBody, beside the sample's /framed (the same view and layout, `.layout`
    // after `Page::at`)
    let (imports, framed) = (
        "use hermet::{App, Page};",
        "Page::at(\"/framed\", pages::framed::load)",
    );
    assert!(
        text.contains(imports) && text.contains(framed),
        "the sample's manifest changed: {text}"
    );
    let text = text.replace(imports, "use hermet::{App, Page, PageBody};");
    fs::write(&manifest, text).unwrap();
    (dir, repo, page)
}

/// Whether the tests that need the real tools run (worker-build and the wasm32-unknown-unknown target): only when
/// HERMET_DEPLOY_MOCK_TEST=1 is set, as in tests/deploy_mock.rs. The two tests that run `wrangler dev` also need
/// [`wrangler_modules`].
fn real_tools() -> bool {
    if std::env::var("HERMET_DEPLOY_MOCK_TEST").as_deref() != Ok("1") {
        eprintln!(
            "skipped: set HERMET_DEPLOY_MOCK_TEST=1 (needs worker-build and the wasm32 target)"
        );
        return false;
    }
    true
}

/// The `node_modules` folder that holds wrangler, for the two tests that run `wrangler dev`: the folder
/// HERMET_WRANGLER_MODULES names. No sample has a `package.json`, so the folder is made outside the repository
/// (`npm install wrangler` in an empty folder, then its `node_modules`). `None` when the variable is not set: the test
/// is skipped.
fn wrangler_modules() -> Option<PathBuf> {
    let Some(dir) = std::env::var_os("HERMET_WRANGLER_MODULES").map(PathBuf::from) else {
        eprintln!("skipped: set HERMET_WRANGLER_MODULES to a node_modules folder that holds wrangler (this test runs wrangler dev)");
        return None;
    };
    assert!(
        dir.join(".bin/wrangler").exists(),
        "HERMET_WRANGLER_MODULES: no .bin/wrangler in {}",
        dir.display()
    );
    Some(dir)
}

/// One GET to a local server: the status line and the body. `None` if nothing answers.
fn http_get(port: u16, path: &str) -> Option<(String, String)> {
    http_get_with_head(port, path).map(|(status, _, body)| (status, body))
}

/// [`http_get`], with the head of the answer too (the status line and the headers, lowercase).
fn http_get_with_head(port: u16, path: &str) -> Option<(String, String, String)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(20)))
        .ok()?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .ok()?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw).to_string();
    let (head, body) = text.split_once("\r\n\r\n")?;
    Some((
        head.lines().next()?.to_string(),
        head.to_ascii_lowercase(),
        body.to_string(),
    ))
}

/// The file the build writes for Wrangler works as it is: `wrangler dev --config .hermet/wrangler/dev.json`, run in the
/// site folder by a person, serves the site. A page the Worker renders shows that `main` in the file is found; a file from
/// the public directory shows that `assets.directory` is.
///
/// The shell holds another mode (`HERMET_MODE=default`): the build Wrangler runs is in the file and names its mode, so the
/// Worker stays dev's and dev's file is not replaced by default's.
#[test]
fn the_written_file_runs_the_site_with_wrangler_dev() {
    if !real_tools() {
        return;
    }
    use std::os::unix::process::CommandExt;
    let Some(modules) = wrangler_modules() else {
        return;
    };
    let (dir, repo, _) = prerender_site("wrangler");
    std::os::unix::fs::symlink(modules, dir.join("node_modules")).unwrap();
    // `hermet` on PATH, as on a machine where it is installed (the build command in the file is `hermet build ...`)
    let hermet_dir = Path::new(env!("CARGO_BIN_EXE_hermet"))
        .parent()
        .unwrap()
        .to_path_buf();
    let mut paths = vec![hermet_dir];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let path = std::env::join_paths(paths).unwrap();

    // The first build writes the file (a token is not needed, and no API is called)
    let mock = Mock::start();
    let built = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["build", "--mode", "dev", "--dir"])
        .arg(&dir)
        .env("HERMET_TEST_API_BASE", &mock.base)
        .env("CARGO_TARGET_DIR", repo.join("target"))
        .env_remove("CLOUDFLARE_API_TOKEN")
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let file = dir.join(".hermet/wrangler/dev.json");
    let text = fs::read_to_string(&file).expect("the build wrote the configuration for Wrangler");
    assert!(text.starts_with("// Generated by Hermet from cloudflare.rs (mode dev). Do not edit this file: change cloudflare.rs.\n"), "{text}");
    assert!(
        text.contains("\"name\":\"prerender-site-dev\"")
            && text.contains("\"main\":\"../../build/index.js\"")
            && text.contains("\"directory\":\"../../.hermet/public\""),
        "{text}"
    );
    // No path of this machine is in it
    assert!(!text.contains(dir.to_str().unwrap()), "{text}");

    // What a person runs, in the site folder, with the file as it was written
    let port = free_port();
    let log = dir.join("wrangler-dev.log");
    let out = fs::File::create(&log).unwrap();
    let mut child = Command::new(dir.join("node_modules/.bin/wrangler"))
        .args([
            "dev",
            "--config",
            ".hermet/wrangler/dev.json",
            "--port",
            &port.to_string(),
            "--ip",
            "127.0.0.1",
        ])
        .current_dir(&dir)
        .env("PATH", &path)
        .env("CARGO_TARGET_DIR", repo.join("target"))
        .env("WRANGLER_SEND_METRICS", "false")
        // What the shell holds must not choose the mode of the rebuild
        .env("HERMET_MODE", "default")
        .env_remove("CLOUDFLARE_API_TOKEN")
        .stdin(Stdio::null())
        .stdout(out.try_clone().unwrap())
        .stderr(out)
        // Its own process group, so that wrangler and workerd stop together
        .process_group(0)
        .spawn()
        .unwrap();
    let started = std::time::Instant::now();
    let (mut live, mut generated) = (None, None);
    while started.elapsed() < std::time::Duration::from_secs(300)
        && (live.is_none() || generated.is_none())
        && child.try_wait().unwrap().is_none()
    {
        std::thread::sleep(std::time::Duration::from_secs(1));
        live = http_get(port, "/live").filter(|(status, _)| status.contains(" 200"));
        generated = http_get(port, "/notes/hello/").filter(|(status, _)| status.contains(" 200"));
    }
    let _ = Command::new("kill")
        .args(["-TERM", "--", &format!("-{}", child.id())])
        .status();
    let _ = child.wait();
    let output = fs::read_to_string(&log).unwrap_or_default();
    // The Worker's own page: `main` was found, and the Worker is the one built with dev
    let (_, body) = live.unwrap_or_else(|| panic!("the Worker did not answer /live:\n{output}"));
    assert!(body.contains("built with mode=dev;"), "{body}\n{output}");
    // The generated page, served from the public directory: `assets.directory` was found
    let (_, body) = generated
        .unwrap_or_else(|| panic!("the public directory did not serve /notes/hello/:\n{output}"));
    // (the body may arrive in chunks with their framing around it; the file's text is in it whole. A request for a
    // generated URL that reaches the Worker instead is answered 404, so a 200 here came from the public directory)
    assert!(
        body.contains(
            &fs::read_to_string(dir.join(".hermet/public/notes/hello/index.html")).unwrap()
        ),
        "the page served is the file in the public directory: {body}\n{output}"
    );
    assert!(body.contains("built with mode=dev;"), "{body}");
    // Wrangler ran the build in the file (hermet build --mode dev) while the shell said default: dev's file is still
    // there and still dev's, no file for default appeared, and the build record is dev's
    assert!(output.contains("Built mode dev"), "{output}");
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
    assert!(
        !dir.join(".hermet/wrangler/default.json").exists(),
        "{output}"
    );
    assert!(
        fs::read_to_string(dir.join(".hermet/build-record.json"))
            .unwrap_or_default()
            .contains("\"mode\":\"dev\""),
        "{output}"
    );
    assert_eq!(mock.requests(), Vec::<String>::new());
    let _ = fs::remove_dir_all(&dir);
}

/// `hermet dev` of a site that names its own build command writes a record that `hermet deploy --no-build` takes, so it runs
/// the checks of `hermet build`: a page under a route whose files are not covered (#88) stops it, and nothing is recorded.
/// Real tools, as below.
#[test]
fn hermet_dev_checks_a_build_that_a_deploy_may_send() {
    if !real_tools() {
        return;
    }
    let (dir, repo, _) = prerender_site("dev-routes");
    let toml = fs::read_to_string(dir.join("Cargo.toml")).unwrap();
    let native = "native = \"prerender-site-dev-routes\"";
    assert!(toml.contains(native));
    fs::write(
        dir.join("Cargo.toml"),
        toml.replace(
            native,
            &format!("{native}\nbuild = [\"worker-build\", \"--release\"]"),
        ),
    )
    .unwrap();
    let config = fs::read_to_string(dir.join("cloudflare.rs")).unwrap();
    let date = "Worker::new(\"prerender-site\").compatibility_date(\"2026-11-13\")";
    assert!(config.contains(date));
    fs::write(
        dir.join("cloudflare.rs"),
        config.replace(
            date,
            &format!("{date}.triggers([triggers::fetch(\"example.com/live*\")])"),
        ),
    )
    .unwrap();
    fs::create_dir_all(dir.join("static")).unwrap();
    fs::write(
        dir.join("static/dot.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
    )
    .unwrap();
    for command in [&["dev", "--no-watch"][..], &["build"][..]] {
        let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args(command)
            .arg("--dir")
            .arg(&dir)
            .env("CARGO_TARGET_DIR", repo.join("target"))
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string()
            + &String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{command:?}: {text}");
        assert!(
            text.contains("error [deploy.route_files]") && text.contains("(/live)"),
            "{command:?}: {text}"
        );
        // The generated pages are not under the route, and the Worker has no other public address
        assert!(
            text.contains("error [deploy.unreachable_route]")
                && text.contains("the generated page")
                && !text.contains("GET /live is"),
            "{command:?}: {text}"
        );
        assert!(
            !dir.join(".hermet/build-record.json").exists(),
            "{command:?}: {text}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Static generation from end to end, with the real tools: `hermet deploy --mode dev` builds the Worker with dev, has the
/// site's render program (built with dev too) render the page natively, and sends the result to dev's target.
///
/// The site is examples/prerender-worker with a `cloudflare.rs` of two modes. Its build script hands the mode it evaluated to
/// the site's code, and the page prints it: the generated HTML says which mode the program that rendered it was built with.
///
/// Needs worker-build (0.9.0) and the wasm32-unknown-unknown target (no Node.js or Wrangler), so it runs only when
/// HERMET_DEPLOY_MOCK_TEST=1 is set (as tests/deploy_mock.rs).
#[test]
fn static_generation_runs_with_the_chosen_mode_and_goes_to_its_target() {
    if !real_tools() {
        return;
    }
    let (dir, repo, page) = prerender_site("deploy");
    let deploy = |mode: Option<&str>, mock: &Mock| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hermet"));
        c.arg("deploy");
        if let Some(mode) = mode {
            c.args(["--mode", mode]);
        }
        let out = c
            .arg("--dir")
            .arg(&dir)
            .env("CLOUDFLARE_API_TOKEN", "hermet-test-account-token")
            .env("HERMET_TEST_API_BASE", &mock.base)
            .env("CARGO_TARGET_DIR", repo.join("target"))
            // What the caller's renderer holds must not choose the mode: each run below asks for the other one
            .env(
                "HERMET_MODE",
                if mode == Some("dev") {
                    "default"
                } else {
                    "dev"
                },
            )
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).to_string()
                + &String::from_utf8_lossy(&out.stderr),
        )
    };
    let html = dir.join(".hermet/public/notes/hello/index.html");
    for (mode, name, account) in [
        (Some("dev"), "prerender-site-dev", "accountdev"),
        (None, "prerender-site", "accountdefault"),
    ] {
        let label = mode.unwrap_or("default");
        let mock = Mock::start();
        let (code, out) = deploy(mode, &mock);
        assert_eq!(code, Some(0), "{label}: {out}");
        // The Worker build evaluated this mode: its build script wrote this mode's configuration for Wrangler
        let copy = fs::read_to_string(dir.join(format!(".hermet/wrangler/{label}.json")))
            .unwrap_or_else(|e| panic!("{label}: no configuration for Wrangler ({e}): {out}"));
        assert!(
            copy.contains(&format!("\"name\":\"{name}\""))
                && copy.contains(&format!("hermet build --mode {label}")),
            "{label}: {copy}"
        );
        // The page was rendered by the program built with this mode, natively
        let page = fs::read_to_string(&html)
            .unwrap_or_else(|e| panic!("{label}: the page was not generated ({e}): {out}"));
        assert!(
            page.contains(&format!("built with mode={label};")),
            "{label}: {page}"
        );
        // The generated page and the Worker went to this mode's Worker, in this mode's account
        let script = format!("/accounts/{account}/workers/scripts/{name}");
        let writes = mock.writes();
        assert_eq!(
            writes,
            [
                format!("POST {script}/assets-upload-session"),
                format!("PUT {script}"),
                format!("PUT {script}/schedules")
            ],
            "{label}: {out}"
        );
        assert!(
            mock.body_of(&writes[0]).contains("/notes/hello/index.html"),
            "{label}: the generated page is not in the list of public files"
        );
        assert!(
            out.contains("rendering natively (cargo run --locked -p prerender-site-deploy)"),
            "{label}: {out}"
        );
        assert!(
            !dir.join(".hermet/prerender").exists(),
            "{label}: the temporary directory is removed"
        );
    }

    // Build and deploy as separate steps. hermet build has no token and calls no API; --no-build sends what it left
    let run = |args: &[&str], token: bool, mock: &Mock| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hermet"));
        if token {
            c.env("CLOUDFLARE_API_TOKEN", "hermet-test-account-token");
        } else {
            c.env_remove("CLOUDFLARE_API_TOKEN");
        }
        let out = c
            .args(args)
            .arg("--dir")
            .arg(&dir)
            .env("HERMET_TEST_API_BASE", &mock.base)
            .env("CARGO_TARGET_DIR", repo.join("target"))
            .env("HERMET_MODE", "default")
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).to_string()
                + &String::from_utf8_lossy(&out.stderr),
        )
    };
    let record = dir.join(".hermet/build-record.json");
    let mock = Mock::start();
    let (code, out) = run(&["build", "--mode", "dev"], false, &mock);
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(
        mock.requests(),
        Vec::<String>::new(),
        "hermet build called the API"
    );
    // The build's output names the generated page the Worker keeps (/kept, given as a PageBody), and not the one in the
    // same layout that is given as a load (/framed). It is a warning: the build succeeded above, and both pages are written
    assert!(out.contains("warning: page /kept is generated at build time, and its load and templates are in the Worker's Wasm too"), "{out}");
    assert!(
        out.contains("write Page::at(\"/kept\", load).layout(f)")
            && !out.contains("warning: page /framed"),
        "{out}"
    );
    for page in ["kept", "framed"] {
        let text = fs::read_to_string(dir.join(format!(".hermet/public/{page}.html")))
            .unwrap_or_else(|e| panic!("/{page} was not generated ({e}): {out}"));
        assert!(
            text.contains("HERMET_PRERENDER_WORKER_FRAME:")
                && text.contains("HERMET_PRERENDER_WORKER_FRAMED"),
            "/{page}: {text}"
        );
    }
    let built_record = fs::read_to_string(&record).expect("hermet build wrote the build record");
    assert!(
        built_record.contains("\"/notes/hello/index.html\"")
            && built_record.contains("\"index.js\""),
        "{built_record}"
    );
    let built_page = fs::read_to_string(&html).unwrap();
    assert!(
        built_page.contains("built with mode=dev;") && built_page.contains("First note"),
        "{built_page}"
    );
    let mock = Mock::start();
    let (code, out) = run(&["deploy", "--no-build", "--mode", "dev"], true, &mock);
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(
        mock.writes()[1],
        "PUT /accounts/accountdev/workers/scripts/prerender-site-dev",
        "{out}"
    );

    // Static generation fails after the Worker is built: the page's source changes (so the new Worker differs), and the
    // render program named in Cargo.toml cannot be run. The new Worker is in place; the pages are the previous ones
    let source = fs::read_to_string(&page).unwrap();
    assert!(source.contains("\"First note\""));
    fs::write(&page, source.replace("\"First note\"", "\"Second note\"")).unwrap();
    let cargo = fs::read_to_string(dir.join("Cargo.toml")).unwrap();
    fs::write(
        dir.join("Cargo.toml"),
        cargo.replace(
            "native = \"prerender-site-deploy\"",
            "native = \"no-such-render\"",
        ),
    )
    .unwrap();
    let mock = Mock::start();
    let (code, out) = run(&["build", "--mode", "dev"], false, &mock);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("no-such-render") && out.contains("No build record was written"),
        "{out}"
    );
    assert_eq!(
        fs::read_to_string(&html).unwrap(),
        built_page,
        "the previous page is still in place"
    );
    assert!(!record.exists(), "a failed build leaves no build record");
    // --no-build stops: no record, and no request at all
    let mock = Mock::start();
    let (code, out) = run(&["deploy", "--no-build", "--mode", "dev"], true, &mock);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("there is no build record") && out.contains("No Cloudflare API was called"),
        "{out}"
    );
    assert_eq!(mock.requests(), Vec::<String>::new());
    // Even with the record of the previous, finished build put back, it stops: the Worker in place is not the one that
    // build made
    fs::write(&record, &built_record).unwrap();
    let mock = Mock::start();
    let (code, out) = run(&["deploy", "--no-build", "--mode", "dev"], true, &mock);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("the Worker file")
            && out.contains("is not the one that was built")
            && out.contains("No Cloudflare API was called"),
        "{out}"
    );
    assert_eq!(mock.requests(), Vec::<String>::new());
    let _ = fs::remove_dir_all(&dir);
}

/// What is sent is what was checked, even if the site's files change while the deploy is running (another build of the
/// same site). The files are replaced at a known point: when the mock API has received the upload session request, which
/// comes after the checks and before the public files and the Worker are sent.
#[test]
fn files_replaced_during_the_deploy_are_not_sent() {
    // The Worker is replaced: the deploy sends the Worker it read and checked against the build record
    let site = Site::new("swap-worker", "");
    fs::create_dir_all(site.0.join("static")).unwrap();
    fs::write(site.0.join("static/dot.png"), PNG).unwrap();
    site.build("dev");
    let main = site.0.join("build/index.js");
    let built = fs::read_to_string(&main).unwrap();
    let swap = main.clone();
    let mock = Mock::start_with(false, move |request| {
        if request.ends_with("/assets-upload-session") {
            fs::write(&swap, "export default {}; // REPLACED DURING THE DEPLOY\n").unwrap();
        }
    });
    let (code, out) = site.hermet(&["deploy", "--no-build", "--mode", "dev"], &mock, "");
    assert_eq!(code, Some(0), "{out}");
    assert!(
        fs::read_to_string(&main).unwrap().contains("REPLACED"),
        "the file was replaced while the deploy ran"
    );
    let upload = mock.body_of("PUT /accounts/accountdev/workers/scripts/deploy-site-dev");
    assert!(
        upload.contains(built.trim_end()) && !upload.contains("REPLACED"),
        "{upload}"
    );

    // A public file is replaced before it is sent: it is not sent under the hash of the checked content, and the Worker
    // is not published
    let site = Site::new("swap-public", "");
    fs::create_dir_all(site.0.join("static")).unwrap();
    fs::write(site.0.join("static/dot.png"), PNG).unwrap();
    site.build("dev");
    let swap = site.0.join(".hermet/public/dot.png");
    let mock = Mock::start_with(true, move |request| {
        if request.ends_with("/assets-upload-session") {
            fs::write(&swap, [PNG, b"replaced"].concat()).unwrap();
        }
    });
    let (code, out) = site.hermet(&["deploy", "--no-build", "--mode", "dev"], &mock, "");
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("/dot.png changed after it was checked"),
        "{out}"
    );
    assert_eq!(
        mock.writes(),
        ["POST /accounts/accountdev/workers/scripts/deploy-site-dev/assets-upload-session"],
        "{out}"
    );

    // Not replaced: the file the session asks for is sent, and the deploy completes
    let site = Site::new("swap-none", "");
    fs::create_dir_all(site.0.join("static")).unwrap();
    fs::write(site.0.join("static/dot.png"), PNG).unwrap();
    site.build("dev");
    let mock = Mock::start_with(true, |_| {});
    let (code, out) = site.hermet(&["deploy", "--no-build", "--mode", "dev"], &mock, "");
    assert_eq!(code, Some(0), "{out}");
    assert!(
        mock.writes()
            .iter()
            .any(|w| w.contains("/workers/assets/upload")),
        "{:?}",
        mock.writes()
    );
}

/// `hermet new <name>` in a temporary folder, as a person runs it; what it printed, and the new site's folder.
/// One thing is put in place that a person's machine supplies itself: the repository's Cargo.lock (the versions this
/// repository is tested with, so nothing is resolved anew).
fn new_site(name: &str) -> (String, PathBuf, PathBuf) {
    new_site_with(name, &[])
}

/// [`new_site`], made in a folder that is there already, with `hermet new .` (Issue #419) and flags of `hermet new`
/// (`--template docs`): the folder has the name of the site, and a `.git/` as after `git init`.
fn new_site_here(name: &str, flags: &[&str]) -> (String, PathBuf, PathBuf) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let base = std::env::temp_dir().join(format!(
        "hermet-deploy-rust-new-{name}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    let site = base.join(name);
    fs::create_dir_all(site.join(".git")).unwrap();
    fs::write(site.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["new", "."])
        .args(flags)
        .arg("--hermet-path")
        .arg(&repo)
        .current_dir(&site)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    fs::copy(repo.join("Cargo.lock"), site.join("Cargo.lock")).unwrap();
    (String::from_utf8_lossy(&out.stdout).to_string(), base, repo)
}

/// [`new_site`], in a new folder.
fn new_site_with(name: &str, flags: &[&str]) -> (String, PathBuf, PathBuf) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let base = std::env::temp_dir().join(format!(
        "hermet-deploy-rust-new-{name}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["new", name])
        .args(flags)
        .arg("--hermet-path")
        .arg(&repo)
        .current_dir(&base)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let site = base.join(name);
    fs::copy(repo.join("Cargo.lock"), site.join("Cargo.lock")).unwrap();
    (String::from_utf8_lossy(&out.stdout).to_string(), base, repo)
}

/// `hermet new` without a template (Issue #415): the site passes `hermet check --full` and builds with nothing changed.
/// Its one page is rendered at build time, and is the only public file; the Worker holds the page's
/// Content-Security-Policy and no Markdown.
#[test]
fn a_new_site_checks_and_builds_as_it_is_made() {
    if !real_tools() {
        return;
    }
    let (printed, base, repo) = new_site("asmade");
    let site = base.join("asmade");
    assert!(
        printed.starts_with("Created asmade (14 files).\n"),
        "{printed}"
    );
    let run = |script: &str, log: &str| {
        let log = base.join(log);
        let status = shell(
            &format!("export CARGO_TERM_COLOR=never; {script}"),
            &site,
            &repo,
            &log,
        )
        .wait()
        .unwrap();
        (status, fs::read_to_string(&log).unwrap_or_default())
    };
    let (status, output) = run("hermet check --full", "check.log");
    assert_eq!(status.code(), Some(0), "{output}");
    assert!(output.contains("No problems. Warnings: 0"), "{output}");
    let (status, output) = run("hermet build", "build.log");
    assert_eq!(status.code(), Some(0), "{output}");
    assert!(
        output.contains("rendered 1 page(s)") && output.contains("Manifest: complete"),
        "{output}"
    );
    // No warning about the site: none from the compiler, and none from Hermet's checks. A warning about a tool of
    // the machine (`tool.…`: how worker-build was installed on a CI runner, for one) is not about the site.
    let about_the_site: Vec<&str> = output
        .lines()
        .filter(|line| line.contains("warning") && !line.starts_with("warning [tool."))
        .collect();
    assert!(about_the_site.is_empty(), "{about_the_site:?}\n{output}");

    // The page, and no other file
    let public = site.join(".hermet/public");
    let mut written = Vec::new();
    list_files(&public, &public, &mut written);
    written.sort();
    assert_eq!(written, ["_headers", "index.html"]);
    let page = fs::read_to_string(public.join("index.html")).unwrap();
    assert!(
        page.contains("<title>asmade</title>")
            && page.contains("<h1>Hello, Hermet!</h1>")
            && page.contains("<a href=\"https://hermet.build/guide\">Read the guide</a>"),
        "{page}"
    );
    assert!(
        page.contains("<style>") && !page.contains("<script") && !page.contains("<link"),
        "{page}"
    );
    // No JS is made for a site without a Client Island, and the Worker's folder has no file of one
    assert!(
        !site.join(".hermet/public/assets").exists() && site.join("build/index_bg.wasm").is_file()
    );
    let _ = fs::remove_dir_all(&base);
}

/// `hermet new . --template blog` (Issues #415 and #419): the site builds as it is made, with nothing changed. Its home
/// page links to the blog, the blog's first page links to the two posts, and each page of the blog has the links to
/// the pages before and after, with none past either end.
///
/// The first changes the template names are then made: a post is added, and "Next" becomes "Next article".
#[test]
fn the_blog_template_builds_as_it_is_made() {
    if !real_tools() {
        return;
    }
    let (printed, base, repo) = new_site_here("journal", &["--template", "blog"]);
    let site = base.join("journal");
    assert!(
        printed.contains("Created the project journal in the current folder (20 files).")
            && printed.contains("content/blog/")
            && !printed.contains("cd "),
        "{printed}"
    );
    let run = |script: &str, log: &str| {
        let log = base.join(log);
        let status = shell(
            &format!("export CARGO_TERM_COLOR=never; {script}"),
            &site,
            &repo,
            &log,
        )
        .wait()
        .unwrap();
        (status, fs::read_to_string(&log).unwrap_or_default())
    };

    let (status, output) = run("hermet check --full", "check.log");
    assert_eq!(status.code(), Some(0), "{output}");
    assert!(output.contains("No problems. Warnings: 0"), "{output}");
    let (status, output) = run("hermet build", "build.log");
    assert_eq!(status.code(), Some(0), "{output}");
    assert!(output.contains("rendered 4 page(s)"), "{output}");

    let public = site.join(".hermet/public");
    let page = |path: &str| {
        fs::read_to_string(public.join(path)).unwrap_or_else(|e| panic!("{path}: {e}\n{output}"))
    };
    let mut written = Vec::new();
    list_files(&public, &public, &mut written);
    written.sort();
    assert_eq!(
        written,
        [
            "_headers",
            "blog/first-post/index.html",
            "blog/index.html",
            "blog/second-post/index.html",
            "index.html"
        ]
    );
    // The home page: an HTML page of the site, in the shared layout, with the link to the blog
    let home = page("index.html");
    assert!(
        home.contains("<title>journal</title>")
            && home.contains("<h1>Hello, Hermet!</h1>")
            && home.contains("<a href=\"/blog/\">Read the blog</a>"),
        "{home}"
    );
    // The first page of the blog: the links written to the file are the posts' addresses; the first post is next
    let (index, first, second) = (
        page("blog/index.html"),
        page("blog/first-post/index.html"),
        page("blog/second-post/index.html"),
    );
    assert!(
        index.contains("<title>Blog</title>")
            && index.contains("<li><a href=\"/blog/first-post/\">A first post</a></li>")
            && index.contains("<li><a href=\"/blog/second-post/\">A second post</a></li>"),
        "{index}"
    );
    assert!(
        index.contains("<a href=\"/blog/first-post/\">Next: A first post</a>")
            && !index.contains("Previous: "),
        "{index}"
    );
    // A post: its title, the site's CSS and the page's own, the way back, and the pages before and after
    for page_html in [&index, &first, &second] {
        assert!(page_html.contains("href=\"#main-content\">Skip to main content</a>\n<header ") && page_html.contains("<nav aria-label=\"Site\"><a href=\"/\">Home</a> · <a href=\"/blog/\">Blog</a></nav>\n</header>\n<main ") && page_html.contains("id=\"main-content\" tabindex=\"-1\">\n"), "{page_html}");
    }
    assert!(
        first.contains("<title>A first post</title>")
            && first.contains("<h1 id=\"c-a-first-post\">A first post</h1>")
            && first.contains("<a href=\"/\">Home</a>"),
        "{first}"
    );
    assert!(
        first.contains("<a href=\"/blog/\">Previous: Blog</a>")
            && first.contains("<a href=\"/blog/second-post/\">Next: A second post</a>"),
        "{first}"
    );
    assert!(
        first.contains("body{margin:0;")
            && first.contains("{display:flex;")
            && !first.contains("<script")
            && !first.contains("md-nav"),
        "{first}"
    );
    assert!(
        second.contains("<a href=\"/blog/first-post/\">Previous: A first post</a>")
            && !second.contains("Next: "),
        "{second}"
    );

    // The first changes: a post is one more file, and the words of the links are in src/pages/post.rs
    fs::write(site.join("content/blog/third-post.md"), "+++\ntitle = \"A third post\"\norder = 3\n+++\n\n# A third post\n\nBack to [the first](first-post.md).\n").unwrap();
    let post = fs::read_to_string(site.join("src/pages/post.rs")).unwrap();
    assert_eq!(post.matches("link(\"Next\", to)").count(), 1, "{post}");
    fs::write(
        site.join("src/pages/post.rs"),
        post.replace("link(\"Next\", to)", "link(\"Next article\", to)"),
    )
    .unwrap();
    let (status, output) = run("hermet build", "more.log");
    assert_eq!(status.code(), Some(0), "{output}");
    assert!(output.contains("rendered 5 page(s)"), "{output}");
    let (second, third) = (
        page("blog/second-post/index.html"),
        page("blog/third-post/index.html"),
    );
    assert!(
        second.contains("<a href=\"/blog/third-post/\">Next article: A third post</a>"),
        "{second}"
    );
    assert!(
        third.contains("<title>A third post</title>")
            && third.contains("<a href=\"/blog/second-post/\">Previous: A second post</a>")
            && third.contains("<a href=\"/blog/first-post/\">the first</a>")
            && !third.contains("Next article: "),
        "{third}"
    );
    let _ = fs::remove_dir_all(&base);
}

/// `hermet new . --template i18n` (Issues #415 and #419): the site builds as it is made, with nothing changed. Its
/// pages are the files of `content/en/` at `/…` and of `content/ja/` at `/ja/…`, each with `lang` and `dir` of its
/// language, the names of its lists and the words of its links in that language, links to the pages before and after
/// with none past either end, and a link to the other language only where the page is in it. The article that is in
/// English only is no page in Japanese, and the build warns about it.
///
/// The first changes the template names are then made: a Japanese word is changed, and the article is translated.
#[test]
fn the_i18n_template_builds_as_it_is_made() {
    if !real_tools() {
        return;
    }
    let (printed, base, repo) = new_site_here("handbook", &["--template", "i18n"]);
    let site = base.join("handbook");
    assert!(
        printed.contains("Created the project handbook in the current folder (21 files).")
            && printed.contains("src/lang.rs")
            && !printed.contains("cd "),
        "{printed}"
    );
    let run = |script: &str, log: &str| {
        let log = base.join(log);
        let status = shell(
            &format!("export CARGO_TERM_COLOR=never; {script}"),
            &site,
            &repo,
            &log,
        )
        .wait()
        .unwrap();
        (status, fs::read_to_string(&log).unwrap_or_default())
    };

    let (status, output) = run("hermet check --full", "check.log");
    assert_eq!(status.code(), Some(0), "{output}");
    assert!(output.contains("No problems. Warnings: 0"), "{output}");
    let (status, output) = run("hermet build", "build.log");
    assert_eq!(status.code(), Some(0), "{output}");
    // The page missing in Japanese: said with its file and the language it is written in, and the build goes on
    let missing =
        "warning: content/ja: not in ja, and a 404 at its URL in ja: translate.md (written in en).";
    assert!(
        output.contains("rendered 5 page(s)") && output.contains(missing),
        "{output}"
    );

    let public = site.join(".hermet/public");
    let page = |path: &str| {
        fs::read_to_string(public.join(path)).unwrap_or_else(|e| panic!("{path}: {e}\n{output}"))
    };
    let files = || {
        let mut written = Vec::new();
        list_files(&public, &public, &mut written);
        written.sort();
        written
    };
    assert_eq!(
        files(),
        [
            "_headers",
            "index.html",
            "ja/index.html",
            "ja/two-languages/index.html",
            "translate/index.html",
            "two-languages/index.html"
        ]
    );
    let (en, en_two, en_only) = (
        page("index.html"),
        page("two-languages/index.html"),
        page("translate/index.html"),
    );
    let (ja, ja_two) = (page("ja/index.html"), page("ja/two-languages/index.html"));
    // Each page says its language, and names its lists in it
    for (html, lang, skip, pages, turn) in [
        (
            &en,
            "en",
            "Skip to main content",
            "Pages",
            "Previous and next article",
        ),
        (
            &en_two,
            "en",
            "Skip to main content",
            "Pages",
            "Previous and next article",
        ),
        (
            &en_only,
            "en",
            "Skip to main content",
            "Pages",
            "Previous and next article",
        ),
        (&ja, "ja", "本文へスキップ", "ページ一覧", "前後の記事"),
        (&ja_two, "ja", "本文へスキップ", "ページ一覧", "前後の記事"),
    ] {
        assert!(
            html.contains(&format!("<html lang=\"{lang}\" dir=\"ltr\">")),
            "{html}"
        );
        assert!(
            html.contains(&format!("href=\"#main-content\">{skip}</a>\n<header "))
                && html.contains("</header>\n<main ")
                && html.contains("id=\"main-content\" tabindex=\"-1\">\n"),
            "{html}"
        );
        assert!(
            html.contains(&format!("aria-label=\"{pages}\">"))
                && html.contains(&format!("aria-label=\"{turn}\">")),
            "{html}"
        );
        assert!(!html.contains("aria-current=\"false\""), "{html}");
        // The site's CSS and the page's own, and no script and nothing of the standard page
        assert!(
            html.contains("body{margin:0;")
                && html.contains("{display:flex;")
                && !html.contains("<script")
                && !html.contains("md-nav"),
            "{html}"
        );
    }
    assert!(
        en.contains("<title>Home</title>")
            && en.contains("<h1 id=\"c-hello-hermet\">Hello, Hermet!</h1>")
            && ja.contains("<title>ホーム</title>")
            && ja.contains("こんにちは、Hermet！</h1>"),
        "{en}{ja}"
    );
    // The list of pages is the pages of the page's language: three in English, two in Japanese, with aria-current="page" only on the active page
    assert!(en.contains("<a href=\"/\" aria-current=\"page\">Home</a>\n<a href=\"/two-languages/\">How this site is in two languages</a>\n<a href=\"/translate/\">Translate an article</a>\n</nav>"), "{en}");
    assert!(en_two.contains("<a href=\"/\">Home</a>\n<a href=\"/two-languages/\" aria-current=\"page\">How this site is in two languages</a>\n<a href=\"/translate/\">Translate an article</a>\n</nav>"), "{en_two}");
    assert!(en_only.contains("<a href=\"/\">Home</a>\n<a href=\"/two-languages/\">How this site is in two languages</a>\n<a href=\"/translate/\" aria-current=\"page\">Translate an article</a>\n</nav>"), "{en_only}");
    assert!(ja.contains("<a href=\"/ja/\" aria-current=\"page\">ホーム</a>\n<a href=\"/ja/two-languages/\">このサイトを2つの言語で作るしくみ</a>\n</nav>") && !ja.contains("translate"), "{ja}");
    assert!(ja_two.contains("<a href=\"/ja/\">ホーム</a>\n<a href=\"/ja/two-languages/\" aria-current=\"page\">このサイトを2つの言語で作るしくみ</a>\n</nav>"), "{ja_two}");
    // The links to the pages before and after, in the page's language, with none past an end
    assert!(
        en.contains(
            "<a href=\"/two-languages/\">Next article: How this site is in two languages</a>"
        ) && !en.contains("Previous article: "),
        "{en}"
    );
    assert!(
        en_two.contains("<a href=\"/\">Previous article: Home</a>")
            && en_two.contains("<a href=\"/translate/\">Next article: Translate an article</a>"),
        "{en_two}"
    );
    assert!(
        en_only.contains(
            "<a href=\"/two-languages/\">Previous article: How this site is in two languages</a>"
        ) && !en_only.contains("Next article: "),
        "{en_only}"
    );
    assert!(
        ja.contains(
            "<a href=\"/ja/two-languages/\">次の記事：このサイトを2つの言語で作るしくみ</a>"
        ) && !ja.contains("前の記事："),
        "{ja}"
    );
    assert!(
        ja_two.contains("<a href=\"/ja/\">前の記事：ホーム</a>") && !ja_two.contains("次の記事："),
        "{ja_two}"
    );
    // The other language: a link where the page is in it, under that language's own name, and none where it is not
    assert!(
        en.contains("<a href=\"/ja/\" lang=\"ja\" hreflang=\"ja\">日本語</a>")
            && en_two
                .contains("<a href=\"/ja/two-languages/\" lang=\"ja\" hreflang=\"ja\">日本語</a>"),
        "{en}{en_two}"
    );
    assert!(
        ja.contains("<a href=\"/\" lang=\"en\" hreflang=\"en\">English</a>")
            && ja_two
                .contains("<a href=\"/two-languages/\" lang=\"en\" hreflang=\"en\">English</a>"),
        "{ja}{ja_two}"
    );
    assert!(
        !en_only.contains("hreflang") && !en_only.contains("日本語"),
        "{en_only}"
    );
    // A relative link of a file is to the page of the same language
    assert!(
        en.contains("<li><a href=\"/two-languages/\">How this site is in two languages</a></li>")
            && ja.contains(
                "<li><a href=\"/ja/two-languages/\">このサイトを2つの言語で作るしくみ</a></li>"
            ),
        "{en}{ja}"
    );

    // The first changes. A word of one language is in src/lang.rs, and the other language keeps its own
    let lang = fs::read_to_string(site.join("src/lang.rs")).unwrap();
    assert_eq!(
        lang.matches("format!(\"次の記事：{title}\")").count(),
        1,
        "{lang}"
    );
    let changed = lang.replace(
        "format!(\"次の記事：{title}\")",
        "format!(\"次へ：{title}\")",
    );
    fs::write(site.join("src/lang.rs"), &changed).unwrap();
    // The translation is the file at the same path in the other language's folder, as the article says
    let translation = "+++\ntitle = \"記事を翻訳する\"\norder = 2\n+++\n\n# 記事を翻訳する\n\n[最初のページ](index.md)に戻る。\n";
    fs::write(site.join("content/ja/translate.md"), translation).unwrap();
    let (status, output) = run("hermet build", "more.log");
    assert_eq!(status.code(), Some(0), "{output}");
    assert!(
        output.contains("rendered 6 page(s)") && !output.contains("warning: content/"),
        "{output}"
    );
    assert_eq!(
        files(),
        [
            "_headers",
            "index.html",
            "ja/index.html",
            "ja/translate/index.html",
            "ja/two-languages/index.html",
            "translate/index.html",
            "two-languages/index.html"
        ]
    );
    let (en_two, en_only, ja, ja_two, ja_only) = (
        page("two-languages/index.html"),
        page("translate/index.html"),
        page("ja/index.html"),
        page("ja/two-languages/index.html"),
        page("ja/translate/index.html"),
    );
    assert!(
        ja.contains("<a href=\"/ja/two-languages/\">次へ：このサイトを2つの言語で作るしくみ</a>")
            && ja_two.contains("<a href=\"/ja/translate/\">次へ：記事を翻訳する</a>")
            && !ja.contains("次の記事"),
        "{ja}{ja_two}"
    );
    assert!(
        en_two.contains("<a href=\"/translate/\">Next article: Translate an article</a>"),
        "{en_two}"
    );
    // The two pages link to each other, and the Japanese pages list the new one
    assert!(
        en_only.contains("<a href=\"/ja/translate/\" lang=\"ja\" hreflang=\"ja\">日本語</a>")
            && ja_only.contains("<a href=\"/translate/\" lang=\"en\" hreflang=\"en\">English</a>"),
        "{en_only}{ja_only}"
    );
    assert!(
        ja_only.contains("<html lang=\"ja\" dir=\"ltr\">")
            && ja_only.contains("<title>記事を翻訳する</title>")
            && ja_only.contains(
                "<a href=\"/ja/two-languages/\">前の記事：このサイトを2つの言語で作るしくみ</a>"
            )
            && ja_only.contains("<a href=\"/ja/\">最初のページ</a>"),
        "{ja_only}"
    );
    assert!(
        ja.contains("<a href=\"/ja/translate/\">記事を翻訳する</a>\n</nav>"),
        "{ja}"
    );
    assert!(
        ja_only.contains(
            "<a href=\"/ja/translate/\" aria-current=\"page\">記事を翻訳する</a>\n</nav>"
        ),
        "{ja_only}"
    );
    // The builds wrote nothing into what the owner changed
    assert_eq!(
        fs::read_to_string(site.join("src/lang.rs")).unwrap(),
        changed
    );
    assert_eq!(
        fs::read_to_string(site.join("content/ja/translate.md")).unwrap(),
        translation
    );
    let _ = fs::remove_dir_all(&base);
}

/// `hermet new . --template todo` (Issues #415 and #419): the site builds as it is made, with nothing changed. Its one
/// page holds the list of tasks, a Client Island: the element with its form, its empty list and the `<template>` a
/// task is copied from, the component's CSS, and its JavaScript as a public file the page loads by hash. What the
/// list does in a browser (adding a task, marking it done) is `tests/todo/browser.mjs`, run in Chromium by CI.
///
/// The first change the template names is then made: how a task that is done looks.
#[test]
fn the_todo_template_builds_as_it_is_made() {
    if !real_tools() {
        return;
    }
    let (printed, base, repo) = new_site_here("tasks", &["--template", "todo"]);
    let site = base.join("tasks");
    assert!(
        printed.contains("Created the project tasks in the current folder (15 files).")
            && printed.contains("src/components/todo.html")
            && !printed.contains("cd "),
        "{printed}"
    );
    let run = |script: &str, log: &str| {
        let log = base.join(log);
        let status = shell(
            &format!("export CARGO_TERM_COLOR=never; {script}"),
            &site,
            &repo,
            &log,
        )
        .wait()
        .unwrap();
        (status, fs::read_to_string(&log).unwrap_or_default())
    };

    let (status, output) = run("hermet check --full", "check.log");
    assert_eq!(status.code(), Some(0), "{output}");
    assert!(output.contains("No problems. Warnings: 0"), "{output}");
    let (status, output) = run("hermet build", "build.log");
    assert_eq!(status.code(), Some(0), "{output}");
    assert!(output.contains("rendered 1 page(s)"), "{output}");

    let public = site.join(".hermet/public");
    let files = || {
        let mut written = Vec::new();
        list_files(&public, &public, &mut written);
        written.sort();
        written
    };
    // The page, and the JavaScript of the component under a name with the hash of its content
    let written = files();
    assert!(
        written.len() == 3
            && written[0] == "_headers"
            && written[1].starts_with("assets/todo.")
            && written[1].ends_with(".js")
            && written[2] == "index.html",
        "{written:?}"
    );
    let script = fs::read_to_string(public.join(&written[1])).unwrap();
    assert!(
        script.contains("customElements.define(\"x-todo\"")
            && script.contains("cloneNode(true)")
            && !script.contains("<script"),
        "{script}"
    );
    let home = fs::read_to_string(public.join("index.html")).unwrap();
    assert!(
        home.contains("<title>tasks</title>")
            && home.contains("<h1>Tasks</h1>")
            && home.contains("reloading the page clears it."),
        "{home}"
    );
    // The element as the page was rendered: a form, an empty list, and the <template> of a task, whose class is the
    // one the CSS of the component names
    assert!(
        home.contains("<x-todo class=\"todo_")
            && home.contains(
                "<input name=\"task\" required maxlength=\"80\" autocomplete=\"off\" disabled>"
            )
            && home.contains("<button disabled>Add</button>")
            && home.contains("role=\"status\" aria-live=\"polite\" aria-atomic=\"true\"></p>")
            && home.contains("<ul aria-label=\"Tasks\"></ul>")
            && home.contains("<input type=\"checkbox\"> <span class=\"task_"),
        "{home}"
    );
    assert!(
        home.contains(" :checked + .task_")
            && home.contains("{text-decoration:line-through;color:var(--todo-muted)}")
            && !home.contains("opacity:0.6"),
        "{home}"
    );
    // The page loads the file, and its policy allows that script by hash and no other
    assert_eq!(home.matches("<script").count(), 1, "{home}");
    assert!(
        home.contains(&format!(
            "<script type=\"module\" src=\"/{}\" integrity=\"sha256-",
            written[1]
        )),
        "{home}"
    );
    let headers = fs::read_to_string(public.join("_headers")).unwrap();
    assert!(
        headers.contains("script-src 'sha256-") && !headers.contains("'unsafe-inline'"),
        "{headers}"
    );

    // The first change: how a task that is done looks is the CSS of the component's file
    let todo = fs::read_to_string(site.join("src/components/todo.html")).unwrap();
    assert_eq!(
        todo.matches("text-decoration: line-through; color: var(--todo-muted);")
            .count(),
        1,
        "{todo}"
    );
    fs::write(
        site.join("src/components/todo.html"),
        todo.replace(
            "text-decoration: line-through; color: var(--todo-muted);",
            "text-decoration: line-through; color: green;",
        ),
    )
    .unwrap();
    let (status, output) = run("hermet build", "more.log");
    assert_eq!(status.code(), Some(0), "{output}");
    let home = fs::read_to_string(public.join("index.html")).unwrap();
    assert!(
        home.contains("{text-decoration:line-through;color:green}")
            && !home.contains("color:var(--todo-muted)"),
        "{home}"
    );
    // The JavaScript did not change, so its file keeps its name
    assert_eq!(files(), written);
    let _ = fs::remove_dir_all(&base);
}

/// `hermet new . --template docs` (Issues #348, #415 and #419): the site builds as it is made, with nothing changed, and its pages are the two
/// files of `content/`, the first at `/`, each with its title, the list of pages and the link to the other page. It has
/// no `style.css`, no `layout.html`, and no page that is not from the folder.
///
/// The second page says how to add a page and how to change the look and the HTML. What it shows is then done as it
/// is written there: its three examples are written to the files it names, and the site builds with them.
#[test]
fn the_docs_template_builds_as_it_is_made() {
    if !real_tools() {
        return;
    }
    // Made in the current folder (`hermet new .`, Issue #419), which a `git init` is in: the site is the one a new
    // folder gets (crates/hermet-cli/src/new.rs has the comparison), and it builds where it is
    let (printed, base, repo) = new_site_here("pages", &["--template", "docs"]);
    let site = base.join("pages");
    assert!(
        printed.contains("Created the project pages in the current folder (10 files).")
            && printed.contains("content/about.md says how to add a page")
            && !printed.contains("cd "),
        "{printed}"
    );
    assert!(site.join(".git/HEAD").is_file());
    assert!(
        !site.join("content/style.css").exists()
            && !site.join("content/layout.html").exists()
            && !site.join("src/pages").exists()
            && !site.join("src/components").exists()
    );
    let run = |script: &str, log: &str| {
        let log = base.join(log);
        let status = shell(
            &format!("export CARGO_TERM_COLOR=never; {script}"),
            &site,
            &repo,
            &log,
        )
        .wait()
        .unwrap();
        (status, fs::read_to_string(&log).unwrap_or_default())
    };

    let (status, output) = run("hermet check --full", "check.log");
    assert_eq!(status.code(), Some(0), "{output}");
    assert!(output.contains("No problems. Warnings: 0"), "{output}");
    let (status, output) = run("hermet build", "build.log");
    assert_eq!(status.code(), Some(0), "{output}");
    assert!(output.contains("rendered 2 page(s)"), "{output}");

    // The two pages, and no other file: the first is /
    let public = site.join(".hermet/public");
    let page = |path: &str| {
        fs::read_to_string(public.join(path)).unwrap_or_else(|e| panic!("{path}: {e}\n{output}"))
    };
    let (first, second) = (page("index.html"), page("about/index.html"));
    let mut written = Vec::new();
    list_files(&public, &public, &mut written);
    written.sort();
    assert_eq!(written, ["_headers", "about/index.html", "index.html"]);
    let nav = "<nav class=\"md-nav\" aria-label=\"Pages\">\n<ul>\n<li><a href=\"/\" aria-current=\"page\">pages</a></li>\n<li><a href=\"/about/\">How this site is made</a></li>\n</ul>\n</nav>";
    assert!(
        first.contains("<title>pages</title>")
            && first.contains("<h1 id=\"c-pages\">pages</h1>")
            && first.contains(nav),
        "{first}"
    );
    // The link written to the file (about.md) is the page's address, and the link to the next page is the second page
    assert!(
        first.contains("<a href=\"/about/\">how this site is made, and how to change it</a>")
            && first.contains(
                "<a href=\"/about/\" rel=\"next\"><span>Next</span> How this site is made</a>"
            ),
        "{first}"
    );
    assert!(
        second.contains("<title>How this site is made</title>")
            && second.contains(
                "<li><a href=\"/about/\" aria-current=\"page\">How this site is made</a></li>"
            )
            && second.contains("<a href=\"/\" rel=\"prev\"><span>Previous</span> pages</a>"),
        "{second}"
    );
    // The standard layout and the standard CSS: the folder has no file to change them
    let skip =
        "<a class=\"md-skip-link\" href=\"#md-content\" lang=\"en\">Skip to main content</a>";
    assert!(
        first.contains("@layer markdown-default {")
            && first.contains("<main id=\"md-content\" class=\"md-content\" tabindex=\"-1\">")
            && !first.contains("<script"),
        "{first}"
    );
    assert!(
        first.find(skip).is_some_and(|at| first
            .find("<nav class=\"md-nav\"")
            .is_some_and(|nav_at| at < nav_at)),
        "{first}"
    );

    // What the second page says to do, done as it is written there. Its fenced blocks, in order: a file with the
    // block of information at its top, a style.css, a layout.html
    let about = fs::read_to_string(site.join("content/about.md")).unwrap();
    let blocks: Vec<(&str, &str)> = about
        .split("\n```")
        .skip(1)
        .step_by(2)
        .map(|block| block.split_once('\n').unwrap())
        .collect();
    assert_eq!(
        blocks
            .iter()
            .map(|(language, _)| *language)
            .collect::<Vec<_>>(),
        ["", "css", "html"],
        "{about}"
    );
    assert!(
        about.contains("| `content/guide/install.md` | `/guide/install/` |")
            && about.contains("`content/style.css`")
            && about.contains("`content/layout.html`"),
        "{about}"
    );
    fs::create_dir_all(site.join("content/guide")).unwrap();
    for (file, (_, text)) in [
        "content/guide/install.md",
        "content/style.css",
        "content/layout.html",
    ]
    .iter()
    .zip(&blocks)
    {
        fs::write(site.join(file), format!("{text}\n")).unwrap();
    }
    let (status, output) = run("hermet build", "more.log");
    assert_eq!(status.code(), Some(0), "{output}");
    assert!(output.contains("rendered 3 page(s)"), "{output}");
    let added = page("guide/install/index.html");
    // The new page at the address the table gives, with the title of its block; the layout of the example around
    // it; the CSS of the example, and no standard CSS (a folder with a layout.html has none)
    assert!(added.contains("<title>Install</title>") && added.contains("<a class=\"md-skip-link\" href=\"#md-content\">Skip to main content</a>") && added.contains("<header><nav class=\"md-nav\"") && added.contains("<main id=\"md-content\" class=\"md-content\" tabindex=\"-1\"><h1 id=\"c-install\">Install</h1>"), "{added}");
    assert!(
        added.contains("max-width:50rem") && !added.contains("@layer markdown-default {"),
        "{added}"
    );
    // After the two pages the site came with: guide/ has no index.md, so it has no order and stands after the pages
    // that have one. The `order = 3` of the block is the page's place among the pages of guide/
    assert!(
        added.contains("<span>Previous</span> How this site is made</a>"),
        "{added}"
    );
    // "To move a whole subfolder, set `order` in its `index.md`": with 1, guide/ and its page stand before /about/
    assert!(
        about.contains("to move a whole subfolder, set `order` in its `index.md`"),
        "{about}"
    );
    fs::write(
        site.join("content/guide/index.md"),
        "+++\ntitle = \"Guide\"\norder = 1\n+++\n\n# Guide\n",
    )
    .unwrap();
    let (status, output) = run("hermet build", "moved.log");
    assert_eq!(status.code(), Some(0), "{output}");
    assert!(output.contains("rendered 4 page(s)"), "{output}");
    let (guide, added, second) = (
        page("guide/index.html"),
        page("guide/install/index.html"),
        page("about/index.html"),
    );
    assert!(
        guide.contains("<span>Previous</span> pages</a>")
            && guide.contains("<span>Next</span> Install</a>"),
        "{guide}"
    );
    assert!(
        added.contains("<span>Previous</span> Guide</a>")
            && added.contains("<span>Next</span> How this site is made</a>"),
        "{added}"
    );
    assert!(
        second.contains("<span>Previous</span> Install</a>"),
        "{second}"
    );
    let _ = fs::remove_dir_all(&base);
}

/// The files under `dir`, by their paths from `base`.
fn list_files(base: &Path, dir: &Path, out: &mut Vec<String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            list_files(base, &path, out);
        } else {
            out.push(
                path.strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
}

/// Runs `script` with sh in `dir`, as typed in a shell where `hermet` is installed. Output goes to `log`.
/// The process is in a group of its own: [`stop`] ends it with everything it started (wrangler, workerd).
fn shell(script: &str, dir: &Path, repo: &Path, log: &Path) -> std::process::Child {
    use std::os::unix::process::CommandExt;
    let mut paths = vec![Path::new(env!("CARGO_BIN_EXE_hermet"))
        .parent()
        .unwrap()
        .to_path_buf()];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let out = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .unwrap();
    Command::new("sh")
        .args(["-c", script])
        .current_dir(dir)
        .env("PATH", std::env::join_paths(paths).unwrap())
        .env("CARGO_TARGET_DIR", repo.join("target"))
        .env("WRANGLER_SEND_METRICS", "false")
        .env_remove("CLOUDFLARE_API_TOKEN")
        .env_remove("HERMET_MODE")
        .stdin(Stdio::null())
        .stdout(out.try_clone().unwrap())
        .stderr(out)
        .process_group(0)
        .spawn()
        .unwrap()
}

fn stop(mut child: std::process::Child) {
    let _ = Command::new("kill")
        .args(["-TERM", "--", &format!("-{}", child.id())])
        .status();
    let _ = child.wait();
}

/// Fetches `path` until `accept` takes the answer, the server's process ends, or five minutes pass.
fn wait_for(
    child: &mut std::process::Child,
    port: u16,
    path: &str,
    accept: impl Fn(&str, &str) -> bool,
) -> Option<String> {
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(300)
        && child.try_wait().unwrap().is_none()
    {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if let Some((status, body)) = http_get(port, path) {
            if accept(&status, &body) {
                return Some(body);
            }
        }
    }
    None
}

/// `hermet check --full` on a site with a problem the checks find (an ID selector in the layout's CSS) and one only the
/// compiler finds (a field the page's type does not have): one run names both (#161). Before, the compiler was not run
/// when the checks found a problem. Then, with the mistakes taken back: `hermet build` builds the site as it is, not
/// what the check left for compiling (the Worker carries the page's Content-Security-Policy). Last, a problem in another
/// mode alone: the check writes no public file, and the page that build rendered stays.
#[test]
fn check_full_lists_what_the_checks_and_the_compiler_find_in_one_run() {
    if !real_tools() {
        return;
    }
    let (_, base, repo) = new_site("both");
    let site = base.join("both");
    // (A new site has no <style> of a file's own: the layout gets one here, with the mistake in it)
    let (home, layout) = (
        site.join("src/pages/home.html"),
        site.join("src/components/layout.html"),
    );
    let (home_text, layout_text) = (
        fs::read_to_string(&home).unwrap(),
        fs::read_to_string(&layout).unwrap(),
    );
    assert!(
        home_text.contains("{name}") && layout_text.contains("</main>\n"),
        "{home_text}\n{layout_text}"
    );
    fs::write(&home, home_text.replace("{name}", "{nmae}")).unwrap();
    fs::write(
        &layout,
        layout_text.replace(
            "</main>\n",
            "</main>\n<style>\n#top { color: red; }\n</style>\n",
        ),
    )
    .unwrap();
    let run = |script: &str, log: &str| {
        let log = base.join(log);
        // Without colours: the compiler's lines are compared as text (CI sets CARGO_TERM_COLOR=always)
        let status = shell(
            &format!("export CARGO_TERM_COLOR=never; {script}"),
            &site,
            &repo,
            &log,
        )
        .wait()
        .unwrap();
        (status, fs::read_to_string(&log).unwrap_or_default())
    };

    let (status, output) = run("hermet check --full", "check.log");
    assert_eq!(status.code(), Some(1), "{output}");
    let (listed, compiled) = (
        output.find("error [css.invalid]"),
        output.find("no field `nmae`"),
    );
    assert!(
        listed.is_some() && compiled.is_some() && listed < compiled,
        "{output}"
    );
    // The mistake in the template's <style> is named by the macro as well, with the same file and line
    assert!(
        output.contains("error: components/layout.html:"),
        "{output}"
    );
    assert!(
        output.contains("Problems so far: 1.") && output.contains("and cargo build failed"),
        "{output}"
    );

    // As JSON: the diagnostics of the checks, and cargo_check false (the compiler's output is on standard error)
    let (status, output) = run("hermet check --full --format json 2>/dev/null", "json.log");
    assert_eq!(status.code(), Some(1), "{output}");
    assert!(
        output.contains("\"errors\":1")
            && output.contains("\"cargo_check\":false")
            && output.contains("css.invalid"),
        "{output}"
    );

    // A mistake the checks find that is in no template (a file static/ does not take), and code that compiles: the
    // compiler is run and finds nothing more. (A mistake inside a template is named by the macro too, as above.)
    fs::write(&home, &home_text).unwrap();
    fs::write(&layout, &layout_text).unwrap();
    fs::create_dir_all(site.join("static")).unwrap();
    fs::write(site.join("static/tool.exe"), "x").unwrap();
    let (status, output) = run("hermet check --full", "one.log");
    assert_eq!(status.code(), Some(1), "{output}");
    assert!(
        output.contains("error [static.invalid]")
            && output.contains("cargo build found nothing more"),
        "{output}"
    );

    // A configuration that cannot be read: said once, and the compiler is not run (it would stop for the same reason)
    let config = site.join("cloudflare.rs");
    let config_text = fs::read_to_string(&config).unwrap();
    fs::write(&config, format!("{config_text}\nnot rust\n")).unwrap();
    let (status, output) = run("hermet check --full", "config.log");
    assert_eq!(status.code(), Some(1), "{output}");
    assert!(
        output.contains("config.unevaluated")
            && output.contains("cargo build was not run")
            && !output.contains("Building the site's code"),
        "{output}"
    );
    fs::write(&config, &config_text).unwrap();

    // All taken back: the build after the check is a build of the site
    fs::remove_dir_all(site.join("static")).unwrap();
    let (status, output) = run("hermet build", "build.log");
    assert!(status.success(), "{output}");
    let wasm = fs::read(site.join("build/index_bg.wasm")).unwrap();
    let policy = b"default-src 'none'";
    assert!(
        wasm.windows(policy.len()).any(|w| w == policy),
        "the Worker has no Content-Security-Policy:\n{output}"
    );

    // A problem in another mode only, and default has none: the check lists it and compiles default, and writes no
    // public file. The page the build above rendered is still there (the check is not a build, and takes none away)
    let page = site.join(".hermet/public/index.html");
    let page_text = fs::read_to_string(&page)
        .unwrap_or_else(|e| panic!("the build rendered no /: {e}\n{output}"));
    assert!(
        config_text.contains("Site::new(default)\n"),
        "{config_text}"
    );
    let dev = "\nfn dev(_: &Ctx) -> Result<Config, ConfigError> {\n    Ok(Config::new().build(Build::prerender()).worker(Worker::new(\"Not A Name\").compatibility_date(\"2026-11-13\")))\n}\n";
    fs::write(
        &config,
        format!(
            "{}{dev}",
            config_text.replace(
                "Site::new(default)\n",
                "Site::new(default).mode(\"dev\", dev)\n"
            )
        ),
    )
    .unwrap();
    let (status, output) = run("hermet check --full", "mode.log");
    assert_eq!(status.code(), Some(1), "{output}");
    assert!(
        output.contains("error [deploy.name_invalid]")
            && output.contains("mode dev")
            && output.contains("cargo build found nothing more"),
        "{output}"
    );
    assert_eq!(
        fs::read_to_string(&page).ok().as_deref(),
        Some(page_text.as_str()),
        "{output}"
    );
    let _ = fs::remove_dir_all(&base);
}

/// A new site runs by following the steps `hermet new` prints, as they are printed: the lines under "Run it locally" are
/// taken from its output and run in a shell, and `/` answers 200 with the page of the generated site, served by
/// `hermet dev` (workerd; downloaded to the cache folder on its first use, or the one `HERMET_WORKERD_BIN` names).
/// The page is the one of Issue #415: it greets, names the file to change, and links to the guide, in the layout with
/// the site's CSS. It is rendered at build time: a file in `.hermet/public`, which the same server sends. (Only a port
/// is added to the last step, so that the test does not depend on 8787 being free.)
///
/// Then the first change, as the page asks for it: `src/pages/home.html` is saved with another heading while
/// `hermet dev` runs, and `/` answers with it.
#[test]
fn a_new_site_runs_by_following_the_printed_steps() {
    if !real_tools() {
        return;
    }
    let (printed, base, repo) = new_site("first");
    let lines: Vec<&str> = printed.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.starts_with("Run it locally"))
        .unwrap_or_else(|| panic!("no steps to run it locally in:\n{printed}"));
    let steps: Vec<&str> = lines[at + 1..]
        .iter()
        .take_while(|l| l.starts_with("  "))
        .map(|l| l.trim())
        .collect();
    assert_eq!(steps.len(), 2, "{printed}");
    // The last step is hermet dev: it builds the mode default and serves it with workerd (no Node.js, no Wrangler)
    assert_eq!(steps[1], "hermet dev", "{printed}");
    // The last line printed names the file of the first change
    assert!(
        lines
            .last()
            .is_some_and(|line| line.starts_with("The page is src/pages/home.html")),
        "{printed}"
    );

    let log = base.join("steps.log");
    let port = free_port();
    // Everything but the last step runs to its end; the last one is the server
    let mut child = shell(
        &format!("{} && {} --port {port}", steps[0], steps[1]),
        &base,
        &repo,
        &log,
    );
    let greeting = "<h1>Hello, Hermet!</h1>";
    let page = wait_for(&mut child, port, "/", |status, body| {
        status.contains(" 200") && body.contains(greeting)
    });
    // The path `hermet build` asks the Shared Renderer to check the manifest (#398) is not reachable from outside: the Gate has
    // no route there
    let check = page
        .as_ref()
        .and_then(|_| http_get(port, "/__hermet/manifest-check/2"))
        .map(|(status, _)| status);
    // The page is a file the build wrote. (It is waited for: a build after the first one takes the file away until
    // it has written the new one.)
    let file = base.join("first/.hermet/public/index.html");
    let started = std::time::Instant::now();
    let mut written = fs::read_to_string(&file).ok();
    while page.is_some()
        && written.is_none()
        && started.elapsed() < std::time::Duration::from_secs(300)
        && child.try_wait().unwrap().is_none()
    {
        std::thread::sleep(std::time::Duration::from_secs(1));
        written = fs::read_to_string(&file).ok();
    }
    // The first build wrote Cargo.lock anew (the one copied into the site is the repository's, and Cargo brings it in
    // step with the site; a new site has none, and Cargo writes it). That is not a change to build: the watcher, which
    // looks every 400 ms, has had the time of several looks and has started no build
    std::thread::sleep(std::time::Duration::from_secs(3));
    let before_the_change = fs::read_to_string(&log).unwrap_or_default();
    let watching =
        before_the_change.contains("Watching") && !before_the_change.contains("Changed:");

    // The first change: the heading, in the file the page names
    let home = base.join("first/src/pages/home.html");
    let home_text = fs::read_to_string(&home).unwrap();
    assert!(home_text.contains("<h1>Hello, {name}!</h1>"), "{home_text}");
    let changed = page.as_ref().and_then(|_| {
        fs::write(
            &home,
            home_text.replace("<h1>Hello, {name}!</h1>", "<h1>{name} says hello</h1>"),
        )
        .unwrap();
        wait_for(&mut child, port, "/", |status, body| {
            status.contains(" 200") && body.contains("<h1>Hermet says hello</h1>")
        })
    });
    stop(child);
    let output = fs::read_to_string(&log).unwrap_or_default();
    assert!(
        base.join("first/Cargo.lock").is_file() && watching,
        "{before_the_change}"
    );
    let body = page.unwrap_or_else(|| panic!("/ did not answer 200 with the greeting:\n{output}"));
    // The page of the generated site, in the layout: the project's name is the title, and the site's CSS is in the head
    assert!(
        body.contains("<title>first</title>") && body.contains("<main>\n<h1>Hello, Hermet!</h1>\n"),
        "{body}\n{output}"
    );
    assert!(
        body.contains("Edit <code>src/pages/home.html</code> to get started.")
            && body.contains("<a href=\"https://hermet.build/guide\">Read the guide</a>"),
        "{body}\n{output}"
    );
    assert!(
        body.contains("<style>")
            && body.contains("prefers-color-scheme:dark")
            && !body.contains("<script"),
        "{body}\n{output}"
    );
    // Nothing of the site of before: no second page
    assert!(
        !body.contains("/about") && !body.contains("<footer") && !body.contains("<hermet-island"),
        "{body}"
    );
    assert!(
        check
            .as_deref()
            .is_some_and(|status| status.contains(" 404")),
        "{check:?}\n{output}"
    );
    let written = written.unwrap_or_else(|| panic!("no .hermet/public/index.html:\n{output}"));
    assert!(written.contains(greeting), "{written}");
    assert!(output.contains("rendered 1 page(s)"), "{output}");
    // The page's load is given to Page::at as it is: the build does not warn that the Worker keeps a generated page
    // (it warns for one given as a PageBody)
    assert!(!output.contains("warning: page"), "{output}");
    // The change reached the page that is served
    assert!(
        changed.is_some() && output.contains("Changed:"),
        "the page did not change after src/pages/home.html was saved:\n{output}"
    );
    // The build inside hermet dev also wrote the file for Wrangler, for the Worker named after the project
    let config = fs::read_to_string(base.join("first/.hermet/wrangler/default.json")).unwrap();
    assert!(
        config.contains("\"name\":\"first\"") && config.contains("hermet build --mode default"),
        "{config}"
    );
    let _ = fs::remove_dir_all(&base);
}

/// `hermet build` starts the Worker it has made in workerd and asks its Shared Renderer whether it completed its manifest
/// (#398), with the real tools.
///
/// - The check builds nothing but the manifest: a middleware that stops when it is built, and a page's load, a form and
///   two APIs that stop when they are called, do not stop it.
/// - Through the Gate (`hermet dev`), with the check's binding set (from `.dev.vars`), the check's path is a 404 that
///   does not carry the value.
/// - Mistakes the manifest stops on stop `hermet build` with no build record: a route declared twice, a page at the URL
///   of a public file, a page under a reserved path, and a page at a language's path (#302). Written only in code that
///   the Worker (wasm32) compiles, they pass `hermet check --full`, which compiles without running, and `hermet build`
///   names them with the manifest's own message. Written for every target, the build stops on them too (static
///   generation builds the manifest natively first).
#[test]
fn hermet_build_runs_the_built_worker_once_to_check_its_manifest() {
    if !real_tools() {
        return;
    }
    let (_, base, repo) = new_site("checked");
    let site = base.join("checked");
    let run = |script: &str, log: &str| {
        let log = base.join(log);
        let status = shell(
            &format!("export CARGO_TERM_COLOR=never; {script}"),
            &site,
            &repo,
            &log,
        )
        .wait()
        .unwrap();
        (status, fs::read_to_string(&log).unwrap_or_default())
    };
    let record = site.join(".hermet/build-record.json");
    let check_folder = site.join(".hermet/manifest-check");
    let lib = site.join("src/lib.rs");
    let lib_text = fs::read_to_string(&lib).unwrap();
    let manifest = site.join("src/manifest.rs");
    let manifest_text = fs::read_to_string(&manifest).unwrap();
    let start = "    App::new(hermet::generated!())\n";
    assert!(
        manifest_text.contains(start) && manifest_text.contains("use hermet::{App, Page};"),
        "{manifest_text}"
    );
    // The manifest with `routes` added first
    let with = |routes: &str| manifest_text.replacen(start, &format!("{start}{routes}"), 1);

    // A Gate with a middleware that stops as soon as it is built, and handlers that stop when they are called
    let gate = "hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await";
    assert!(lib_text.contains(gate), "{lib_text}");
    // The generated pages of a manifest, outside its languages. Not in its comments, which name `.prerender()` too
    let unlocalized = |text: &str| {
        let line = |line: &str| match line.trim_start().starts_with("//") {
            true => line.to_string(),
            false => line.replace(".prerender()", ".prerender().unlocalized()"),
        };
        let changed = text.split('\n').map(line).collect::<Vec<_>>().join("\n");
        assert_ne!(changed, text);
        changed
    };
    let stopping = lib_text.replace(gate, "hermet::gate_with(hermet::cached_middleware!(middleware), hermet::cached_app!(manifest::app), req, env, ctx).await")
        + "\npub fn middleware() -> hermet::Middleware {\n    panic!(\"the middleware was built\")\n}\n";
    fs::write(&lib, stopping).unwrap();
    let handlers = r#"
// Each of these stops the Worker if it is called
pub async fn never_load(_ctx: hermet::context::BundledPage) -> hermet::Result<Option<home::HomeView>> {
    panic!("a page's load was called")
}
pub async fn never_form(_ctx: hermet::context::Form, _form: hermet::FormData) -> Result<hermet::Redirect, hermet::Reject> {
    panic!("a form's handler was called")
}
pub async fn never_get(_ctx: hermet::context::ApiGet) -> Result<u8, hermet::Reject> {
    panic!("an API was called")
}
pub async fn never_post(_ctx: hermet::context::ApiPost, _body: hermet::ApiBody) -> Result<hermet::Json<u8>, hermet::Reject> {
    panic!("an API was called")
}
"#;
    let never = "        .page(Page::at(\"/never\", never_load).layout(layout(\"Never\")).until_deploy())\n        .form(Form::at(\"/never\", never_form))\n        .api(Api::get(\"/api/never\", never_get))\n        .api(Api::post(\"/api/never\", never_post))\n";
    fs::write(
        &manifest,
        with(never).replace(
            "use hermet::{App, Page};",
            "use hermet::{Api, App, Form, Page};",
        ) + handlers,
    )
    .unwrap();
    let (status, output) = run("hermet build", "nothing-called.log");
    assert!(
        status.success()
            && output.contains("Manifest: complete")
            && record.is_file()
            && !check_folder.exists(),
        "{output}"
    );
    assert!(
        !output.contains("was built") && !output.contains("was called"),
        "{output}"
    );
    fs::write(&lib, &lib_text).unwrap();
    fs::write(&manifest, &manifest_text).unwrap();

    // Through the Gate, with the check's binding set, the path is a 404 without the value
    let value = "0123456789abcdef0123456789abcdef";
    fs::write(
        site.join(".dev.vars"),
        format!("{}={value}\n", "HERMET_MANIFEST_CHECK"),
    )
    .unwrap();
    let port = free_port();
    let log = base.join("gate.log");
    let mut child = shell(
        &format!("export CARGO_TERM_COLOR=never; hermet dev --no-watch --port {port}"),
        &site,
        &repo,
        &log,
    );
    let home = wait_for(&mut child, port, "/", |status, _| status.contains(" 200"));
    let check = home
        .as_ref()
        .and_then(|_| http_get(port, "/__hermet/manifest-check/2"));
    stop(child);
    let output = fs::read_to_string(&log).unwrap_or_default();
    assert!(
        home.is_some() && output.contains(".dev.vars: HERMET_MANIFEST_CHECK"),
        "{output}"
    );
    let (status, body) = check.unwrap_or_else(|| panic!("no answer:\n{output}"));
    assert!(
        status.contains(" 404") && !body.contains(value),
        "{status} {body}\n{output}"
    );
    fs::remove_file(site.join(".dev.vars")).unwrap();

    // Mistakes the manifest stops on. Only in the Worker's code: check --full passes them, the build names them
    let only_in_worker = |path: &str| {
        format!("        .page(Page::at(if cfg!(target_arch = \"wasm32\") {{ \"{path}\" }} else {{ \"/elsewhere\" }}, home::load).layout(layout(\"X\")).until_deploy())\n")
    };
    let everywhere = |path: &str| {
        format!("        .page(Page::at(\"{path}\", home::load).layout(layout(\"X\")).until_deploy())\n")
    };
    let public = site.join("public");
    let cases: [(&str, String, bool, &str); 5] = [
        (
            "twice",
            only_in_worker("/"),
            true,
            "page path / has the same shape as /",
        ),
        (
            "public-file",
            only_in_worker("/robots.txt"),
            true,
            "page path /robots.txt is also the file public/robots.txt",
        ),
        (
            "public-file-everywhere",
            everywhere("/robots.txt"),
            false,
            "page path /robots.txt is also the file public/robots.txt",
        ),
        (
            "reserved",
            only_in_worker("/__hermet/x"),
            true,
            "page path /__hermet/x is under a path reserved by Hermet",
        ),
        (
            "reserved-everywhere",
            everywhere("/__hermet/x"),
            false,
            "page path /__hermet/x is under a path reserved by Hermet",
        ),
    ];
    for (name, routes, only_worker, reason) in cases {
        fs::write(&manifest, with(&routes)).unwrap();
        if name.starts_with("public-file") {
            fs::create_dir_all(&public).unwrap();
            fs::write(public.join("robots.txt"), "User-agent: *\n").unwrap();
        }
        if only_worker {
            let (status, output) = run("hermet check --full", &format!("{name}-check.log"));
            assert!(status.success(), "{name}: hermet check --full compiles the code and does not run it, so it passes:\n{output}");
        }
        let (status, output) = run("hermet build", &format!("{name}-build.log"));
        assert_eq!(status.code(), Some(1), "{name}: {output}");
        assert!(
            output.contains(reason) && !record.exists() && !check_folder.exists(),
            "{name}: {output}"
        );
        if only_worker {
            let line = output
                .lines()
                .find(|l| l.starts_with("error [build.manifest]"))
                .unwrap_or_else(|| panic!("{name}: {output}"));
            assert!(
                line.contains(reason) && output.contains("No build record was written"),
                "{name}: {output}"
            );
        }
        let _ = fs::remove_dir_all(&public);
    }

    // A page at a language's path (#302), only in the Worker's code: the site has languages (the feature `locales`)
    let cargo = site.join("Cargo.toml");
    let cargo_text = fs::read_to_string(&cargo).unwrap();
    let dep = cargo_text
        .lines()
        .find(|l| l.starts_with("hermet = { path = "))
        .unwrap_or_else(|| panic!("{cargo_text}"));
    fs::write(
        &cargo,
        cargo_text.replace(dep, &dep.replace(" }", ", features = [\"locales\"] }")),
    )
    .unwrap();
    let layout = site.join("src/components/layout.html");
    let layout_text = fs::read_to_string(&layout).unwrap();
    assert!(layout_text.contains("<html lang=\"en\">"), "{layout_text}");
    fs::write(
        &layout,
        layout_text.replace(
            "<html lang=\"en\">",
            "<html lang=\"{hermet:lang}\" dir=\"{hermet:dir}\">",
        ),
    )
    .unwrap();
    let languages = with(&only_in_worker("/ja/x"))
        .replace("pub fn app() -> App {", "#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]\npub enum Lang {\n    #[locale(default)]\n    En,\n    Ja,\n}\n\npub fn app() -> App<Lang> {")
        .replace(start, &format!("{start}        .locales()\n"))
        ;
    fs::write(&manifest, unlocalized(&languages)).unwrap();
    let (status, output) = run("hermet check --full", "language-check.log");
    assert!(
        status.success(),
        "hermet check --full compiles the code and does not run it, so it passes:\n{output}"
    );
    let (status, output) = run("hermet build", "language-build.log");
    assert_eq!(status.code(), Some(1), "{output}");
    let line = output
        .lines()
        .find(|l| l.starts_with("error [build.manifest]"))
        .unwrap_or_else(|| panic!("{output}"));
    assert!(
        line.contains("page path /ja/x starts with /ja/, the path of the language ja"),
        "{output}"
    );
    assert!(!record.exists() && !check_folder.exists(), "{output}");

    // A Server Island whose language type is not the site's (#302): the compiler does not see it (the page is put
    // together from its template), check --full passes it, and the build names it. Everywhere, the render program of
    // static generation stops first; only in the Worker's code, the check of the built Worker
    fs::write(site.join("src/components/with_island.html"), "<!doctype html>\n<html lang=\"{hermet:lang}\" dir=\"{hermet:dir}\">\n<head>\n<title>Island</title>\n{hermet:head}\n</head>\n<body>\n<div data-island=\"who\"></div>\n</body>\n</html>\n").unwrap();
    fs::write(site.join("src/components/who.html"), "<p>who</p>\n").unwrap();
    let island = r#"
#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
pub enum Other {
    #[locale(default)]
    En,
    Fr,
}

pub struct WithIsland;
hermet::template!(WithIsland, "components/with_island.html", islands {
    "who": who,
});
pub struct Who;
hermet::template!(Who, "components/who.html");

#[cfg(any(target_arch = "wasm32", not(feature = "only-in-worker")))]
pub async fn who(ctx: hermet::context::ServerIsland<Other>) -> hermet::Result<Who> {
    let _ = ctx.locale();
    Ok(Who)
}
#[cfg(all(not(target_arch = "wasm32"), feature = "only-in-worker"))]
pub async fn who(_ctx: hermet::context::ServerIsland) -> hermet::Result<Who> {
    Ok(Who)
}
pub async fn with_island(_ctx: hermet::context::BundledPage) -> hermet::Result<WithIsland> {
    Ok(WithIsland)
}
"#;
    fs::write(&lib, format!("{lib_text}{island}")).unwrap();
    let other_island = with("        .page(Page::at(\"/island\", crate::with_island).until_deploy())\n")
        .replace("pub fn app() -> App {", "#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]\npub enum Lang {\n    #[locale(default)]\n    En,\n    Ja,\n}\n\npub fn app() -> App<Lang> {")
        .replace(start, &format!("{start}        .locales()\n"))
        ;
    fs::write(&manifest, unlocalized(&other_island)).unwrap();
    let reason = |output: &str| {
        output.contains("page /island: the Server Island \"who\" takes the language type")
            && output.contains("::Other, and the site's is")
            && output.contains("::manifest::Lang (App::locales)")
    };
    let (status, output) = run("hermet check --full", "island-check.log");
    assert!(
        status.success(),
        "hermet check --full compiles the code and does not run it, so it passes:\n{output}"
    );
    let (status, output) = run("hermet build", "island-build.log");
    assert_eq!(status.code(), Some(1), "{output}");
    assert!(
        reason(&output) && output.contains("render: the manifest stopped") && !record.exists(),
        "{output}"
    );
    // Only in the Worker's code (a feature of the site, on in this build only)
    let cargo_with_languages = fs::read_to_string(&cargo).unwrap();
    fs::write(&cargo, format!("{cargo_with_languages}\n[features]\ndefault = [\"only-in-worker\"]\nonly-in-worker = []\n")).unwrap();
    let (status, output) = run("hermet check --full", "island-worker-check.log");
    assert!(status.success(), "{output}");
    let (status, output) = run("hermet build", "island-worker-build.log");
    assert_eq!(status.code(), Some(1), "{output}");
    let line = output
        .lines()
        .find(|l| l.starts_with("error [build.manifest]"))
        .unwrap_or_else(|| panic!("{output}"));
    assert!(
        reason(line)
            && line.contains("checked::Other")
            && output.contains("No build record was written"),
        "{output}"
    );
    assert!(!record.exists() && !check_folder.exists(), "{output}");
    let _ = fs::remove_dir_all(&base);
}

/// The public files `hermet dev` serves are a copy of the build it started with: a page of static generation still
/// answers after its file is gone from `.hermet/public`, as it is while the next build runs (static generation takes
/// the pages of the build before away first).
/// A site built with the feature `locales` that declares no languages, whose page's `load` renders a part with
/// `{hermet:lang-field}`: the manifest sees the page's own templates and not the part, and the field has no language to
/// write. The Shared Renderer answers 500 with `no-store`, each time, so the page is not cached with a form that would be refused
/// (#302). The other pages of the site are as they were.
#[test]
fn a_page_with_the_language_field_and_no_language_is_a_500_that_is_not_cached() {
    if !real_tools() {
        return;
    }
    let (_, base, repo) = new_site("fieldless");
    let site = base.join("fieldless");
    let cargo = site.join("Cargo.toml");
    let cargo_text = fs::read_to_string(&cargo).unwrap();
    let dep = cargo_text
        .lines()
        .find(|l| l.starts_with("hermet = { path = "))
        .unwrap_or_else(|| panic!("{cargo_text}"));
    fs::write(
        &cargo,
        cargo_text.replace(dep, &dep.replace(" }", ", features = [\"locales\"] }")),
    )
    .unwrap();
    fs::write(
        site.join("src/pages/mod.rs"),
        "pub mod field;\npub mod home;\n",
    )
    .unwrap();
    fs::write(
        site.join("src/pages/field.rs"),
        r#"use hermet::{context, Markup, Result};

pub struct FieldView {
    form: Markup,
}
hermet::template!(FieldView, "pages/field.html");

struct FieldForm;
hermet::template!(FieldForm, "pages/field/form.html");

pub async fn load(_ctx: context::BundledPage) -> Result<Option<FieldView>> {
    Ok(Some(FieldView { form: Markup::of(&FieldForm) }))
}
"#,
    )
    .unwrap();
    fs::write(
        site.join("src/pages/field.html"),
        "<h1>Field</h1>\n{form}\n",
    )
    .unwrap();
    fs::create_dir_all(site.join("src/pages/field")).unwrap();
    fs::write(
        site.join("src/pages/field/form.html"),
        "<form method=\"post\" action=\"/\">{hermet:lang-field}<button>Send</button></form>\n",
    )
    .unwrap();
    let manifest = site.join("src/manifest.rs");
    let manifest_text = fs::read_to_string(&manifest).unwrap();
    let start = "    App::new(hermet::generated!())\n";
    assert!(manifest_text.contains(start), "{manifest_text}");
    fs::write(&manifest, manifest_text.replacen(start, &format!("{start}        .page(Page::at(\"/field\", crate::pages::field::load).layout(layout(\"Field\")).until_deploy())\n"), 1)).unwrap();

    let log = base.join("dev.log");
    let port = free_port();
    let mut child = shell(
        &format!("hermet dev --no-watch --port {port}"),
        &site,
        &repo,
        &log,
    );
    let home = wait_for(&mut child, port, "/", |status, _| status.contains(" 200"));
    let first = http_get_with_head(port, "/field");
    let second = http_get_with_head(port, "/field");
    let home_again = http_get(port, "/");
    stop(child);
    let output = fs::read_to_string(&log).unwrap_or_default();
    assert!(home.is_some(), "/ did not answer 200:\n{output}");
    for (n, answer) in [("first", first), ("second", second)] {
        let (status, head, body) =
            answer.unwrap_or_else(|| panic!("/field: no {n} answer:\n{output}"));
        assert!(
            status.contains(" 500"),
            "/field, {n}: {status}\n{head}\n{body}\n{output}"
        );
        assert!(
            head.contains("\r\nx-hermet-shared-renderer-cache-control: no-store"),
            "/field, {n}: the Shared Renderer's answer is not stored\n{head}"
        );
        assert!(
            !head.contains("\r\nx-hermet-shared-renderer-cache: hit"),
            "/field, {n}: not a copy from the cache\n{head}"
        );
        assert!(
            !body.contains("<form") && !body.contains("hermet-lang"),
            "/field, {n}: no form that would be refused\n{body}"
        );
    }
    assert!(
        output.contains(
            "/field: a template writes {hermet:lang-field} where no page's language is known"
        ),
        "the reason is in the log:\n{output}"
    );
    let (status, _) = home_again.unwrap_or_else(|| panic!("/: no answer after /field:\n{output}"));
    assert!(
        status.contains(" 200"),
        "the other pages are as they were: {status}\n{output}"
    );
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn hermet_dev_serves_the_public_files_of_the_build_it_started_with() {
    if !real_tools() {
        return;
    }
    let (dir, repo, _) = prerender_site("dev-copy");
    let log = dir.join("dev.log");
    let port = free_port();
    let mut child = shell(
        &format!("hermet dev --no-watch --port {port}"),
        &dir,
        &repo,
        &log,
    );
    let first = wait_for(&mut child, port, "/notes/hello/", |status, _| {
        status.contains(" 200")
    });
    let file = dir.join(".hermet/public/notes/hello/index.html");
    let removed = first.as_ref().map(|_| fs::remove_file(&file));
    let second = http_get(port, "/notes/hello/");
    stop(child);
    let output = fs::read_to_string(&log).unwrap_or_default();
    let first = first.unwrap_or_else(|| panic!("/notes/hello/ did not answer 200:\n{output}"));
    assert!(
        matches!(removed, Some(Ok(()))),
        "the page is not a file of .hermet/public: {removed:?}\n{output}"
    );
    let (status, body) =
        second.unwrap_or_else(|| panic!("no answer after the file was removed:\n{output}"));
    assert!(
        status.contains(" 200") && body == first,
        "{status}\n{body}\n{output}"
    );
    // The build `hermet dev` ran first shows the render program's warning for the generated page given as a PageBody
    // (/kept), and none for the page in the same layout given as a load (/framed)
    assert!(
        output.contains("warning: page /kept is generated at build time")
            && !output.contains("warning: page /framed"),
        "{output}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// While `wrangler dev` runs, changing a var in `cloudflare.rs` reaches the Worker without a restart: Wrangler watches the
/// site's sources, `cloudflare.rs` among them, rebuilds with `hermet build`, and that build rewrites the file Wrangler
/// reads. The Worker answers `/var` with the var's value.
#[test]
fn a_var_changed_in_cloudflare_rs_reaches_the_running_worker() {
    if !real_tools() {
        return;
    }
    // wrangler from the folder the variable names, so that `npx wrangler` finds it instead of downloading one
    let Some(modules) = wrangler_modules() else {
        return;
    };
    let (_, base, repo) = new_site("watch");
    let site = base.join("watch");
    std::os::unix::fs::symlink(modules, site.join("node_modules")).unwrap();
    let config = site.join("cloudflare.rs");
    let text = fs::read_to_string(&config).unwrap();
    assert!(text.contains("Worker::new(\"watch\")"));
    fs::write(
        &config,
        text.replace(
            "Worker::new(\"watch\")",
            "Worker::new(\"watch\").env(\"GREETING\", bindings::text(\"one\"))",
        ),
    )
    .unwrap();
    let lib = site.join("src/lib.rs");
    let text = fs::read_to_string(&lib).unwrap();
    let gate = "    hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await";
    assert!(text.contains(gate), "the template's lib.rs changed: {text}");
    fs::write(&lib, text.replace(gate, &format!("    if req.path() == \"/var\" {{\n        return Response::ok(env.var(\"GREETING\")?.to_string());\n    }}\n{gate}"))).unwrap();

    let log = base.join("watch.log");
    let port = free_port();
    let mut child = shell(&format!("hermet build && npx wrangler dev --config .hermet/wrangler/default.json --port {port} --ip 127.0.0.1"), &site, &repo, &log);
    // First start: the value in the file
    let first = wait_for(&mut child, port, "/var", |status, _| {
        status.contains(" 200")
    });
    let output = || fs::read_to_string(&log).unwrap_or_default();
    assert!(
        first.as_deref().is_some_and(|b| b.contains("one")),
        "{first:?}\n{}",
        output()
    );
    // The file Wrangler was started with watches cloudflare.rs
    let written = fs::read_to_string(site.join(".hermet/wrangler/default.json")).unwrap();
    assert!(
        written.contains("\"../../cloudflare.rs\"") && written.contains("\"GREETING\":\"one\""),
        "{written}"
    );

    // The var changes once; nothing is restarted
    let text = fs::read_to_string(&config).unwrap();
    fs::write(&config, text.replace("\"one\"", "\"two\"")).unwrap();
    let second = wait_for(&mut child, port, "/var", |status, body| {
        status.contains(" 200") && body.contains("two")
    });
    stop(child);
    assert!(
        second.is_some(),
        "the new value did not reach the running Worker:\n{}",
        output()
    );
    assert!(
        fs::read_to_string(site.join(".hermet/wrangler/default.json"))
            .unwrap()
            .contains("\"GREETING\":\"two\"")
    );
    let _ = fs::remove_dir_all(&base);
}

/// A copy of examples/guide (the natively rendered static generation sample, configured in cloudflare.rs) in a temporary
/// folder, as a checkout of its own: the sources only, nothing built.
fn guide_checkout(tag: &str) -> (PathBuf, PathBuf) {
    sample_checkout(
        "guide",
        tag,
        &["content", "public", "render"],
        Some("render"),
    )
}

/// A copy of `examples/<sample>` (configured in cloudflare.rs) in a temporary folder, as a checkout of its own: its build
/// script, its configuration, `src`, and `extra`; nothing built. `member`: a package of the sample's own workspace.
fn sample_checkout(
    sample: &str,
    tag: &str,
    extra: &[&str],
    member: Option<&str>,
) -> (PathBuf, PathBuf) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let from = repo.join("examples").join(sample);
    let dir = std::env::temp_dir().join(format!(
        "hermet-deploy-rust-{sample}-{tag}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    for f in ["build.rs", "cloudflare.rs", "src"].iter().chain(extra) {
        copy(&from.join(f), &dir.join(f));
    }
    assert!(
        !from.join("wrangler.toml").exists(),
        "examples/{sample} is configured in cloudflare.rs"
    );
    fs::copy(repo.join("Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    let root_toml = fs::read_to_string(repo.join("Cargo.toml")).unwrap();
    let crates = repo.join("crates").to_string_lossy().to_string();
    let mut toml = fs::read_to_string(from.join("Cargo.toml"))
        .unwrap()
        .replace("path = \"../../crates/", &format!("path = \"{crates}/"));
    for dep in ["worker", "futures-util"] {
        let line = root_toml
            .lines()
            .find(|l| l.starts_with(&format!("{dep} = ")))
            .unwrap();
        toml = toml.replace(&format!("{dep} = {{ workspace = true }}"), line);
    }
    // A member package is a member of the copy's own workspace, as it is of the repository's
    let members = member
        .map(|m| format!("members = [\"{m}\"]\n"))
        .unwrap_or_default();
    toml.push_str(&format!("\n[workspace]\n{members}\n"));
    toml.push_str(&root_toml[root_toml.find("[profile.release]").unwrap()..]);
    fs::write(dir.join("Cargo.toml"), toml).unwrap();
    if let Some(m) = member {
        let manifest = dir.join(m).join("Cargo.toml");
        fs::write(
            &manifest,
            fs::read_to_string(&manifest)
                .unwrap()
                .replace("path = \"../../../crates/", &format!("path = \"{crates}/")),
        )
        .unwrap();
    }
    (dir, repo)
}

/// The guide sample across two jobs, as docs/ci-examples/deploy-guide.yml runs it, without touching production:
/// - the build job has no Cloudflare token and no Node.js, npx or Wrangler on PATH: `hermet build` generates the pages natively (the render package, with fhl);
/// - the deploy job is another, clean checkout that receives exactly the three things the workflow uploads (the Worker's
///   folder, the public directory, the build record) and runs `hermet deploy --no-build` against the mock API.
///
/// Without the build record (what the workflow uploaded before the sample moved to cloudflare.rs) nothing is sent.
#[test]
fn the_guide_is_built_without_a_token_and_deployed_from_a_clean_checkout() {
    if !real_tools() {
        return;
    }
    let fhl = std::env::var("FHL").unwrap_or_else(|_| "fhl".to_string());
    assert!(
        Command::new(&fhl).arg("--version").output().is_ok_and(|o| o.status.success()),
        "test setup: the guide sample converts its Markdown with fhl (see .github/actions/hermet-tools/action.yml for the pinned version). Put fhl on PATH or point the FHL environment variable at it"
    );
    // No Node.js, npx or Wrangler on PATH: the Rust tools and fhl only
    let fhl = String::from_utf8_lossy(
        &Command::new("sh")
            .arg("-c")
            .arg(format!("command -v {fhl}"))
            .output()
            .unwrap()
            .stdout,
    )
    .trim()
    .to_string();
    let path = RustOnlyPath::new("guide", &[("fhl", &fhl)]);
    let (build_job, repo) = guide_checkout("build");
    let hermet = |args: &[&str], dir: &Path, token: bool, mock: &Mock| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hermet"));
        if token {
            c.env("CLOUDFLARE_API_TOKEN", "hermet-test-account-token")
                .env("CLOUDFLARE_ACCOUNT_ID", "guideaccount");
        } else {
            c.env_remove("CLOUDFLARE_API_TOKEN")
                .env_remove("CLOUDFLARE_ACCOUNT_ID");
        }
        let out = c
            .args(args)
            .current_dir(dir)
            .env("PATH", &path.1)
            .env("HERMET_TEST_API_BASE", &mock.base)
            .env("CARGO_TARGET_DIR", repo.join("target"))
            .env_remove("HERMET_MODE")
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).to_string()
                + &String::from_utf8_lossy(&out.stderr),
        )
    };

    // The build job: the workflow's `hermet build`, run in the site folder with no token
    let mock = Mock::start();
    let (code, out) = hermet(&["build"], &build_job, false, &mock);
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(
        mock.requests(),
        Vec::<String>::new(),
        "hermet build called the API"
    );
    assert!(
        out.contains("rendering natively (cargo run --locked -p hermet-guide-render)"),
        "{out}"
    );
    let page = "guide/part3-handlers/3-6-connect-tcp/index.html";
    assert!(
        build_job.join(".hermet/public").join(page).is_file(),
        "{out}"
    );
    assert!(
        build_job.join(".hermet/build-record.json").is_file(),
        "{out}"
    );

    // What the workflow uploads: these three paths, and nothing else
    let uploaded = ["build", ".hermet/public", ".hermet/build-record.json"];
    let hand_over = |to: &Path, what: &[&str]| {
        for path in what {
            fs::create_dir_all(to.join(path).parent().unwrap()).unwrap();
            copy(&build_job.join(path), &to.join(path));
        }
    };

    // The deploy job: a clean checkout, the three artifacts, and the token
    let (deploy_job, _) = guide_checkout("deploy");
    assert!(
        !deploy_job.join("build").exists() && !deploy_job.join(".hermet").exists(),
        "a clean checkout has nothing built"
    );
    hand_over(&deploy_job, &uploaded);
    let mock = Mock::start();
    let (code, out) = hermet(&["deploy", "--no-build"], &deploy_job, true, &mock);
    assert_eq!(code, Some(0), "{out}");
    let script = "/accounts/guideaccount/workers/scripts/hermet-guide";
    assert_eq!(
        mock.writes(),
        [
            format!("POST {script}/assets-upload-session"),
            format!("PUT {script}"),
            format!("PUT {script}/schedules")
        ],
        "{out}"
    );
    assert!(
        mock.body_of(&format!("POST {script}/assets-upload-session"))
            .contains(&format!("/{page}")),
        "the generated page is in the list of public files"
    );
    // Nothing was built in the deploy job (the render package was not run there)
    assert!(
        !out.contains("rendering natively")
            && out.contains("--no-build: skipping the build and static generation"),
        "{out}"
    );

    // The two artifacts the workflow uploaded before, without the build record: nothing is sent, not even a read
    let (old_upload, _) = guide_checkout("no-record");
    hand_over(&old_upload, &uploaded[..2]);
    let mock = Mock::start();
    let (code, out) = hermet(&["deploy", "--no-build"], &old_upload, true, &mock);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("there is no build record") && out.contains("No Cloudflare API was called"),
        "{out}"
    );
    assert_eq!(mock.requests(), Vec::<String>::new());

    for dir in [build_job, deploy_job, old_upload] {
        let _ = fs::remove_dir_all(dir);
    }
}

/// The shop sample across two jobs, as docs/ci-examples/deploy-shop.yml runs it, for its two modes, without touching
/// production: `hermet build --mode <mode>` with no token, then a clean copy that receives only the three uploaded paths
/// and `hermet deploy --no-build --mode <mode>` against the mock API. Each mode's Worker, account and storage are the
/// ones its function in cloudflare.rs gives (mode dev reads them from the variables tools/dev-env.sh prints).
#[test]
fn the_shop_is_built_without_a_token_and_deployed_from_a_clean_checkout_in_each_mode() {
    if !real_tools() {
        return;
    }
    let dev_vars = [
        ("SHOP_DEV_NAME", "alice"),
        ("SHOP_DEV_DB_ID", "11111111-2222-3333-4444-555555555555"),
        ("SHOP_DEV_SESSIONS_ID", "abcdefabcdefabcdefabcdefabcdefab"),
    ];
    let (build_job, repo) = sample_checkout("shop", "build", &[], None);
    let hermet = |args: &[&str], dir: &Path, token: bool, mock: &Mock| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hermet"));
        if token {
            c.env("CLOUDFLARE_API_TOKEN", "hermet-test-account-token")
                .env("CLOUDFLARE_ACCOUNT_ID", "shopaccount");
        } else {
            c.env_remove("CLOUDFLARE_API_TOKEN")
                .env_remove("CLOUDFLARE_ACCOUNT_ID");
        }
        for (k, v) in dev_vars {
            c.env(k, v);
        }
        let out = c
            .args(args)
            .current_dir(dir)
            .env("HERMET_TEST_API_BASE", &mock.base)
            .env("CARGO_TARGET_DIR", repo.join("target"))
            .env_remove("HERMET_MODE")
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).to_string()
                + &String::from_utf8_lossy(&out.stderr),
        )
    };
    let uploaded = ["build", ".hermet/public", ".hermet/build-record.json"];
    // (mode, Worker, D1 and KV IDs it connects to, whether it has the cron)
    let cases = [
        (
            "default",
            "hermet-shop-step1",
            [
                "67980f48-3074-4e93-a843-8420f99533bd",
                "1420c334f0f44c22ab44ba903e30a55a",
            ],
            true,
        ),
        (
            "dev",
            "hermet-shop-dev-alice",
            [dev_vars[1].1, dev_vars[2].1],
            false,
        ),
    ];
    for (mode, worker, ids, cron) in cases {
        let mock = Mock::start();
        let (code, out) = hermet(&["build", "--mode", mode], &build_job, false, &mock);
        assert_eq!(code, Some(0), "{mode}: {out}");
        assert_eq!(
            mock.requests(),
            Vec::<String>::new(),
            "{mode}: hermet build called the API"
        );
        // The build in cloudflare.rs (the island bundle) is the one that ran
        assert!(
            out.contains("worker-build --release --features island-bundle"),
            "{mode}: {out}"
        );

        let (deploy_job, _) = sample_checkout("shop", &format!("deploy-{mode}"), &[], None);
        for path in uploaded {
            fs::create_dir_all(deploy_job.join(path).parent().unwrap()).unwrap();
            copy(&build_job.join(path), &deploy_job.join(path));
        }
        let mock = Mock::start();
        let (code, out) = hermet(
            &["deploy", "--no-build", "--mode", mode],
            &deploy_job,
            true,
            &mock,
        );
        assert_eq!(code, Some(0), "{mode}: {out}");
        let script = format!("/accounts/shopaccount/workers/scripts/{worker}");
        assert_eq!(
            mock.writes(),
            [
                format!("POST {script}/assets-upload-session"),
                format!("PUT {script}"),
                format!("PUT {script}/schedules"),
                format!("POST {script}/subdomain")
            ],
            "{mode}: {out}"
        );
        let upload = mock.body_of(&format!("PUT {script}"));
        for id in ids {
            assert!(
                upload.contains(id),
                "{mode}: storage {id} is not in the upload: {upload}"
            );
        }
        let schedules = mock.body_of(&format!("PUT {script}/schedules"));
        assert_eq!(schedules.contains("* * * * *"), cron, "{mode}: {schedules}");
        let _ = fs::remove_dir_all(deploy_job);
    }
    let _ = fs::remove_dir_all(build_job);
}

/// A PATH with the Rust tools (and `extra`) only: no node, npx or wrangler. The folder is removed when the value is dropped.
struct RustOnlyPath(PathBuf, std::ffi::OsString);

impl RustOnlyPath {
    fn new(tag: &str, extra: &[(&str, &str)]) -> Self {
        let tools = std::env::temp_dir().join(format!(
            "hermet-deploy-rust-tools-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tools);
        fs::create_dir_all(&tools).unwrap();
        let found = |tool: &str| {
            String::from_utf8_lossy(
                &Command::new("sh")
                    .arg("-c")
                    .arg(format!("command -v {tool}"))
                    .output()
                    .unwrap()
                    .stdout,
            )
            .trim()
            .to_string()
        };
        for tool in ["cargo", "rustc", "rustup", "worker-build"] {
            let at = found(tool);
            assert!(!at.is_empty(), "test setup: {tool} is not on PATH");
            std::os::unix::fs::symlink(&at, tools.join(tool)).unwrap();
        }
        for (name, at) in extra {
            std::os::unix::fs::symlink(at, tools.join(name)).unwrap();
        }
        let path = std::env::join_paths([
            tools.clone(),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
        ])
        .unwrap();
        let has_node = Command::new("sh")
            .arg("-c")
            .arg("command -v node || command -v npx || command -v wrangler")
            .env("PATH", &path)
            .status()
            .unwrap()
            .success();
        assert!(
            !has_node,
            "test setup: /usr/bin or /bin has node, npx or wrangler"
        );
        RustOnlyPath(tools, path)
    }
}

impl Drop for RustOnlyPath {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The standard build and deploy of static generation with the render program in the site's own package
/// (examples/prerender-worker; the form with a package of its own, examples/guide, is the guide test above, also run with no
/// Node.js or Wrangler on PATH):
/// - `hermet build` with no Node.js, npx or Wrangler on PATH and no Cloudflare token completes, calling no API, and leaves
///   the generated HTML, `_headers`, and the build record; for prerender-worker also the Client Island's JS, which the page
///   loads with the integrity the page's CSP allows;
/// - a clean copy receives only what the deploy workflow hands over (the Worker's folder, `.hermet/public`, the build
///   record) and `hermet deploy --no-build` sends the generated page and the Worker to the mock API.
#[test]
fn static_generation_needs_no_node_wrangler_or_token_and_its_output_deploys() {
    if !real_tools() {
        return;
    }
    let path = RustOnlyPath::new("native", &[]);
    let uploaded = ["build", ".hermet/public", ".hermet/build-record.json"];
    // The sample, extra files of the checkout, its workspace member, Worker name, a generated page
    let (sample, extra, member, worker, page): (&str, &[&str], Option<&str>, &str, &str) = (
        "prerender-worker",
        &[],
        None,
        "hermet-prerender-worker",
        "notes/hello/index.html",
    );
    {
        let (build_job, repo) = sample_checkout(sample, "native-build", extra, member);
        let hermet = |args: &[&str], dir: &Path, token: bool, mock: &Mock| {
            let mut c = Command::new(env!("CARGO_BIN_EXE_hermet"));
            if token {
                c.env("CLOUDFLARE_API_TOKEN", "hermet-test-account-token")
                    .env("CLOUDFLARE_ACCOUNT_ID", "nativeaccount");
            } else {
                c.env_remove("CLOUDFLARE_API_TOKEN")
                    .env_remove("CLOUDFLARE_ACCOUNT_ID");
            }
            let out = c
                .args(args)
                .current_dir(dir)
                .env("PATH", &path.1)
                .env("HERMET_TEST_API_BASE", &mock.base)
                .env("CARGO_TARGET_DIR", repo.join("target"))
                .env_remove("HERMET_MODE")
                .output()
                .unwrap();
            (
                out.status.code(),
                String::from_utf8_lossy(&out.stdout).to_string()
                    + &String::from_utf8_lossy(&out.stderr),
            )
        };

        let mock = Mock::start();
        let (code, out) = hermet(&["build"], &build_job, false, &mock);
        assert_eq!(code, Some(0), "{sample}: {out}");
        assert_eq!(
            mock.requests(),
            Vec::<String>::new(),
            "{sample}: hermet build called the API"
        );
        assert!(
            out.contains("rendering natively (cargo run --locked -p "),
            "{sample}: {out}"
        );
        let public = build_job.join(".hermet/public");
        let html = fs::read_to_string(public.join(page))
            .unwrap_or_else(|e| panic!("{sample}: no generated page ({e}): {out}"));
        let headers = fs::read_to_string(public.join("_headers")).unwrap();
        let url = format!("/{}", page.trim_end_matches("index.html"));
        assert!(
            headers.lines().any(|l| l == url),
            "{sample}: no _headers rule for {url}: {headers}"
        );
        let record = fs::read_to_string(build_job.join(".hermet/build-record.json"))
            .expect("the build record");
        assert!(
            record.contains(&format!("\"/{page}\"")) && record.contains("\"mode\":\"default\""),
            "{sample}: {record}"
        );
        if sample == "prerender-worker" {
            // The Client Island: its JS is in the public directory, the page loads it, and the page's CSP allows it
            let js = html
                .split("<script type=\"module\" src=\"")
                .nth(1)
                .and_then(|r| r.split('"').next())
                .expect("the page loads the Client Island's JS");
            assert!(
                js.starts_with("/assets/greet.")
                    && public.join(js.trim_start_matches('/')).is_file(),
                "{js}"
            );
            let integrity = html
                .split("integrity=\"")
                .nth(1)
                .and_then(|r| r.split('"').next())
                .unwrap();
            let file_hash = format!(
                "sha256-{}",
                hermet_syntax::base64(&hermet_syntax::sha256(
                    &fs::read(public.join(js.trim_start_matches('/'))).unwrap()
                ))
            );
            assert_eq!(integrity, file_hash, "the integrity is the JS file's hash");
            let csp = headers
                .split(&format!("{url}\n"))
                .nth(1)
                .and_then(|r| {
                    r.lines()
                        .find(|l| l.trim_start().starts_with("content-security-policy:"))
                })
                .unwrap();
            assert!(csp.contains(&format!("script-src '{integrity}'")), "{csp}");
            assert!(html.contains("<x-greet>"), "{html}");
            assert!(
                record.contains(&format!("\"{js}\"")),
                "the JS is in the build record: {record}"
            );
        }

        // The deploy job: a clean checkout, the three uploaded paths, and the token
        let (deploy_job, _) = sample_checkout(sample, "native-deploy", extra, member);
        for p in uploaded {
            fs::create_dir_all(deploy_job.join(p).parent().unwrap()).unwrap();
            copy(&build_job.join(p), &deploy_job.join(p));
        }
        let mock = Mock::start();
        let (code, out) = hermet(&["deploy", "--no-build"], &deploy_job, true, &mock);
        assert_eq!(code, Some(0), "{sample}: {out}");
        assert!(
            !out.contains("rendering natively") && !out.contains("Build: worker-build"),
            "{sample}: nothing is built in the deploy job: {out}"
        );
        let script = format!("/accounts/nativeaccount/workers/scripts/{worker}");
        assert_eq!(
            mock.writes(),
            [
                format!("POST {script}/assets-upload-session"),
                format!("PUT {script}"),
                format!("PUT {script}/schedules")
            ],
            "{sample}: {out}"
        );
        assert!(
            mock.body_of(&format!("POST {script}/assets-upload-session"))
                .contains(&format!("\"/{page}\"")),
            "{sample}: the generated page is sent"
        );
        for dir in [build_job, deploy_job] {
            let _ = fs::remove_dir_all(dir);
        }
    }
}
