//! `hermet`: the Hermet CLI (Hermet CLI design doc).
//!
//! - `hermet new <project> [--template <name>]`: generates a project, the smallest site that runs or a template
//! - `hermet check [--deploy] [--mode <name>] [--format json] [--full]`: checks a site without compiling the site
//! - `hermet build [--mode <name>]`: builds one mode without a token, checks the manifest of the Worker it built, and
//!   writes the build record
//! - `hermet deploy [--mode <name>]`, `hermet secret put <KEY> [--mode <name>]`: publish directly via the Cloudflare REST API
//! - `hermet session-key add [--mode <name>]`, `hermet session-key remove <number> [--mode <name>]`: change the key the
//!   cookies of sessions are signed with, keeping the sessions there are (2026-12-13)
//! - `hermet d1 migrate <BINDING> [--mode <name>] [--plan]`: applies numbered SQL files to an existing D1 database, in order,
//!   and records each one in the same batch (2026-11-27)
//!
//! A site is configured in `cloudflare.rs` and only there: every command first stops a site that has no `cloudflare.rs`, or
//! has a Wrangler configuration file next to it ([`target::diagnose_config_files`]). The checks call the same `hermet-build`
//! diagnostics as the build (build.rs). A separate implementation would drift, so that check passes but the build fails.
//! The deploy target is a mode (`default` without `--mode`). Which modes are deployed from CI and which by hand is up to the site.
//!
//! Exit codes: 0 means no problems, 1 means problems found, 2 means bad arguments, unreadable files, and the like.

mod agents;
mod api;
mod assets;
mod codes;
mod config_runner;
mod d1;
mod deploy;
mod dev;
mod json;
mod manifest_check;
mod mime_table;
mod new;
#[cfg(test)]
mod overlap;
mod record;
mod site_version;
mod update;
mod worker_build;
mod workerd;

use std::{
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

use hermet_build::{credentials, diag::json_string, prerender, target, target::Build, Diagnostic, Severity};


const USAGE: &str = "Usage:
  hermet --version   (or -V)
      Print the version of hermet, then the workerd and the worker-build pinned in it (the versions it is tested
      with and downloads; not read from the executables that run, which HERMET_WORKERD_BIN or the build command can change)
  hermet new <project> [--template <name>] [--hermet-path <path to the Hermet repository>]
      Create a Hermet project in the new folder <project>: the smallest site that runs (one page at / that says
      Hello, Hermet!, with its layout and CSS), with the notes for AI coding agents in AGENTS.md
      <project> can be . for the current folder (mkdir my-site && cd my-site && git init && hermet new .): the
      project is then named after that folder. What the folder holds (.git/, files of yours) is left as it is, and no
      file is written over: when a path the project writes is taken, the command names it and writes nothing
      --template <name>: other files to start from, written once (hermet new --help prints this list alone):
        blog  an HTML home page, and a blog of Markdown posts at /blog/: the .md files of content/blog/, in a page of the site's own
        docs  a documentation site of Markdown pages: the .md files of content/, served at /, in Hermet's standard layout
        i18n  a site in English and Japanese: the .md files of content/en/ and content/ja/, at /… and /ja/…, in a page with its words in each language
        todo  one page with a list of tasks, a Client Island: add a task and mark it done, in the browser's memory
  hermet agents
      Print the notes for AI coding agents that work on a Hermet site: the rules that differ from other frameworks,
      the commands, and where the whole guide is. hermet new writes the same text to AGENTS.md. Writes no file: send
      it where the site keeps such notes (hermet agents > AGENTS.md, hermet agents >> CLAUDE.md)
  hermet update [--plan] [--dir <site folder>]
      Move the site to the version of this hermet: in every Cargo.toml of the site (the packages of its workspace and
      the workspace's root), set the dependencies on Hermet to what hermet new of this version writes (the tag of
      hermet, hermet-build and hermet-config, the commit of worker). All of them or none: a dependency that is not as
      hermet new wrote it (a path, a branch, a commit, another repository) or is at a newer tag is named, and nothing
      is written. --plan (or --dry-run) shows the lines and writes nothing. Calls no network and builds nothing;
      Cargo.lock follows at the next build. The site's code is not touched, except for the entry point Renderer, which
      is now SharedRenderer: a src/lib.rs as hermet new wrote it gets the new name, and in any other file the lines to
      change are printed. Read the release notes, then run hermet check --full, which compiles the code with the new
      version
      The notes for AI coding agents (hermet agents) in the files under the site folder are replaced with the ones of
      this hermet; notes whose text was changed are named and kept as they are
  hermet check [--deploy] [--mode <name>] [--format text|json] [--full] [--dir <site folder>]
      Check the site (its own code is not compiled). --mode <name> checks that mode and, as --deploy does, also checks
      that hermet deploy can deploy it; without --mode every mode of cloudflare.rs is evaluated and the site-wide checks
      run on default. --full also builds the site's code afterwards (cargo build, a debug build for wasm32), also when
      the checks found problems. (--env is another name for --mode)
  hermet check-public [<public folder>]
      Check the finished HTML and _headers of the public folder (default .hermet/public) as static generation does
      before it publishes them: the CSP and its hashes, the files a page refers to, the limits of _headers
  hermet build [--mode <name>] [--dir <site folder>]
      Run the checks of check --deploy and the build (worker-build, or static generation) for that mode (default
      without it), and write the build record (.hermet/build-record.json).
      Before the record is written, the built Worker is started once in workerd (as hermet dev runs it) and its
      Shared Renderer is asked whether it completed its manifest: a manifest that stops (a route declared twice, …) stops the
      build, with its message. Only the Shared Renderer runs, with no storage, no secrets and no network; the middleware,
      Loads, forms and APIs are not called. The builds of hermet deploy and hermet dev check it in the same way.
      Needs no Cloudflare token and calls no API. Deploy the result with hermet deploy --no-build --mode <name>
      The Worker build also writes that mode's configuration for Wrangler, .hermet/wrangler/<name>.json. To run the
      site locally, pass it to Wrangler in the site folder: npx wrangler dev --config .hermet/wrangler/<name>.json
      (Wrangler rebuilds with the hermet build --mode <name> written in that file)
  hermet dev [--mode <name>] [--port <n>] [--fresh] [--no-build] [--no-watch] [--watch <path>] [--allow-host <name>] [--access-email <address>] [--dir <site folder>]
      Build that mode as hermet build does (--no-build: use the build in place) and serve it on this machine with
      workerd alone, at http://127.0.0.1:<n> (8787): no Node.js, no Wrangler, nothing sent to Cloudflare. Public files,
      each D1, KV and R2 binding, and the Shared Renderer's cache and purge are local stand-ins; their data stays in
      .hermet/dev/<name>/state (--fresh empties it). The files of db/migrations/<BINDING> not applied yet are applied
      to the local database. Local secret values come from .dev.vars (NAME=value lines) in the site folder.
      workerd is the pinned version: downloaded once to the cache folder and checked by SHA-256, or the executable
      named by HERMET_WORKERD_BIN. The pages of static generation are served as public files (with _headers and
      _redirects). Cron triggers are not fired on their schedule: hermet dev cron runs the scheduled job once.
      Queues are kept in memory: a queue the site receives from is delivered to it without waiting, a retry is
      delivered again at once, and each delivery is printed. hermet dev queue puts one message in by hand.
      Durable Object classes run in the same local Worker, and their objects are kept with the local storage. A class
      declared as renamed or deleted is not renamed or deleted here: that is done at Cloudflare, by hermet deploy.
      Requests are answered for localhost, 127.0.0.1 and [::1] only; another host name gets 403. --allow-host <name>
      (may be repeated) adds a name the local site is opened under (a name in the hosts file, a tunnel).
      Pages, forms and APIs with cloudflare_access answer 403 here. --access-email <address> lets every request in as that
      person: a stand-in for Cloudflare Access signs the token, with a key made in memory for the run, and the Worker
      checks it as it checks a real one.
      While it runs, a change in the site folder (or under a --watch <path>, which may be given several times) is
      built: the version from before answers meanwhile, a build that passes is served in its place, a build that
      fails leaves it. --no-watch turns that off (so does --no-build)
  hermet dev d1 <BINDING> <SQL> | --file <file> [--mode <name>] [--dir <site folder>]
  hermet dev r2 <BINDING> get <key> | put <key> --path <file> [--content-type <type>] | delete <key> | list [--prefix <p>]
      [--mode <name>] [--dir <site folder>]
  hermet dev kv <BINDING> get <key> | put <key> <value> [--ttl <seconds>] | put <key> --path <file> [--ttl <seconds>]
      | delete <key> | list [--prefix <p>]  [--mode <name>] [--dir <site folder>]
  hermet dev cron [--cron <expression>] [--mode <name>] [--dir <site folder>]
  hermet dev queue <CONSUMER> '<JSON>' [--mode <name>] [--dir <site folder>]
      Read or write the local D1, KV or R2 of the hermet dev that is running for that mode (never Cloudflare's), run
      its scheduled job once as a cron trigger of that mode would (--cron names which, when the mode has several), or
      put one message into the queue of a consumer (a triggers::queue name of that mode) and wait until it is
      finished: exit status 0 when the consumer finished it, 1 when it was moved to the dead letter queue or dropped. d1 prints
      the result as JSON; d1 --file runs every statement of an SQL file or none; kv get and r2 get print the value as
      stored (no newline added), list prints the keys as JSON. Put -- before SQL or a value that starts with --. An
      empty key is refused (in kv, also . and ..). Fails when no hermet dev of that mode is running. hermet dev leaves
      the way in (.hermet/dev/<name>/admin.json: a port on 127.0.0.1 and a token, for this user only) while it runs
  hermet deploy [--mode <name>] [--no-build] [--dir <site folder>]
      Run the same checks as check --deploy, build, and deploy the Worker of that mode (default without it)
      through the Cloudflare REST API.
      --no-build skips the build and static generation and deploys the existing artifacts (the folder of
      main and .hermet/public) after the same checks (for separate build and deploy jobs). They must be what
      hermet build (or a deploy that built) left: the build record must be there and match the mode, its
      configuration, the Worker's files and the public files, or no API is called.
      Durable Object classes are created, renamed and deleted by Cloudflare from what cloudflare.rs declares
      (Worker::exports); the deploy prints what was done as soon as the Worker is uploaded, also when a later step
      fails. A deletion removes the class's objects and their data.
      A Worker that has no session key gets its first one with the upload: 32 random bytes made here, set as the
      secret HERMET_SESSION_KEY_1 and written nowhere else. The cookies of sessions are signed with it. A Worker
      that has one keeps it: no deploy changes or replaces a session key
  hermet secret put <KEY> [--mode <name>] [--dir <site folder>]
      Set one secret on the target Worker (the value is read from standard input; deploy first). The names of
      Hermet's session keys (HERMET_SESSION_KEY_<number>) are refused: those are made by deploy and session-key add
  hermet session-key add [--mode <name>] [--dir <site folder>]
  hermet session-key remove <number> [--mode <name>] [--dir <site folder>]
      Change the key the cookies of sessions are signed with. add makes the key of the next number (a secret,
      HERMET_SESSION_KEY_<number>) and sets it on the Worker, which signs new sessions with its highest-numbered
      key from then on and still accepts the cookies signed with the others: nobody is logged out. remove takes
      one of the other keys away; the sessions signed with it end (those visitors log in again). The key new
      sessions are signed with cannot be removed: add the next one first. Both take effect at once, without a deploy
  hermet d1 migrate <BINDING> [--mode <name>] [--from <folder>] [--plan | --check | --mark-applied [--plan]]
                    [--dir <site folder>]
      Apply the numbered SQL files of <folder> (default db/migrations/<BINDING>) that are not applied yet to the D1
      database that cloudflare.rs binds to <BINDING> in that mode, in order. Each file and its record in the table
      hermet_d1_migrations go in one batch, so a file that fails leaves neither. A recorded file whose content
      changed stops everything. --plan (or --dry-run) shows the database and the files not applied yet and writes
      nothing. --check is --plan with an exit status: 1 while a file is not applied (for a deploy job to stop on).
      --mark-applied records the files as applied without running them, for a database whose tables were made from
      the same SQL some other way: every CREATE TABLE and CREATE INDEX of the files must be the same in the database,
      and every view, trigger and virtual table there under its name, or nothing is recorded (--plan with it shows
      the comparison only; what a later statement drops must be gone, a table a later statement alters must be there
      with the columns it adds, without the ones it drops, and a table whose foreign keys name what a later statement
      renames is compared under the new names). Rows, and changes to a table that no file makes, are not checked.
      It is also the way onto a database with Wrangler's history and none of Hermet's, where the other forms stop.
      --check and --mark-applied cannot be used together.
      The database must exist (Hermet does not create D1 databases)
  deploy, secret put, session-key and d1 migrate need the CLOUDFLARE_API_TOKEN environment variable. The account is taken from
  Config::account_id in cloudflare.rs, then the CLOUDFLARE_ACCOUNT_ID environment variable, then the single
  account visible to the token (the same order as Wrangler)
The site's configuration is cloudflare.rs at the site root, and only that file: every command stops before anything
else (config.missing) when it is not there, and (config.wrangler_file) when wrangler.toml, wrangler.json or
wrangler.jsonc is next to it. Diagnostics name cloudflare.rs and the mode, and the configuration checks have config.*
codes. In --format json the name of the mode is in the env field
Exit codes: 0 no problems, 1 problems found, 2 invalid arguments and the like";

/// `fs::canonicalize` in the form other programs take. On Windows it returns a verbatim path (`\\?\C:\…`), which
/// Cargo does not print for a manifest (so the two never compare equal), which a path dependency in Cargo.toml and
/// workerd's configuration should not be given either. The prefix is dropped where the plain form says the same
/// (a drive path, or a share: `\\?\UNC\server\share` is `\\server\share`). Elsewhere this is `fs::canonicalize`.
pub(crate) fn canonical(path: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    std::fs::canonicalize(path).map(|found| plain_path(&found.to_string_lossy()).map(std::path::PathBuf::from).unwrap_or(found))
}

/// The plain form of a Windows verbatim path, if it has one (see [`canonical`]).
fn plain_path(path: &str) -> Option<String> {
    let rest = path.strip_prefix(r"\\?\")?;
    if let Some(share) = rest.strip_prefix(r"UNC\") {
        return Some(format!(r"\\{share}"));
    }
    // A drive letter and a colon: C:\…
    let bytes = rest.as_bytes();
    (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':').then(|| rest.to_string())
}

fn main() -> ExitCode {
    keep_environment_private();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("hermet: {message}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// Makes this process's environment unreadable to other processes of the same user, before anything else runs (2026-11-28,
/// review). Children never receive the Cloudflare credentials (`hermet_build::credentials`), but on Linux a child (a
/// site's `build.rs`, the configuration runner, the render program) could still read them from this process:
/// `/proc/<pid>/environ` of the parent is readable by the same user. A process that is not dumpable
/// (`prctl(PR_SET_DUMPABLE, 0)`) has its `/proc/<pid>` files owned by root, so `environ` and `mem` are closed to the
/// same user. The flag is not inherited across `exec`: the children are ordinary processes. Root (or a process with
/// `CAP_SYS_PTRACE`) can still read them: the token is as safe as the account that runs `hermet`. Other systems have no
/// `/proc/<pid>/environ` to close.
fn keep_environment_private() {
    #[cfg(target_os = "linux")]
    {
        extern "C" {
            fn prctl(option: std::os::raw::c_int, ...) -> std::os::raw::c_int;
        }
        const PR_SET_DUMPABLE: std::os::raw::c_int = 4;
        // SAFETY: prctl with PR_SET_DUMPABLE takes one integer argument and changes only this process's dumpable flag
        let failed = unsafe { prctl(PR_SET_DUMPABLE, 0 as std::os::raw::c_ulong) } != 0;
        if failed {
            eprintln!("hermet: warning: could not make this process non-dumpable (prctl PR_SET_DUMPABLE); its environment stays readable to processes of the same user");
        }
    }
}

fn run(args: &[String]) -> Result<ExitCode, String> {
    let Some((command, rest)) = args.split_first() else {
        return Err("missing command".to_string());
    };
    match command.as_str() {
        "new" => new::run(rest),
        "update" => update::run(rest),
        "agents" => agents::run(rest),
        "check" => check(rest),
        "build" => deploy::build(rest),
        // The check of the public folder that static generation runs, on its own (also the hermet-check-public command)
        "check-public" => Ok(hermet_build::prerender::check_public(rest, "hermet check-public")),
        "deploy" => deploy::deploy(rest),
        "secret" => deploy::secret(rest),
        "session-key" => deploy::session_key(rest),
        "d1" => d1::run(rest),
        "dev" => dev::run(rest),
        "--version" | "-V" => {
            if !rest.is_empty() {
                return Err(format!("{command} takes no arguments"));
            }
            println!("{}", version_text());
            Ok(ExitCode::SUCCESS)
        }
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("unknown command: {other}")),
    }
}

/// What `hermet --version` prints. The first line is the one scripts read (`hermet <version>`: the version of this
/// executable, which is also the tag `hermet new` writes into a new site without `--hermet-path`, `v<version>`). The other
/// two are the pins compiled into it, the versions it is tested with: the workerd `hermet dev` downloads, and the commit of
/// workers-rs whose worker-build it installs for itself (the first 7 characters, as the messages about worker-build show
/// it). They are constants, not read from what runs: with `HERMET_WORKERD_BIN` set `hermet dev` runs that executable
/// whatever its version, and a build uses a worker-build on `PATH` with the expected version number, also one whose origin
/// cannot be verified (with the warning `tool.worker_build_unverified`).
fn version_text() -> String {
    format!("hermet {}\nworkerd {}\nworker-build {} (workers-rs)", env!("CARGO_PKG_VERSION"), workerd::VERSION, &hermet_build::WORKER_BUILD_REV[..7])
}

/// Reads arguments of the form `--name value`. A missing value or an unknown flag is an error.
pub(crate) struct Args<'a> {
    rest: std::slice::Iter<'a, String>,
}

impl<'a> Args<'a> {
    pub(crate) fn new(args: &'a [String]) -> Self {
        Self { rest: args.iter() }
    }

    pub(crate) fn next(&mut self) -> Option<&'a str> {
        self.rest.next().map(String::as_str)
    }

    pub(crate) fn value(&mut self, flag: &str) -> Result<&'a str, String> {
        match self.next() {
            Some(v) if !v.starts_with("--") => Ok(v),
            _ => Err(format!("missing value for {flag}")),
        }
    }
}

fn check(args: &[String]) -> Result<ExitCode, String> {
    let (mut env, mut deploy, mut json, mut full, mut dir) = (None, false, false, false, PathBuf::from("."));
    let mut args = Args::new(args);
    while let Some(arg) = args.next() {
        match arg {
            // --mode is the name for a site configured in Rust (cloudflare.rs); --env is kept as another name for it
            "--env" | "--mode" => env = Some(args.value(arg)?.to_string()),
            "--deploy" => deploy = true,
            "--format" => {
                json = match args.value("--format")? {
                    "json" => true,
                    "text" => false,
                    other => return Err(format!("--format must be text or json (got {other})")),
                }
            }
            "--full" => full = true,
            "--dir" => dir = PathBuf::from(args.value("--dir")?),
            other => return Err(format!("check: unknown argument: {other}")),
        }
    }
    if !dir.join("Cargo.toml").is_file() {
        return Err(format!("no Cargo.toml in {}. Run this in the site folder or pass --dir", dir.display()));
    }

    // --mode selects a deploy target, so on its own it also enables the hermet deploy checks
    let deploy = deploy || env.is_some();
    // A site that is not configured in cloudflare.rs alone is not checked any further: its configuration would be a guess
    let files = target::diagnose_config_files(&dir);
    // Whether the mode's configuration could be read. When it could not, the site's build script stops for the same reason
    let (found, evaluated) = if files.is_empty() {
        let (found, resolved) = gather_rust(&dir, env.as_deref(), deploy, true, true);
        (found, resolved.is_some())
    } else {
        (files, false)
    };
    let errors = found.iter().filter(|d| d.severity == Severity::Error).count();
    let warnings = found.len() - errors;

    // --full: the site's code is built too (cargo build, Issue #386), for what only the compiler finds (a field a template
    // does not have) and what only code generation finds (a page and its layout with a Server Island placeholder of the
    // same name: a `const` assertion of a generic function, which `cargo check` does not evaluate). Also when the checks
    // above found problems, so that one run lists both. Not when the configuration could not be read: the build would
    // stop at the build script and say that again
    let mut cargo_ok = None;
    if full && (errors == 0 || evaluated) {
        if !json && errors > 0 {
            print_text(&found);
            println!("Problems so far: {errors}. Building the site's code as well (cargo build)");
        }
        // A site configured in Rust evaluates its mode in build.rs too: it must be the mode checked here
        cargo_ok = Some(cargo_build(&dir, json, env.as_deref().unwrap_or("default"), errors > 0)?);
    }
    let ok = errors == 0 && cargo_ok != Some(false);

    if json {
        let list: Vec<String> = found.iter().map(Diagnostic::to_json).collect();
        let cargo = match cargo_ok {
            Some(v) => v.to_string(),
            None => "null".to_string(),
        };
        let env = env.as_deref().map(json_string).unwrap_or_else(|| "null".to_string());
        // `cargo_check` keeps its name, for what reads it: it is the result of the build of the site's code (Issue #386)
        println!("{{\"ok\":{ok},\"deploy\":{deploy},\"env\":{env},\"errors\":{errors},\"warnings\":{warnings},\"cargo_check\":{cargo},\"diagnostics\":[{}]}}", list.join(","));
    } else {
        // With problems and --full, the list was printed before cargo build ran, so that it stands above the compiler's output
        if cargo_ok.is_none() || errors == 0 {
            print_text(&found);
        }
        let target = if deploy { format!(" (including the hermet deploy checks for mode {})", env.as_deref().unwrap_or("default")) } else { String::new() };
        match (errors, cargo_ok) {
            (0, Some(false)) => println!("No problems in the configuration or templates, but cargo build failed{target}"),
            (0, _) => println!("No problems{target}. Warnings: {warnings}"),
            (_, Some(true)) => println!("Problems: {errors}, warnings: {warnings}{target}. cargo build found nothing more"),
            (_, Some(false)) => println!("Problems: {errors}, warnings: {warnings}{target}, and cargo build failed (its output is above)"),
            (_, None) if full => println!("Problems: {errors}, warnings: {warnings}{target}. cargo build was not run: the configuration could not be read, and it would stop for the same reason"),
            _ => println!("Problems: {errors}, warnings: {warnings}{target}"),
        }
    }
    Ok(if ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

/// The stable code of a problem the config runner printed (`config.*`, from hermet-config).
fn config_code(code: &str) -> &'static str {
    match code {
        "config.mode_unknown" => "config.mode_unknown",
        "config.modes_invalid" => "config.modes_invalid",
        "config.env_missing" => "config.env_missing",
        "config.invalid" => "config.invalid",
        "config.compatibility_date_missing" => "config.compatibility_date_missing",
        "config.compatibility_date_invalid" => "config.compatibility_date_invalid",
        "config.compatibility_date_old" => "config.compatibility_date_old",
        "deploy.placeholder" => "deploy.placeholder",
        "deploy.name_invalid" => "deploy.name_invalid",
        "deploy.account_id_invalid" => "deploy.account_id_invalid",
        "config.bindings_differ" => "config.bindings_differ",
        "config.name_shared" => "config.name_shared",
        _ => "config.error",
    }
}

/// All checks of a site (configured in `cloudflare.rs`; the caller has run [`target::diagnose_config_files`]).
///
/// - `mode` given: that mode is evaluated (only its function runs) and checked.
/// - `mode` not given: every mode is evaluated. A mode with a mistake is an error; a mode that only lacks an environment
///   variable here (a developer's own mode) is a warning; modes with the same Worker name are reported. The site-wide
///   checks then run on `default`.
///   The site-wide checks run on `default`, and the configuration of every other mode that could be evaluated is checked too.
/// - `deploy`: also the deploy checks for the checked mode (`default` when none is given), and with `with_build_tools`
///   the worker-build version and origin. With `deploy`, a checked mode that cannot be evaluated is always an error, a
///   missing environment variable included: the deploy target would otherwise go unchecked and the command succeed.
///
/// When the configuration cannot be evaluated (it does not compile, the mode is not registered, a value is wrong), that is
/// reported and the checks that do not need it (templates, CSS, static files, Client Island JS) still run.
/// Returns the diagnostics and the resolved environment of the checked mode, if it could be evaluated.
///
/// `hermet_version`: also warn when the site builds with another version of Hermet than this command ([`site_version`]).
pub(crate) fn gather_rust(dir: &Path, mode: Option<&str>, deploy: bool, with_build_tools: bool, hermet_version: bool) -> (Vec<Diagnostic>, Option<target::Resolved>) {
    use config_runner::{Ask, CONFIG_RS};
    let mut found = Vec::new();
    // The mode the site-wide checks (and, with `deploy`, the deploy checks) run on
    let target_mode = mode.unwrap_or("default");
    // The results (`ok` records) printed for the checked mode. Exactly one is an answer: the site's own code runs in the
    // runner and can print too, so none, two, or one for a mode that was not asked for is never read as the configuration
    let mut answers: Vec<String> = Vec::new();
    let (site_crates, evaluated) = config_runner::evaluate(dir, if let Some(m) = mode { Ask::Mode(m) } else { Ask::All });
    // First, whether the site builds with the same Hermet as this command (a warning): what follows is this command's
    // checks. Taken from what Cargo resolved just now, so also when the configuration below could not be evaluated
    if let (true, Some(site_crates)) = (hermet_version, &site_crates) {
        found.extend(site_version::diagnose_once(site_crates));
    }
    match evaluated {
        Err(e) => found.push(Diagnostic::new("config.unevaluated", CONFIG_RS, e)),
        Ok(out) => {
            // One JSON record per line (hermet_config::run_cli). What a record is about is in its fields
            for line in out.stdout.lines().filter(|l| !l.trim().is_empty()) {
                let Some(record) = hermet_build::json::Json::parse(line) else {
                    found.push(Diagnostic::new("config.error", CONFIG_RS, format!("cannot read what the evaluation of {CONFIG_RS} printed: {line}")));
                    continue;
                };
                let text = |key: &str| record.get(key).and_then(|v| v.str()).unwrap_or_default().to_string();
                let (result, record_mode, code, message) = (text("result"), record.get("mode").and_then(|m| m.str()).map(str::to_string), text("code"), text("message"));
                // A problem about one mode is reported under that mode (default is the site itself); one about the registration
                // or about several modes together is not under any
                let about = |d: Diagnostic| match &record_mode {
                    Some(m) if m != "default" => d.env(m.clone()),
                    _ => d,
                };
                let is_target = record_mode.as_deref() == Some(target_mode);
                match result.as_str() {
                    "ok" if is_target => answers.push(line.to_string()),
                    // One mode was asked for, and this is a result for another: not what the runner prints
                    "ok" if mode.is_some() => found.push(Diagnostic::new(
                        "config.error",
                        CONFIG_RS,
                        format!("the evaluation of {CONFIG_RS} was asked for mode {target_mode} and printed a result for mode {}. Nothing was read from it", record_mode.as_deref().unwrap_or("(none)")),
                    )),
                    // Another mode that could be evaluated: the checks of its configuration run too, reported under that mode
                    "ok" => found.extend(hermet_build::diagnose_config(line)),
                    "error" => found.push(about(Diagnostic::new(config_code(&code), CONFIG_RS, message))),
                    // Only an environment variable is not set. For the mode this command is about to check for deploying,
                    // that is an error: nothing about the deploy target could be checked. For any other mode it is not a
                    // mistake in the site, but the mode was not checked, which is said
                    "skipped" if deploy && is_target => found.push(about(Diagnostic::new(config_code(&code), CONFIG_RS, message))),
                    "skipped" => {
                        let m = record_mode.clone().unwrap_or_default();
                        found.push(about(Diagnostic::new("config.mode_skipped", CONFIG_RS, format!("mode {m} was not evaluated: {message}. Pass --mode {m} with its variables set to check it")).warning()));
                    }
                    "warning" => found.push(about(Diagnostic::new(config_code(&code), CONFIG_RS, message).warning())),
                    _ => found.push(Diagnostic::new("config.error", CONFIG_RS, format!("unexpected record from the evaluation of {CONFIG_RS}: {line}"))),
                }
            }
        }
    }
    let config = match answers.len() {
        1 => answers.pop(),
        0 => {
            // With `deploy` the target must have been checked. Whatever the reason it was not (even an evaluation that
            // printed nothing and reported success), the command must not succeed
            if deploy && !found.iter().any(|d| d.severity == Severity::Error) {
                found.push(Diagnostic::new("config.unevaluated", CONFIG_RS, format!("the evaluation of {CONFIG_RS} printed no result for mode {target_mode}")));
            }
            None
        }
        n => {
            found.push(Diagnostic::new("config.error", CONFIG_RS, format!("the evaluation of {CONFIG_RS} printed {n} results for mode {target_mode}; exactly one is expected. None was used")));
            None
        }
    };
    if config.is_none() {
        found.push(
            Diagnostic::new("config.checks_skipped", CONFIG_RS, format!("mode {target_mode} could not be evaluated, so the checks that need its configuration (cache settings, bindings, the deploy target) were skipped. Templates, CSS, static files and Client Island JS were still checked"))
                .warning(),
        );
    }
    let (problems, resolved) = hermet_build::diagnose_site(dir, config.as_deref());
    found.extend(problems);
    if let (true, Some(me)) = (deploy, &resolved) {
        found.extend(target::diagnose_resolved(me));
        if with_build_tools {
            found.extend(worker_build_tool_of(dir, me, false).0);
        }
    }
    (found, resolved)
}

/// Prints diagnostics as human-readable text.
pub(crate) fn print_text(found: &[Diagnostic]) {
    for d in found {
        let label = if d.severity == Severity::Error { "error" } else { "warning" };
        println!("{label} [{}] {}", d.code, d.text());
        if let Some(key) = &d.key {
            println!("  config key: {key}");
        }
        if let Some(fix) = &d.fix {
            println!("  fix: {}", fix.replace('\n', "\n       "));
        }
    }
}

/// The worker-build the build of `me` actually runs (the first word of the build command for a normal build; for static
/// generation, the first word of `build` in the site's generation settings). `None` when the build does not run worker-build.
pub(crate) fn build_program_of(dir: &Path, me: &target::Resolved) -> Option<String> {
    let program = match target::build_command(&me.table).ok()? {
        Build::WorkerBuild(argv) => argv.first()?.clone(),
        Build::Prerender => prerender::config(dir).ok()?.build.first()?.clone(),
    };
    hermet_build::is_worker_build(&program).then_some(program)
}

/// Verifies the worker-build the build will run, down to its version and origin (only for `check --deploy`, `build` and
/// `deploy`, so that check does not fail for a missing worker-build when you are only editing HTML). Returns (diagnostics,
/// absolute path of the executable that may be run). The build runs with this path (what was verified is what runs).
///
/// A build command that says plain `worker-build` runs the one on PATH when that passes the checks, and otherwise hermet's
/// own ([`worker_build`]), which a command that builds (`install`) installs on first use.
pub(crate) fn worker_build_tool_of(dir: &Path, me: &target::Resolved, install: bool) -> (Vec<Diagnostic>, Option<std::path::PathBuf>) {
    match build_program_of(dir, me) {
        Some(program) => worker_build::verified(&program, dir, install),
        None => (Vec::new(), None),
    }
}

/// The site's code built for the Worker's target (a debug build): macro checks (typos in template fields and the like), and
/// what only code generation finds. Output is shown as is (to stderr in JSON mode).
///
/// A build and not `cargo check` (Issue #386): a `const` assertion inside a generic function (the placeholder names of a
/// page and its layout) is evaluated only when the function is instantiated, which `cargo check` does not do. The same
/// targets as `cargo check` (the library and the site's programs), for every site alike.
///
/// `with_problems`: the checks before it found problems in the site. The build script is told to stop for none of them
/// ([`hermet_build::CHECK_ONLY_ENV`]): they are listed already, and the site's code is compiled all the same.
fn cargo_build(dir: &Path, json: bool, mode: &str, with_problems: bool) -> Result<bool, String> {
    hermet_build::rebuild_if_public_is_stale(dir).map_err(|e| format!("cannot write {}: {e}", hermet_build::REBUILD_STAMP))?;
    let mut command = cargo_build_command(dir, json, mode);
    if with_problems {
        command.env(hermet_build::CHECK_ONLY_ENV, "1");
    }
    command.status().map(|s| s.success()).map_err(|e| hermet_build::cargo_start_problem("build the site's code (cargo build)", &e))
}

/// The `cargo build` command (it was `cargo check` before Issue #386). The site's build.rs runs, so Cloudflare credentials are removed (fixed on 2026-11-22 in the PR #1 review.
/// Before, it inherited the parent environment as is, and running `hermet check --full` with a token exported let build.rs read it).
///
/// `mode`: passed to the build script as `HERMET_MODE`, always, so that it evaluates the mode this command checked and not
/// `default` or whatever the caller's environment happens to hold.
fn cargo_build_command(dir: &Path, json: bool, mode: &str) -> Command {
    let mut command = credentials::command("cargo");
    // The folders of public files that are there, as for a build (the build script runs again when one was created or removed)
    command.args(["build", "--target", "wasm32-unknown-unknown"]).current_dir(dir).env(hermet_build::MODE_ENV, mode).env(hermet_build::FOLDERS_ENV, hermet_build::public_folders(dir));
    if json {
        // Keep stdout JSON only
        command.stdout(std::process::Stdio::null());
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Windows verbatim path in the form Cargo and workerd use (first run on Windows, 2026-11-29: with the prefix
    /// kept, the site's package was not found in cargo metadata and no command could read the configuration)
    #[test]
    fn a_verbatim_path_in_its_plain_form() {
        assert_eq!(plain_path(r"\\?\C:\Users\me\site\Cargo.toml").as_deref(), Some(r"C:\Users\me\site\Cargo.toml"));
        assert_eq!(plain_path(r"\\?\UNC\server\share\site").as_deref(), Some(r"\\server\share\site"));
        // Not a verbatim path, or one with no plain form: left as it is
        assert_eq!(plain_path(r"C:\Users\me"), None);
        assert_eq!(plain_path("/home/me/site"), None);
        assert_eq!(plain_path(r"\\?\Volume{b75e2c83-0000-0000-0000-602f00000000}\x"), None);
    }

    const CREDENTIALS_SET: [&str; 3] = ["CLOUDFLARE_API_TOKEN", "CLOUDFLARE_HERMET_TEST_TOKEN", "CF_API_TOKEN"];
    const CREDENTIALS_CHILD: &str = "HERMET_TEST_CHECK_COMMANDS_CHILD";

    /// Neither the cargo build of `check --full` nor the worker-build version check passes Cloudflare credentials.
    /// The test process's environment is left alone; this test alone runs in a separate process that has dummy values.
    /// Only the names of the environment variables set explicitly on the command (the environment rebuilt without credentials) are checked; values are never printed
    #[test]
    fn check_commands_drop_cloudflare_credentials() {
        if std::env::var_os(CREDENTIALS_CHILD).is_some() {
            for k in CREDENTIALS_SET {
                assert!(std::env::var_os(k).is_some(), "precondition: this process has {k}");
            }
            for (what, c) in [("cargo build", cargo_build_command(Path::new("."), false, "default")), ("worker-build --version (built the same way as hermet_build::verify_worker_build)", credentials::command("worker-build"))] {
                let names: Vec<String> = c.get_envs().map(|(k, _)| k.to_string_lossy().to_string()).collect();
                let leaked = names.iter().filter(|k| CREDENTIALS_SET.contains(&k.as_str())).count();
                assert_eq!(leaked, 0, "{what}: the planted names are passed through");
                assert!(names.iter().any(|k| k == "PATH"), "{what}: not an environment rebuilt without credentials (PATH is not set explicitly)");
            }
            return;
        }
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", "tests::check_commands_drop_cloudflare_credentials", "--test-threads=1"]).env(CREDENTIALS_CHILD, "1");
        for k in CREDENTIALS_SET {
            c.env(k, "hermet-test-dummy");
        }
        let out = c.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "the check in a separate process failed: {text}{}", String::from_utf8_lossy(&out.stderr));
        assert!(text.contains("1 passed"), "expected exactly this one test to run in the separate process: {text}");
    }
}
