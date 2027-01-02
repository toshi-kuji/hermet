//! The check of the manifest (#398): the Worker a build has just made is started once in `workerd`, and its Shared Renderer is
//! asked one internal path, before the build record is written.
//!
//! A site's manifest (`App::new()…`) is built when the Worker gets its first request, and the checks it makes (a route
//! declared twice, a page whose language is missing, …) stop it there. `cargo build` and `hermet check --full` compile the
//! code without running it, so before this check such a mistake was found by the first request in production.
//!
//! - Only the Shared Renderer is started, through its named entrypoint: the Gate's middleware does not run, and no page, Load,
//!   form or API is called. The Worker has one binding, the value of the check; no storage, no secret and no network
//!   (its outbound requests go to a network service that allows nothing). It runs with the mode's compatibility date and
//!   flags, from the exact files the build record is about to describe.
//! - The answer counts only when it is the value this check made: a random value given to this `workerd` in its
//!   configuration, never in the request. A server that is not this `workerd` cannot give it.
//! - On Unix the socket is opened here and handed to `workerd` (`--socket-fd`): no other process can hold the port, and
//!   the request cannot reach one.
//! - Whether the Worker can answer is read from its Wasm before anything is started (the custom section the runtime
//!   writes, [`hermet_syntax::MANIFEST_CHECK_SECTION`]). A Worker built with a Hermet that has no check is told apart that
//!   way, not by its not answering: a Worker that can answer and does not is a failure of the check.
//! - The answer is the first response: a redirect is not followed, and is a failure of the check.
//! - Each check runs in a folder of its own, made for it under `.hermet/manifest-check/` (two builds of one site at the
//!   same time, as `hermet dev` rebuilding while `hermet build` runs, do not share files). `workerd` is stopped and that
//!   folder removed whatever the outcome; the other checks' folders are left as they are.

use std::{
    collections::BTreeMap,
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Stdio},
    time::{Duration, Instant},
};

use hermet_build::{credentials, target};

use crate::{deploy::Module, dev::capnp_string, workerd};

/// Where the checks' `workerd` run, relative to the site folder: each in a folder of its own inside it, removed when the
/// check ends (and this one too, once it is empty).
pub(crate) const FOLDER: &str = ".hermet/manifest-check";

/// How long the Worker has to answer, from the start of `workerd`.
const TIMEOUT: Duration = Duration::from_secs(60);

/// What a built Worker says it answers, as its manifest has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Paths {
    /// The pages it renders (`/docs/{slug}`)
    pub(crate) pages: Vec<String>,
    /// Everything else, with the method (`GET:/api/users`)
    pub(crate) endpoints: Vec<String>,
    /// Whether any of them lets in only whom a Cloudflare Access application does (`cloudflare_access`)
    pub(crate) access: bool,
}

/// What the check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The Worker answered with this check's value: its manifest was completed
    /// `paths`: what it answers. `None`: it does not say, as it was built with a Hermet older than the lists
    Passed {
        sessions: bool,
        paths: Option<Paths>,
    },
    /// The Worker's Wasm has no answer to the check, or to an older version of it: it was built with an older Hermet
    Unsupported,
    /// The site's manifest stopped (a panic while it was being built): the message, as the Worker printed it
    Stopped(String),
    /// The check could not be made, or the answer was not the one asked for: why
    Failed(String),
}

/// What the check starts: the Worker's files, its main module and the mode's compatibility settings.
pub(crate) struct Site<'a> {
    pub(crate) modules: &'a BTreeMap<String, Module>,
    pub(crate) main_module: &'a str,
    pub(crate) compatibility_date: &'a str,
    pub(crate) compatibility_flags: Vec<String>,
}

impl<'a> Site<'a> {
    /// The built Worker (`modules`, `main_module`) of the mode `me`.
    pub(crate) fn of(
        me: &'a target::Resolved,
        modules: &'a BTreeMap<String, Module>,
        main_module: &'a str,
    ) -> Result<Site<'a>, String> {
        let compatibility_date = me
            .table
            .get("compatibility_date")
            .and_then(|v| v.as_str())
            .ok_or("compatibility_date is not set")?;
        let compatibility_flags = me
            .table
            .get("compatibility_flags")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|f| f.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        Ok(Site {
            modules,
            main_module,
            compatibility_date,
            compatibility_flags,
        })
    }
}

/// Runs the check of the site in `dir` with the `workerd` Hermet uses (`HERMET_WORKERD_BIN`, or the pinned one).
pub(crate) fn check(dir: &Path, site: &Site, workerd: &crate::workerd::Checked) -> Outcome {
    if let Some(outcome) = cannot_answer(site.modules) {
        return outcome;
    }
    match workerd.binary() {
        Ok(bin) => run(&bin, &dir.join(FOLDER), site, TIMEOUT),
        Err(why) => Outcome::Failed(format!(
            "workerd, which runs the check, is not available ({why})"
        )),
    }
}

/// `Some` when the Worker's files say that it cannot be asked: it has no answer to the check, or one this `hermet` does
/// not know. Read from the Wasm, before anything is started.
fn cannot_answer(modules: &BTreeMap<String, Module>) -> Option<Outcome> {
    let mut wasm = false;
    let mut version = None;
    for (name, module) in modules.iter().filter(|(name, _)| name.ends_with(".wasm")) {
        wasm = true;
        match target::manifest_check_in_wasm(&module.bytes) {
            Ok(None) => {}
            Ok(Some(found)) if version.is_some_and(|v| v != found) => {
                return Some(Outcome::Failed(format!(
                    "the Worker's Wasm files answer two versions of the check ({name})"
                )))
            }
            Ok(Some(found)) => version = Some(found),
            Err(why) => return Some(Outcome::Failed(format!("{why} ({name})"))),
        }
    }
    match version {
        _ if !wasm => Some(Outcome::Failed("the built Worker has no Wasm file, and a Worker built with Hermet has one".to_string())),
        None => Some(Outcome::Unsupported),
        // An older version of the check: a Worker built with an older Hermet, as one without the check
        Some(v) if v < hermet_syntax::MANIFEST_CHECK_VERSION => Some(Outcome::Unsupported),
        Some(v) if v != hermet_syntax::MANIFEST_CHECK_VERSION => Some(Outcome::Failed(format!(
            "the built Worker answers version {v} of the check, and this hermet asks version {} (the site's hermet crate is newer than this command: install the hermet of the site's version)",
            hermet_syntax::MANIFEST_CHECK_VERSION
        ))),
        Some(_) => None,
    }
}

/// Starts `bin` (a `workerd`) with the Worker of `site` in a folder of its own inside `base`, asks the check's path once
/// and stops it. That folder is removed at the end, and `base` too when nothing else is in it.
pub(crate) fn run(bin: &Path, base: &Path, site: &Site, timeout: Duration) -> Outcome {
    let folder = match own_folder(base) {
        Ok(folder) => folder,
        Err(why) => return Outcome::Failed(why),
    };
    let outcome = run_in(bin, &folder, site, timeout);
    if let Err(e) = fs::remove_dir_all(&folder) {
        println!(
            "Note: cannot remove {} ({e}); nothing in it is used again",
            folder.display()
        );
    }
    // Only when it is empty: another check may be running in it
    let _ = fs::remove_dir(base);
    outcome
}

/// A new folder inside `base`, made for one check: its name is random, and it is created only if nothing has that name
/// (so no two checks get the same one). `base` is made when it is missing, again when another check removed it meanwhile.
fn own_folder(base: &Path) -> Result<PathBuf, String> {
    let mut last = String::new();
    for _ in 0..8 {
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes)
            .map_err(|e| format!("the operating system gave no random bytes ({e})"))?;
        let folder = base.join(bytes.iter().map(|b| format!("{b:02x}")).collect::<String>());
        match fs::create_dir_all(base).and_then(|_| fs::create_dir(&folder)) {
            Ok(()) => return Ok(folder),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::NotFound
                ) =>
            {
                last = e.to_string()
            }
            Err(e) => return Err(format!("cannot make a folder in {} ({e})", base.display())),
        }
    }
    Err(format!(
        "cannot make a folder in {} ({last})",
        base.display()
    ))
}

fn run_in(bin: &Path, folder: &Path, site: &Site, timeout: Duration) -> Outcome {
    let value = match value() {
        Ok(value) => value,
        Err(why) => return Outcome::Failed(why),
    };
    // The socket is opened here. On Unix workerd is given it as it is; elsewhere it is closed again just before workerd
    // opens the same address
    let listener = match TcpListener::bind(("127.0.0.1", 0)) {
        Ok(listener) => listener,
        Err(e) => return Outcome::Failed(format!("cannot open a local port ({e})")),
    };
    let port = match listener.local_addr() {
        Ok(addr) => addr.port(),
        Err(e) => return Outcome::Failed(format!("cannot open a local port ({e})")),
    };
    let log = folder.join("workerd.log");
    let prepared = (|| -> Result<std::fs::File, String> {
        let io = |what: String| move |e: std::io::Error| format!("{what} ({e})");
        for (name, module) in site.modules {
            let file = folder.join("worker").join(name);
            fs::create_dir_all(file.parent().unwrap())
                .and_then(|_| fs::write(&file, &module.bytes))
                .map_err(io(format!("cannot write {}", file.display())))?;
        }
        let config = config(site, &value, port)?;
        fs::write(folder.join("config.capnp"), config).map_err(io(format!(
            "cannot write {}",
            folder.join("config.capnp").display()
        )))?;
        fs::File::create(&log).map_err(io(format!("cannot write {}", log.display())))
    })();
    let log_file = match prepared {
        Ok(file) => file,
        Err(why) => return Outcome::Failed(why),
    };
    let mut child = match start(bin, folder, listener, log_file) {
        Ok(child) => child,
        Err(why) => return Outcome::Failed(why),
    };
    let answer = ask(port, timeout);
    // workerd is stopped before its log is read, so that everything it wrote is in the file
    let _ = child.kill();
    let ended = match child.wait() {
        Ok(status) => status,
        Err(e) => return Outcome::Failed(format!("cannot confirm that workerd stopped ({e})")),
    };
    let log = fs::read_to_string(&log).unwrap_or_default();
    match answer {
        Ok((200, body, sessions, paths)) if body == value => {
            return Outcome::Passed { sessions, paths }
        }
        _ => {}
    }
    if let Some(message) = panic_message(&log) {
        return Outcome::Stopped(message);
    }
    let why = match answer {
        Ok((200, ..)) => {
            "the Worker answered the check with a value that is not the one this check gave it"
                .to_string()
        }
        Ok((status, ..)) => format!("the Worker answered the check with status {status}, not 200"),
        Err(Asked::Timeout) => format!(
            "the Worker did not answer within {} seconds",
            timeout.as_secs()
        ),
        Err(Asked::Other(e)) => match ended {
            // Ended before the check stopped it
            status if !status_is_kill(&status) => {
                format!("workerd ended ({status}) before the Worker answered")
            }
            _ => format!("the request to the Worker failed ({e})"),
        },
    };
    Outcome::Failed(with_log(why, &log))
}

/// A random value, as hex: what the Worker is to answer.
fn value() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|e| format!("the operating system gave no random bytes ({e})"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The configuration of the check's `workerd`: the Worker alone, its Shared Renderer on the socket `check`.
fn config(site: &Site, value: &str, port: u16) -> Result<String, String> {
    let q = capnp_string;
    // The main module first: workerd starts the Worker from the first module
    let mut modules = crate::dev::module_line(site.main_module)?;
    for name in site.modules.keys().filter(|n| *n != site.main_module) {
        modules.push_str(&crate::dev::module_line(name)?);
    }
    let flags: Vec<String> = site.compatibility_flags.iter().map(|f| q(f)).collect();
    Ok(format!(
        "# Written by hermet for the check of the manifest. Removed when the check ends.\n\
using Workerd = import \"/workerd/workerd.capnp\";\n\n\
const config :Workerd.Config = (\n  services = [\n    (name = \"site\", worker = .site),\n    (name = \"none\", network = (allow = [])),\n  ],\n  sockets = [\n    (name = \"check\", address = {address}, http = (), service = (name = \"site\", entrypoint = \"SharedRenderer\")),\n  ],\n  extensions = [(modules = [(name = \"cloudflare-internal:email\", internal = true, esModule = {email_message})])],\n);\n\n\
const site :Workerd.Worker = (\n  modules = [\n{modules}  ],\n  compatibilityDate = {date},\n  compatibilityFlags = [{flags}],\n  bindings = [\n    (name = {binding}, text = {value}),\n  ],\n  globalOutbound = \"none\",\n);\n",
        address = q(&format!("127.0.0.1:{port}")),
        date = q(site.compatibility_date),
        flags = flags.join(", "),
        // workerd has cloudflare:email and not the module that one imports: without a stand-in for it, a Worker whose
        // code names EmailMessage does not start
        email_message = q(crate::dev::EMAIL_MESSAGE_JS),
        binding = q(hermet_syntax::MANIFEST_CHECK_BINDING),
        value = q(value),
    ))
}

/// Starts `workerd`, writing what it prints to `log`.
fn start(bin: &Path, folder: &Path, listener: TcpListener, log: fs::File) -> Result<Child, String> {
    let mut command = credentials::command(bin);
    command
        .args(["serve", "config.capnp"])
        .current_dir(folder)
        .stdin(Stdio::null());
    let err = log
        .try_clone()
        .map_err(|e| format!("cannot write the log of workerd ({e})"))?;
    command.stdout(log).stderr(err);
    crate::dev::stop_with_parent(&mut command);
    workerd::spawn_with_socket(&mut command, "check", listener)
        .map_err(|e| format!("cannot start {} ({e})", bin.display()))
}

enum Asked {
    Timeout,
    Other(String),
}

/// The status, the body, whether to provision a session key, and what the Worker answers, if it says.
type Answer = (u16, String, bool, Option<Paths>);

/// One GET of the check's path.
fn ask(port: u16, timeout: Duration) -> Result<Answer, Asked> {
    // The first response is the answer: a redirect would make the client ask another address, which is not the Worker
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
        .map_err(|e| Asked::Other(format!("cannot set up the HTTP client: {e}")))?;
    let url = format!(
        "http://127.0.0.1:{port}{}",
        hermet_syntax::MANIFEST_CHECK_PATH
    );
    // Elsewhere than on Unix workerd opens the port itself, a moment after it starts: until then the connection is refused
    let deadline = Instant::now() + timeout;
    loop {
        match client.get(&url).send().and_then(|r| {
            let status = r.status().as_u16();
            // Older Workers omit this header. Keep making their first key, as before.
            let sessions = !r
                .headers()
                .get(hermet_syntax::MANIFEST_CHECK_SESSIONS_HEADER)
                .is_some_and(|v| v == "0");
            let list = |header: &str| {
                r.headers()
                    .get(header)
                    .and_then(|v| v.to_str().ok())
                    .map(|v| {
                        v.split_ascii_whitespace()
                            .map(str::to_string)
                            .collect::<Vec<_>>()
                    })
            };
            let paths = list(hermet_syntax::MANIFEST_CHECK_PAGES_HEADER)
                .zip(list(hermet_syntax::MANIFEST_CHECK_ENDPOINTS_HEADER))
                .map(|(pages, endpoints)| Paths {
                    pages,
                    endpoints,
                    access: r
                        .headers()
                        .contains_key(hermet_syntax::MANIFEST_CHECK_ACCESS_HEADER),
                });
            r.text().map(|body| (status, body, sessions, paths))
        }) {
            Ok(answer) => return Ok(answer),
            Err(e) if e.is_timeout() => return Err(Asked::Timeout),
            Err(e) if cfg!(not(unix)) && e.is_connect() && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(Asked::Other(e.to_string())),
        }
    }
}

fn status_is_kill(status: &std::process::ExitStatus) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal() == Some(9)
    }
    #[cfg(not(unix))]
    {
        let _ = status;
        false
    }
}

/// What a Rust panic printed in the log, without the stack: `file:line:column: message`.
fn panic_message(log: &str) -> Option<String> {
    let start = log.find("panicked at ")? + "panicked at ".len();
    let rest = &log[start..];
    // The message ends where the stack starts (`at …` lines, or `Stack:`), or at a blank line
    let lines: Vec<&str> = rest
        .lines()
        .take_while(|l| {
            !l.trim().is_empty()
                && !l.trim_start().starts_with("at ")
                && !l.trim_start().starts_with("Stack")
        })
        .take(20)
        .collect();
    Some(lines.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" "))
}

/// `why`, with the last lines `workerd` printed.
fn with_log(why: String, log: &str) -> String {
    let lines: Vec<&str> = log.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return why;
    }
    let mut out = why;
    out.push_str(". workerd printed:");
    for line in &lines[lines.len().saturating_sub(20)..] {
        out.push_str("\n    ");
        out.push_str(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Wasm file with the custom sections `sections` (name, contents) and nothing else.
    fn wasm(sections: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = b"\0asm\x01\0\0\0".to_vec();
        for (name, content) in sections {
            let body = [&[name.len() as u8][..], name.as_bytes(), content].concat();
            out.push(0);
            out.push(body.len() as u8);
            out.extend(body);
        }
        out
    }

    fn modules(wasm: Vec<u8>) -> BTreeMap<String, Module> {
        BTreeMap::from([
            (
                "index.js".to_string(),
                Module {
                    bytes: b"export default {}".to_vec(),
                    mime: "application/javascript+module",
                },
            ),
            (
                "index_bg.wasm".to_string(),
                Module {
                    bytes: wasm,
                    mime: "application/wasm",
                },
            ),
        ])
    }

    fn answering() -> BTreeMap<String, Module> {
        modules(wasm(&[(
            hermet_syntax::MANIFEST_CHECK_SECTION,
            &[hermet_syntax::MANIFEST_CHECK_VERSION],
        )]))
    }

    fn site(modules: &BTreeMap<String, Module>) -> Site<'_> {
        Site {
            modules,
            main_module: "index.js",
            compatibility_date: "2026-11-13",
            compatibility_flags: vec!["nodejs_compat".to_string()],
        }
    }

    #[test]
    #[ignore = "requires a real workerd, set HERMET_WORKERD_BIN or use the pinned download"]
    fn real_workerd_releases_the_workspace() {
        let bin = crate::workerd::binary().unwrap();
        let base = std::env::temp_dir().join(format!("hermet check {}", value().unwrap()));
        let mut modules = answering();
        modules.get_mut("index.js").unwrap().bytes = br#"
            import { WorkerEntrypoint } from "cloudflare:workers";
            export class SharedRenderer extends WorkerEntrypoint {
                fetch() { return new Response(this.env.HERMET_MANIFEST_CHECK); }
            }
        "#
        .to_vec();
        for _ in 0..2 {
            assert_eq!(
                run(&bin, &base, &site(&modules), Duration::from_secs(10)),
                Outcome::Passed {
                    sessions: true,
                    paths: None
                }
            );
            assert!(!base.exists(), "the check left files in {}", base.display());
        }
    }

    // Use the same setup on Windows, where the Unix socket fixture is unavailable.
    #[test]
    fn a_failed_launch_removes_only_its_own_workspace() {
        let base = std::env::temp_dir().join(format!("hermet check {}", value().unwrap()));
        let other = own_folder(&base).unwrap();
        fs::write(other.join("keep"), b"other").unwrap();
        let result = run(
            &base.join("missing-workerd"),
            &base,
            &site(&answering()),
            Duration::from_secs(5),
        );
        assert!(matches!(result, Outcome::Failed(ref message) if message.contains("cannot start")));
        assert_eq!(fs::read_dir(&base).unwrap().count(), 1);
        assert_eq!(fs::read(other.join("keep")).unwrap(), b"other");
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn what_the_wasm_says_decides_whether_the_worker_is_asked() {
        assert_eq!(cannot_answer(&answering()), None);
        // Built with a Hermet older than the check: told apart from its files, before anything is started
        assert_eq!(
            cannot_answer(&modules(wasm(&[("producers", b"x")]))),
            Some(Outcome::Unsupported)
        );
        // Version 1 was asked of the entry point under its old name, Renderer (#318): that Worker has no SharedRenderer
        assert_eq!(
            cannot_answer(&modules(wasm(&[(
                hermet_syntax::MANIFEST_CHECK_SECTION,
                &[1]
            )]))),
            Some(Outcome::Unsupported)
        );
        let failed = |m| matches!(cannot_answer(&m), Some(Outcome::Failed(_)));
        assert!(
            failed(modules(wasm(&[(
                hermet_syntax::MANIFEST_CHECK_SECTION,
                &[hermet_syntax::MANIFEST_CHECK_VERSION + 1]
            )]))),
            "a version this hermet does not ask"
        );
        assert!(failed(modules(wasm(&[(
            hermet_syntax::MANIFEST_CHECK_SECTION,
            &[hermet_syntax::MANIFEST_CHECK_VERSION; 2]
        )]))));
        assert!(failed(modules(b"not wasm".to_vec())));
        assert!(
            failed(BTreeMap::from([(
                "index.js".to_string(),
                Module {
                    bytes: b"export default {}".to_vec(),
                    mime: "application/javascript+module"
                }
            )])),
            "no Wasm at all"
        );
    }

    #[test]
    fn the_configuration_has_the_shared_renderer_and_nothing_else() {
        let modules = answering();
        let text = config(&site(&modules), "abc", 4242).unwrap();
        assert!(
            text.contains("service = (name = \"site\", entrypoint = \"SharedRenderer\")"),
            "{text}"
        );
        assert!(text.contains("address = \"127.0.0.1:4242\""));
        // The main module first; the one binding is the value; outbound requests go to a network that allows nothing
        assert!(text.find("worker/index.js").unwrap() < text.find("worker/index_bg.wasm").unwrap());
        // Two services, one socket (and the service it names), two modules, one binding, and the stand-in for the module
        // that cloudflare:email imports
        assert_eq!(text.matches("(name = ").count(), 8, "{text}");
        assert!(text.contains("(name = \"cloudflare-internal:email\", internal = true, esModule = \"// hermet dev: the EmailMessage"), "{text}");
        assert!(text.contains("(name = \"HERMET_MANIFEST_CHECK\", text = \"abc\")"));
        assert!(
            text.contains("(name = \"none\", network = (allow = []))")
                && text.contains("globalOutbound = \"none\"")
        );
        assert!(
            text.contains("compatibilityDate = \"2026-11-13\"")
                && text.contains("compatibilityFlags = [\"nodejs_compat\"]")
        );
        assert_ne!(value().unwrap(), value().unwrap());
    }

    #[test]
    fn the_panic_message_without_the_stack() {
        let log = "workerd/io/worker.c++:1: info\npanicked at src/manifest.rs:3:5:\npage path /a has the same shape as /a\n    at __wbg_new (worker/index_bg.js:1:2)\n";
        assert_eq!(
            panic_message(log).as_deref(),
            Some("src/manifest.rs:3:5: page path /a has the same shape as /a")
        );
        assert_eq!(panic_message("nothing"), None);
    }

    /// A stand-in for workerd: a Node.js script that reads the configuration, takes the socket it is given and answers as `mode`
    /// says. What it saw (its pid, the configuration, the request) is kept in `out`.
    #[cfg(unix)]
    mod run {
        use super::*;
        use std::{os::unix::fs::PermissionsExt, path::PathBuf};

        const FAKE: &str = r#"const fs = require("node:fs");
const net = require("node:net");
const path = require("node:path");
const [mode, out, ...args] = process.argv.slice(2);
fs.writeFileSync(path.join(out, "pid"), String(process.pid));
const config = fs.readFileSync("config.capnp", "utf8");
fs.writeFileSync(path.join(out, "config.capnp"), config);
const value = config.match(/name = "HERMET_MANIFEST_CHECK", text = "([0-9a-f]+)"/)[1];
if (mode === "crash") {
  console.error("workerd: something went wrong");
  process.exit(3);
}
if (mode === "port") {
  console.error("workerd/server/server.c++: bind: Address already in use");
  process.exit(1);
}

function answer(conn, value) {
  const location = () => `location: ${fs.readFileSync(path.join(out, "target"), "utf8")}\r\n`;
  const [status, body, extra = ""] = {
    pass: [200, value],
    slow: [200, value],
    "no-sessions": [200, value, "x-hermet-sessions: 0\r\n"],
    wrong: [200, "0".repeat(32)],
    404: [404, "Not Found"],
  }[mode] ?? (["302", "307", "308"].includes(mode) ? [Number(mode), "", location()] : [500, "Internal Server Error"]);
  if (mode === "panic") console.error("panicked at src/manifest.rs:3:5:\npage path /a has the same shape as /a\n    at stack");
  conn.end(`HTTP/1.1 ${status} X\r\n${extra}content-length: ${body.length}\r\nconnection: close\r\n\r\n${body}`);
}

// Answers a request, and stays until it is stopped, as workerd does
const server = net.createServer((conn) => {
  let req = "";
  conn.on("data", (part) => {
    req += part;
    if (!req.includes("\r\n\r\n")) return;
    fs.writeFileSync(path.join(out, "request"), req);
    if (mode === "hang") return;
    if (mode !== "slow") return answer(conn, value);
    // Another check runs meanwhile: what this one was given must still be there
    setTimeout(() => {
      const there = fs.existsSync("config.capnp") && fs.existsSync(path.join("worker", "index_bg.wasm"));
      answer(conn, there ? value : "files-gone");
    }, 1500);
  });
});
server.listen({ fd: Number(args.find((arg) => arg.startsWith("--socket-fd=check=")).split("=")[2]) });
"#;

        struct Fake {
            root: PathBuf,
        }

        impl Fake {
            fn new(name: &str) -> Fake {
                let root = std::env::temp_dir().join(format!(
                    "hermet-manifest-check-{name}-{}",
                    std::process::id()
                ));
                let _ = fs::remove_dir_all(&root);
                fs::create_dir_all(root.join("out")).unwrap();
                Fake { root }
            }

            /// Runs the check with a workerd that behaves as `mode`.
            fn run(&self, mode: &str, timeout: Duration) -> Outcome {
                self.run_in(mode, timeout, &self.folder())
            }

            /// [`Fake::run`], with the checks' folder `base`.
            fn run_in(&self, mode: &str, timeout: Duration, base: &Path) -> Outcome {
                let bin = self.root.join(format!("workerd-{mode}"));
                // The mode and where to write go first: the check adds `serve config.capnp --socket-fd=…`
                let script = self.root.join("fake.cjs");
                fs::write(&script, FAKE).unwrap();
                fs::write(
                    &bin,
                    format!(
                        "#!/bin/sh\nexec node {} {mode} {} \"$@\"\n",
                        script.display(),
                        self.root.join("out").display()
                    ),
                )
                .unwrap();
                fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
                let modules = answering();
                run(&bin, base, &site(&modules), timeout)
            }

            fn folder(&self) -> PathBuf {
                self.root.join("site").join(FOLDER)
            }

            fn seen(&self, file: &str) -> String {
                fs::read_to_string(self.root.join("out").join(file)).unwrap_or_default()
            }

            /// workerd has ended and its folder is gone, whatever the outcome
            fn assert_cleaned_up(&self) {
                assert!(!self.folder().exists(), "the check's folder is left");
                let pid = self.seen("pid");
                assert!(!pid.is_empty());
                let alive = std::process::Command::new("kill")
                    .args(["-0", &pid])
                    .stderr(Stdio::null())
                    .status()
                    .unwrap()
                    .success();
                assert!(!alive, "workerd {pid} is still running");
            }
        }

        impl Drop for Fake {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.root);
            }
        }

        const LONG: Duration = Duration::from_secs(30);

        #[test]
        fn the_value_it_was_given_passes() {
            let fake = Fake::new("pass");
            assert_eq!(
                fake.run("pass", LONG),
                Outcome::Passed {
                    sessions: true,
                    paths: None
                }
            );
            assert_eq!(
                fake.run("no-sessions", LONG),
                Outcome::Passed {
                    sessions: false,
                    paths: None
                }
            );
            fake.assert_cleaned_up();
            // The value is in the configuration, never in the request
            let value = value_in(&fake.seen("config.capnp"));
            let request = fake.seen("request");
            assert!(
                request.starts_with(&format!(
                    "GET {} HTTP/1.1",
                    hermet_syntax::MANIFEST_CHECK_PATH
                )),
                "{request}"
            );
            assert!(!request.contains(&value), "{request}");
            // Each check makes its own value
            let first = value;
            assert_eq!(
                fake.run("pass", LONG),
                Outcome::Passed {
                    sessions: true,
                    paths: None
                }
            );
            assert_ne!(value_in(&fake.seen("config.capnp")), first);
        }

        #[test]
        fn another_answer_fails() {
            for mode in ["wrong", "404", "500"] {
                let fake = Fake::new(mode);
                let outcome = fake.run(mode, LONG);
                assert!(
                    matches!(&outcome, Outcome::Failed(why) if why.contains(if mode == "wrong" { "not the one this check gave it" } else { "status" })),
                    "{mode}: {outcome:?}"
                );
                fake.assert_cleaned_up();
            }
        }

        /// The answer is the first response. A redirect is not followed (its target gets no request), and fails
        #[test]
        fn a_redirect_is_not_followed() {
            let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = target.local_addr().unwrap().port();
            target.set_nonblocking(true).unwrap();
            for status in ["302", "307", "308"] {
                let fake = Fake::new(&format!("redirect-{status}"));
                fs::write(
                    fake.root.join("out/target"),
                    format!(
                        "http://127.0.0.1:{port}{}",
                        hermet_syntax::MANIFEST_CHECK_PATH
                    ),
                )
                .unwrap();
                let outcome = fake.run(status, LONG);
                assert!(
                    matches!(&outcome, Outcome::Failed(why) if why.contains(&format!("status {status}"))),
                    "{status}: {outcome:?}"
                );
                fake.assert_cleaned_up();
                assert!(
                    target.accept().is_err(),
                    "{status}: the redirect's target was asked"
                );
            }
        }

        /// Two checks of one site at the same time (`hermet dev` rebuilding while `hermet build` runs): each has a folder
        /// of its own, and the one that ends first removes only its own
        #[test]
        fn checks_at_the_same_time_keep_their_own_files() {
            let (slow, quick) = (Fake::new("overlap-slow"), Fake::new("overlap-quick"));
            let base = slow.folder();
            let slow_base = base.clone();
            let running = std::thread::spawn(move || {
                let outcome = slow.run_in("slow", LONG, &slow_base);
                (slow, outcome)
            });
            std::thread::sleep(Duration::from_millis(400));
            assert_eq!(
                fs::read_dir(&base).unwrap().count(),
                1,
                "the slow check has its folder"
            );
            assert_eq!(
                quick.run_in("pass", LONG, &base),
                Outcome::Passed {
                    sessions: true,
                    paths: None
                }
            );
            // The quick one is done and its folder gone; the slow one's is still there
            assert_eq!(fs::read_dir(&base).unwrap().count(), 1);
            let (slow, outcome) = running.join().unwrap();
            assert_eq!(
                outcome,
                Outcome::Passed {
                    sessions: true,
                    paths: None
                },
                "the slow check lost its files to the other one"
            );
            slow.assert_cleaned_up();
            assert!(!base.exists());
        }

        #[test]
        fn a_panic_of_the_manifest_stops_it() {
            let fake = Fake::new("panic");
            assert_eq!(
                fake.run("panic", LONG),
                Outcome::Stopped(
                    "src/manifest.rs:3:5: page path /a has the same shape as /a".to_string()
                )
            );
            fake.assert_cleaned_up();
        }

        #[test]
        fn a_workerd_that_ends_fails_with_what_it_printed() {
            for (mode, printed) in [
                ("crash", "something went wrong"),
                ("port", "Address already in use"),
            ] {
                let fake = Fake::new(mode);
                let outcome = fake.run(mode, LONG);
                assert!(
                    matches!(&outcome, Outcome::Failed(why) if why.contains("workerd ended") && why.contains(printed)),
                    "{mode}: {outcome:?}"
                );
                fake.assert_cleaned_up();
            }
        }

        #[test]
        fn no_answer_in_time_fails() {
            let fake = Fake::new("hang");
            let started = Instant::now();
            let outcome = fake.run("hang", Duration::from_secs(1));
            assert!(
                matches!(&outcome, Outcome::Failed(why) if why.contains("did not answer")),
                "{outcome:?}"
            );
            assert!(started.elapsed() < Duration::from_secs(10));
            fake.assert_cleaned_up();
        }

        /// A server left from an earlier check (or anything else listening on this machine) answers whatever it is
        /// asked; the check does not reach it, and its own workerd not answering is a failure
        #[test]
        fn a_server_left_running_cannot_pass_it() {
            let stale = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = stale.local_addr().unwrap().port();
            std::thread::spawn(move || {
                for conn in stale.incoming().flatten() {
                    let mut conn = conn;
                    let _ = std::io::Write::write_all(&mut conn, b"HTTP/1.1 200 OK\r\ncontent-length: 32\r\nconnection: close\r\n\r\n00000000000000000000000000000000");
                }
            });
            let fake = Fake::new("stale");
            let outcome = fake.run("crash", LONG);
            assert!(matches!(outcome, Outcome::Failed(_)), "{outcome:?}");
            assert!(!fake.seen("config.capnp").contains(&format!(":{port}\"")));
            fake.assert_cleaned_up();
        }

        #[test]
        fn a_missing_workerd_fails() {
            let modules = answering();
            let root = std::env::temp_dir().join(format!(
                "hermet-manifest-check-missing-{}",
                std::process::id()
            ));
            let outcome = run(
                &root.join("no-workerd"),
                &root.join(FOLDER),
                &site(&modules),
                LONG,
            );
            assert!(
                matches!(&outcome, Outcome::Failed(why) if why.contains("cannot start")),
                "{outcome:?}"
            );
            assert!(!root.join(FOLDER).exists());
            let _ = fs::remove_dir_all(&root);
        }

        /// The value in a configuration the check wrote
        fn value_in(config: &str) -> String {
            let start = config.find("text = \"").unwrap() + "text = \"".len();
            config[start..].split('"').next().unwrap().to_string()
        }
    }
}
