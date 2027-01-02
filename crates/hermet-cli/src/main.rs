//! `hermet`: the Hermet CLI (Hermet CLI design doc).
//!
//! - `hermet new <project> [--template <name>]`: generates a project, the smallest site that runs or a template
//! - `hermet check [--deploy] [--mode <name>] [--format json] [--full]`: checks a site without compiling the site
//! - `hermet build [--mode <name>]`: builds one mode without a token, checks the manifest of the Worker it built, and
//!   writes the build record
//! - `hermet preview [--name <name>]`, `hermet preview list`, `hermet preview delete --name <name>`: a Worker Preview of the
//!   branch, without a change to production
//! - `hermet deploy [--mode <name>]`, `hermet secret put <KEY> [--mode <name> | --preview [--name <name>]]`: publish directly via the Cloudflare REST API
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

mod access;
mod agents;
mod api;
mod assets;
mod codes;
mod config_runner;
mod d1;
mod deploy;
mod dev;
mod domains;
mod help;
mod json;
mod kept;
mod manifest_check;
mod mime_table;
mod new;
#[cfg(test)]
mod overlap;
mod preview;
mod production;
mod record;
mod routes;
mod shared_jobs;
mod site_version;
mod token;
mod update;
mod wasm_target;
mod worker_build;
mod workerd;

use std::{
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

use hermet_build::{
    credentials, diag::json_string, prerender, target, target::Build, Diagnostic, Severity,
};

/// `fs::canonicalize` in the form other programs take. On Windows it returns a verbatim path (`\\?\C:\…`), which
/// Cargo does not print for a manifest (so the two never compare equal), which a path dependency in Cargo.toml and
/// workerd's configuration should not be given either. The prefix is dropped where the plain form says the same
/// (a drive path, or a share: `\\?\UNC\server\share` is `\\server\share`). Elsewhere this is `fs::canonicalize`.
pub(crate) fn canonical(path: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    std::fs::canonicalize(path).map(|found| {
        plain_path(&found.to_string_lossy())
            .map(std::path::PathBuf::from)
            .unwrap_or(found)
    })
}

/// The plain form of a Windows verbatim path, if it has one (see [`canonical`]).
fn plain_path(path: &str) -> Option<String> {
    let rest = path.strip_prefix(r"\\?\")?;
    if let Some(share) = rest.strip_prefix(r"UNC\") {
        return Some(format!(r"\\{share}"));
    }
    // A drive letter and a colon: C:\…
    let bytes = rest.as_bytes();
    (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        .then(|| rest.to_string())
}

fn main() -> ExitCode {
    keep_environment_private();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("hermet: {message}\n{}", help::hint(&args));
            ExitCode::from(2)
        }
    }
}

/// On Linux, ask the kernel to restrict access to this process's environment before starting any children.
/// If PR_SET_DUMPABLE succeeds, ordinary processes of the same user cannot read it through /proc. Root or
/// processes with CAP_SYS_PTRACE may still have access. This does not protect the process that started hermet.
/// On every OS, hermet_build::credentials separately filters the environment passed to child processes.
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
    if let Some(text) = help::asked(args) {
        println!("{text}");
        return Ok(ExitCode::SUCCESS);
    }
    match command.as_str() {
        "new" => new::run(rest),
        "update" => update::run(rest),
        "agents" => agents::run(rest),
        "check" => check(rest),
        "build" => deploy::build(rest),
        // The check of the public folder that static generation runs, on its own (also the hermet-check-public command)
        "check-public" => Ok(hermet_build::prerender::check_public(
            rest,
            "hermet check-public",
        )),
        "deploy" => deploy::deploy(rest),
        "preview" => preview::run(rest),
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
            println!("{}", help::COMMANDS);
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
    format!(
        "hermet {}\nworkerd {}\nworker-build {} (workers-rs)",
        env!("CARGO_PKG_VERSION"),
        workerd::VERSION,
        &hermet_build::WORKER_BUILD_REV[..7]
    )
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
    let (mut env, mut deploy, mut json, mut full, mut dir) =
        (None, false, false, false, PathBuf::from("."));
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
        return Err(format!(
            "no Cargo.toml in {}. Run this in the site folder or pass --dir",
            dir.display()
        ));
    }

    // --mode selects a deploy target, so on its own it also enables the hermet deploy checks
    let deploy = deploy || env.is_some();
    // A site that is not configured in cloudflare.rs alone is not checked any further: its configuration would be a guess
    let files = target::diagnose_config_files(&dir);
    // Whether the mode's configuration could be read. When it could not, the site's build script stops for the same reason
    let (mut found, evaluated, evaluated_prerender, base_path) = if files.is_empty() {
        let Gathered {
            found, resolved, ..
        } = gather_rust(&dir, Target::Mode(env.as_deref()), deploy, true, true);
        let prerender = resolved
            .as_ref()
            .is_some_and(|me| matches!(target::build_command(&me.table), Ok(Build::Prerender)));
        let evaluated = resolved.is_some();
        let base_path = resolved.map(|me| me.base_path).unwrap_or_default();
        (found, evaluated, prerender, base_path)
    } else {
        (files, false, false, String::new())
    };
    // --full on a Rust without the Worker's target: said here, in place of cargo's errors
    let no_target = if full && evaluated {
        wasm_target::missing(&dir, false)
    } else {
        None
    };
    let builds = full && no_target.is_none();
    found.extend(no_target);
    let mut errors = found
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    let warnings = found.len() - errors;

    // --full: the site's code is built too (cargo build, Issue #386), for what only the compiler finds (a field a template
    // does not have) and what only code generation finds (a page and its layout with a Server Island placeholder of the
    // same name: a `const` assertion of a generic function, which `cargo check` does not evaluate). Also when the checks
    // above found problems, so that one run lists both. Not when the configuration could not be read: the build would
    // stop at the build script and say that again
    let mut cargo_ok = None;
    if builds && (errors == 0 || evaluated) {
        if !json && errors > 0 {
            print_text(&found);
            println!("Problems so far: {errors}. Building the site's code as well (cargo build)");
        }
        // A site configured in Rust evaluates its mode in build.rs too: it must be the mode checked here
        cargo_ok = Some(cargo_build(
            &dir,
            json,
            env.as_deref().unwrap_or("default"),
            errors > 0,
        )?);
    }
    // The files of assets/ that the built code names, which is known only now. Not when the checks found problems: the
    // build said nothing of the folder then
    let mut unnamed = Vec::new();
    if errors == 0 && cargo_ok == Some(true) {
        match unnamed_assets(&dir, &base_path) {
            Ok(found) => unnamed = found,
            Err(problem) => {
                errors += 1;
                let problem = Diagnostic::new("assets.invalid", "assets/", problem);
                if !json {
                    print_text(&found);
                    print_text(std::slice::from_ref(&problem));
                }
                found.push(problem);
            }
        }
    }
    let ok = errors == 0 && cargo_ok != Some(false);

    if json {
        let list: Vec<String> = found.iter().map(Diagnostic::to_json).collect();
        let cargo = match cargo_ok {
            Some(v) => v.to_string(),
            None => "null".to_string(),
        };
        let env = env
            .as_deref()
            .map(json_string)
            .unwrap_or_else(|| "null".to_string());
        // `cargo_check` keeps its name, for what reads it: it is the result of the build of the site's code (Issue #386)
        println!("{{\"ok\":{ok},\"deploy\":{deploy},\"env\":{env},\"errors\":{errors},\"warnings\":{warnings},\"cargo_check\":{cargo},\"diagnostics\":[{}]}}", list.join(","));
    } else {
        // With problems and --full, the list was printed before cargo build ran, so that it stands above the compiler's output
        if cargo_ok.is_none() || errors == 0 {
            print_text(&found);
        }
        let target = if deploy {
            format!(
                " (including the hermet deploy checks for mode {})",
                env.as_deref().unwrap_or("default")
            )
        } else {
            String::new()
        };
        match (errors, cargo_ok) {
            (0, Some(false)) => println!("No problems in the configuration or templates, but cargo build failed{target}"),
            (0, _) => {
                if !unnamed.is_empty() {
                    // The render program of static generation is not run here, so what it names is not known
                    if evaluated_prerender {
                        println!("Files in assets/ that the Worker's code and the CSS do not name ({}). The program that renders pages at build time may name some of them, and this command does not run it: do not take this for a list of unused files. hermet build puts every file it publishes in {}/static/:", unnamed.len(), hermet_build::PUBLIC_DIR);
                    } else {
                        println!("Files in assets/ that no asset_url! or CSS names, so they are not published ({}):", unnamed.len());
                    }
                    for rel in &unnamed {
                        println!("  assets/{}", hermet_syntax::display_text(rel));
                    }
                }
                println!("No problems{target}. Warnings: {warnings}")
            }
            (_, Some(true)) => println!("Problems: {errors}, warnings: {warnings}{target}. cargo build found nothing more"),
            (_, Some(false)) => println!("Problems: {errors}, warnings: {warnings}{target}, and cargo build failed (its output is above)"),
            (_, None) if full && !builds => println!("Problems: {errors}, warnings: {warnings}{target}. cargo build was not run: the target it builds for is not installed"),
            (_, None) if full => println!("Problems: {errors}, warnings: {warnings}{target}. cargo build was not run: the configuration could not be read, and it would stop for the same reason"),
            _ => println!("Problems: {errors}, warnings: {warnings}{target}"),
        }
    }
    Ok(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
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
        "config.preview_invalid" => "config.preview_invalid",
        "config.preview_skipped" => "config.preview_skipped",
        "config.name_shared" => "config.name_shared",
        _ => "config.error",
    }
}

/// What [`gather_rust`] checks.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Target<'a> {
    /// A mode, or every mode
    Mode(Option<&'a str>),
    /// The configuration of the site's Previews. Its mode is `default`
    Preview,
}

/// What [`gather_rust`] found.
#[derive(Default)]
pub(crate) struct Gathered {
    pub(crate) found: Vec<Diagnostic>,
    /// The configuration of the checked mode (or of the Previews), if it could be evaluated
    pub(crate) resolved: Option<target::Resolved>,
    /// For [`Target::Preview`]: that of `default`, which the Previews are made from
    pub(crate) production: Option<target::Resolved>,
}

/// All checks of a site (configured in `cloudflare.rs`; the caller has run [`target::diagnose_config_files`]).
///
/// - `mode` given: that mode is evaluated (only its function runs) and checked.
/// - `mode` not given: every mode is evaluated. A mode with a mistake is an error; a mode that only lacks an environment
///   variable here (a developer's own mode) is a warning; modes with the same Worker name are reported. The site-wide
///   checks then run on `default`.
///   The site-wide checks run on `default`, and the configuration of every other mode that could be evaluated is checked too.
///   With `with_build_tools` (`hermet check`), what the site gives its Previews is checked as well.
/// - [`Target::Preview`]: `default` is evaluated, and the configuration of the Previews from it. The checks run on the latter.
/// - `deploy`: also the deploy checks for the checked mode (`default` when none is given), and with `with_build_tools`
///   the worker-build version and origin. With `deploy`, a checked mode that cannot be evaluated is always an error, a
///   missing environment variable included: the deploy target would otherwise go unchecked and the command succeed.
///
/// When the configuration cannot be evaluated (it does not compile, the mode is not registered, a value is wrong), that is
/// reported and the checks that do not need it (templates, CSS, static files, Client Island JS) still run.
///
/// `hermet_version`: also warn when the site builds with another version of Hermet than this command ([`site_version`]), and
/// when it has a `static/` folder, which is deprecated ([`static_deprecated_once`]).
pub(crate) fn gather_rust(
    dir: &Path,
    target: Target,
    deploy: bool,
    with_build_tools: bool,
    hermet_version: bool,
) -> Gathered {
    use config_runner::{Ask, CONFIG_RS};
    let mut found = Vec::new();
    let (mode, ask, answer) = match target {
        Target::Mode(Some(m)) => (Some(m), Ask::Mode(m), "ok"),
        Target::Mode(None) if with_build_tools => (None, Ask::AllAndPreview, "ok"),
        Target::Mode(None) => (None, Ask::All, "ok"),
        Target::Preview => (Some("default"), Ask::Preview, "preview"),
    };
    // The mode the site-wide checks (and, with `deploy`, the deploy checks) run on
    let target_mode = mode.unwrap_or("default");
    // The results (`ok` records) printed for the checked mode. Exactly one is an answer: the site's own code runs in the
    // runner and can print too, so none, two, or one for a mode that was not asked for is never read as the configuration
    let mut answers: Vec<String> = Vec::new();
    let mut production = None;
    let (site_crates, evaluated) = config_runner::evaluate(dir, ask);
    // First, whether the site builds with the same Hermet as this command (a warning): what follows is this command's
    // checks. Taken from what Cargo resolved just now, so also when the configuration below could not be evaluated
    if let (true, Some(site_crates)) = (hermet_version, &site_crates) {
        found.extend(site_version::diagnose_once(site_crates));
    }
    if hermet_version {
        found.extend(static_deprecated_once(dir));
    }
    match evaluated {
        Err(e) => found.push(Diagnostic::new("config.unevaluated", CONFIG_RS, e)),
        Ok(out) => {
            // One JSON record per line (hermet_config::run_cli). What a record is about is in its fields
            for line in out.stdout.lines().filter(|l| !l.trim().is_empty()) {
                let Some(record) = hermet_build::json::Json::parse(line) else {
                    found.push(Diagnostic::new(
                        "config.error",
                        CONFIG_RS,
                        format!("cannot read what the evaluation of {CONFIG_RS} printed: {line}"),
                    ));
                    continue;
                };
                let text = |key: &str| {
                    record
                        .get(key)
                        .and_then(|v| v.str())
                        .unwrap_or_default()
                        .to_string()
                };
                let (result, record_mode, code, message) = (
                    text("result"),
                    record.get("mode").and_then(|m| m.str()).map(str::to_string),
                    text("code"),
                    text("message"),
                );
                // A problem about one mode is reported under that mode (default is the site itself); one about the registration
                // or about several modes together is not under any
                let about = |d: Diagnostic| match &record_mode {
                    Some(m) if m != "default" => d.env(m.clone()),
                    _ => d,
                };
                let is_target = record_mode.as_deref() == Some(target_mode);
                match result.as_str() {
                    // The runner of an earlier hermet-config takes the argument for the name of a mode
                    "error" if answer == "preview" && code == "config.mode_unknown" => found.push(Diagnostic::new(
                        "config.preview_invalid",
                        CONFIG_RS,
                        "the site builds with a version of Hermet that has no configuration for Previews. Move it to this command's version with hermet update",
                    )),
                    result if result == answer && is_target => answers.push(line.to_string()),
                    "production" if answer == "preview" && is_target => match target::Resolved::from_config_json(line, true) {
                        Ok(me) => production = Some(me),
                        Err(e) => found.push(Diagnostic::new("config.unreadable", CONFIG_RS, e)),
                    },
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
                found.push(Diagnostic::new(
                    "config.unevaluated",
                    CONFIG_RS,
                    format!(
                        "the evaluation of {CONFIG_RS} printed no result for mode {target_mode}"
                    ),
                ));
            }
            None
        }
        n => {
            found.push(Diagnostic::new("config.error", CONFIG_RS, format!("the evaluation of {CONFIG_RS} printed {n} results for mode {target_mode}; exactly one is expected. None was used")));
            None
        }
    };
    if config.is_none() {
        let whose = match target {
            Target::Mode(_) => format!("mode {target_mode}"),
            Target::Preview => "the configuration for Previews".to_string(),
        };
        found.push(
            Diagnostic::new("config.checks_skipped", CONFIG_RS, format!("{whose} could not be evaluated, so the checks that need its configuration (cache settings, bindings, the deploy target) were skipped. Templates, CSS, static files and Client Island JS were still checked"))
                .warning(),
        );
    }
    let (problems, resolved) = hermet_build::diagnose_site(dir, config.as_deref());
    found.extend(problems);
    if let Some(me) = resolved.as_ref().filter(|me| !me.base_path.is_empty()) {
        found.extend(hermet_build::diagnose_raw_fetches(dir, &me.base_path));
    }
    if let (true, Some(me)) = (deploy, &resolved) {
        found.extend(target::diagnose_resolved(me));
        // Only `hermet check` goes by the site's text. The other commands ask the built Worker, or its record
        if with_build_tools {
            if let Some(problem) = routes::sessions_not_agreed(
                &me.domains(),
                &me.routes(),
                &me.shared_session_hosts,
                &me.base_path,
            )
            .filter(|_| routes::sessions_in_source(dir))
            {
                let message = format!("{}. (Found by the text Sessions::kv( in src/. hermet build goes by the built Worker)", problem.message);
                found.push(Diagnostic { message, ..problem });
            }
            found.extend(worker_build_tool_of(dir, me, false).0);
        }
    }
    Gathered {
        found,
        resolved,
        production,
    }
}

/// The warning for a site that has a `static/` folder ([`hermet_build::assets::static_deprecated`]), said once in this
/// process: `hermet dev` checks the site again at every rebuild.
fn static_deprecated_once(dir: &Path) -> Option<Diagnostic> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static SAID: AtomicBool = AtomicBool::new(false);
    let found = hermet_build::assets::static_deprecated(dir)?;
    (!SAID.swap(true, Ordering::Relaxed)).then_some(found)
}

/// Prints diagnostics as human-readable text.
pub(crate) fn print_text(found: &[Diagnostic]) {
    for d in found {
        println!("{}", diagnostic_text(d));
    }
}

fn diagnostic_text(d: &Diagnostic) -> String {
    use hermet_syntax::display_text;

    let label = if d.severity == Severity::Error {
        "error"
    } else {
        "warning"
    };
    let mut text = format!("{label} [{}] {}", d.code, d.text());
    if let Some(key) = &d.key {
        text.push_str(&format!("\n  config key: {}", display_text(key)));
    }
    if let Some(fix) = &d.fix {
        // Renderer edits quote source spans, including comments between tokens. Other fixes may
        // include deliberate line breaks, for example in a suggested Cargo.toml entry.
        text.push_str("\n  fix: ");
        if d.code == "rust.renderer_entrypoint" {
            text.push_str(&display_text(fix));
        } else {
            text.push_str(
                &fix.split('\n')
                    .map(display_text)
                    .collect::<Vec<_>>()
                    .join("\n       "),
            );
        }
    }
    text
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
pub(crate) fn worker_build_tool_of(
    dir: &Path,
    me: &target::Resolved,
    install: bool,
) -> (Vec<Diagnostic>, Option<std::path::PathBuf>) {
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
    hermet_build::rebuild_if_public_is_stale(dir)
        .map_err(|e| format!("cannot write {}: {e}", hermet_build::REBUILD_STAMP))?;
    let mut command = cargo_build_command(dir, json, mode);
    if with_problems {
        command.env(hermet_build::CHECK_ONLY_ENV, "1");
    }
    command
        .status()
        .map(|s| s.success())
        .map_err(|e| hermet_build::cargo_start_problem("build the site's code (cargo build)", &e))
}

/// After [`cargo_build`]: publishes the files of `assets/` that the built code names, and returns the ones nothing names.
/// Empty for a site that does not use the folder.
fn unnamed_assets(dir: &Path, base_path: &str) -> Result<Vec<String>, String> {
    use hermet_build::json::Json;
    if !hermet_build::assets::in_use(dir) {
        return Ok(Vec::new());
    }
    let e = |why: String| format!("cannot find the Wasm that cargo build wrote ({why})");
    let output = credentials::command("cargo")
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(dir)
        .stderr(std::process::Stdio::null())
        .output()
        .map_err(|why| e(why.to_string()))?;
    let metadata = String::from_utf8(output.stdout)
        .ok()
        .and_then(|text| Json::parse(&text))
        .ok_or_else(|| e("cargo metadata cannot be read".to_string()))?;
    let text = |json: &Json, key: &str| json.get(key).and_then(|v| v.str()).map(str::to_string);
    let site = canonical(&dir.join("Cargo.toml")).map_err(|why| e(why.to_string()))?;
    let library = metadata
        .get("packages")
        .map(Json::list)
        .unwrap_or_default()
        .iter()
        .find(|p| {
            text(p, "manifest_path")
                .is_some_and(|m| canonical(Path::new(&m)).is_ok_and(|m| m == site))
        })
        .and_then(|p| {
            p.get("targets")?.list().iter().find(|t| {
                t.get("crate_types")
                    .is_some_and(|kinds| kinds.list().iter().any(|k| k.str() == Some("cdylib")))
            })
        })
        .and_then(|t| text(t, "name"))
        .ok_or_else(|| e("the site's package has no cdylib library".to_string()))?;
    let target = text(&metadata, "target_directory")
        .ok_or_else(|| e("cargo metadata names no target directory".to_string()))?;
    let wasm = Path::new(&target)
        .join("wasm32-unknown-unknown/debug")
        .join(format!("{}.wasm", library.replace('-', "_")));
    hermet_build::assets::publish_for_check(dir, &wasm, base_path)
}

/// The `cargo build` command (it was `cargo check` before Issue #386). The site's build.rs runs, so Cloudflare credentials are removed (fixed on 2026-11-22 in the PR #1 review.
/// Before, it inherited the parent environment as is, and running `hermet check --full` with a token exported let build.rs read it).
///
/// `mode`: passed to the build script as `HERMET_MODE`, always, so that it evaluates the mode this command checked and not
/// `default` or whatever the caller's environment happens to hold.
fn cargo_build_command(dir: &Path, json: bool, mode: &str) -> Command {
    let mut command = credentials::command("cargo");
    // The folders of public files that are there, as for a build (the build script runs again when one was created or removed)
    command
        .args(["build", "--target", "wasm32-unknown-unknown"])
        .current_dir(dir)
        .env(hermet_build::MODE_ENV, mode)
        .env(hermet_build::FOLDERS_ENV, hermet_build::public_folders(dir));
    if json {
        // Keep stdout JSON only
        command.stdout(std::process::Stdio::null());
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_text_preserves_layout_and_displays_source_edits_on_one_line() {
        let d = Diagnostic::new("x.y", "Cargo.toml", "bad")
            .key("a\nb")
            .fix("first\nsecond\u{9b}");
        assert_eq!(
            diagnostic_text(&d),
            "error [x.y] Cargo.toml: bad\n  config key: a\\nb\n  fix: first\n       second\\u009b"
        );
        let edit = Diagnostic::new("rust.renderer_entrypoint", "src/lib.rs", "old")
            .fix("fn /*\n*/ renderer");
        assert!(diagnostic_text(&edit).ends_with(r"  fix: fn /*\n*/ renderer"));
    }

    /// A Windows verbatim path in the form Cargo and workerd use (first run on Windows, 2026-11-29: with the prefix
    /// kept, the site's package was not found in cargo metadata and no command could read the configuration)
    #[test]
    fn a_verbatim_path_in_its_plain_form() {
        assert_eq!(
            plain_path(r"\\?\C:\Users\me\site\Cargo.toml").as_deref(),
            Some(r"C:\Users\me\site\Cargo.toml")
        );
        assert_eq!(
            plain_path(r"\\?\UNC\server\share\site").as_deref(),
            Some(r"\\server\share\site")
        );
        // Not a verbatim path, or one with no plain form: left as it is
        assert_eq!(plain_path(r"C:\Users\me"), None);
        assert_eq!(plain_path("/home/me/site"), None);
        assert_eq!(
            plain_path(r"\\?\Volume{b75e2c83-0000-0000-0000-602f00000000}\x"),
            None
        );
    }

    const CREDENTIALS_SET: [&str; 3] = [
        "CLOUDFLARE_API_TOKEN",
        "CLOUDFLARE_HERMET_TEST_TOKEN",
        "CF_API_TOKEN",
    ];
    const CREDENTIALS_CHILD: &str = "HERMET_TEST_CHECK_COMMANDS_CHILD";

    /// Neither the cargo build of `check --full` nor the worker-build version check passes Cloudflare credentials.
    /// The test process's environment is left alone; this test alone runs in a separate process that has dummy values.
    /// Only the names of the environment variables set explicitly on the command (the environment rebuilt without credentials) are checked; values are never printed
    #[test]
    fn check_commands_drop_cloudflare_credentials() {
        if std::env::var_os(CREDENTIALS_CHILD).is_some() {
            for k in CREDENTIALS_SET {
                assert!(
                    std::env::var_os(k).is_some(),
                    "precondition: this process has {k}"
                );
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
        c.args([
            "--exact",
            "tests::check_commands_drop_cloudflare_credentials",
            "--test-threads=1",
        ])
        .env(CREDENTIALS_CHILD, "1");
        for k in CREDENTIALS_SET {
            c.env(k, "hermet-test-dummy");
        }
        let out = c.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "the check in a separate process failed: {text}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            text.contains("1 passed"),
            "expected exactly this one test to run in the separate process: {text}"
        );
    }
}
