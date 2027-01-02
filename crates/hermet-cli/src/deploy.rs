//! `hermet build [--mode <name>]`, `hermet deploy [--mode <name>]` and `hermet secret put <KEY> [--mode <name>]` (Hermet CLI design doc).
//!
//! The target is the mode of the site's `cloudflare.rs` given with `--mode` (`default` otherwise). A site without
//! `cloudflare.rs`, or with a Wrangler configuration file next to it, stops before anything else (no API call, not even a read).
//! The configuration is evaluated once, by the checks, and that one result is what is sent; it is used only when the
//! evaluation printed exactly one result, for that mode (the site's own code runs there and can print). The build is started
//! with that mode (`HERMET_MODE`), and so is static generation: its build, its render program and its assembly.
//!
//! Uses neither Wrangler nor Node.js; calls the Cloudflare REST API directly. The API shapes are the ones confirmed in the step 0 prototype.
//! Both commands pass the same checks as `hermet check --deploy` before calling the API.
//!
//! Deploy steps: build -> (with [assets]) public directory check -> the token is checked with reads ([`access`]), and a
//! token that cannot deploy the Worker, or a custom domain the Worker cannot have, stops here -> the account's queues are read, and a queue the
//! mode names that is missing, or a queue the Worker receives from that the mode does not name, stops here -> public
//! file upload -> the Worker is removed from the queues the mode declares as detached (concurrently) -> Worker upload
//! (with it, Cloudflare creates, renames and deletes the Durable Object classes as the mode declares them) -> in
//! parallel: cron settings, declared queue consumers attached or updated, and custom domains (only when the mode lists
//! any) -> the routes that are missing are added and the ones declared as detached removed (only when the mode names any; [`routes`]) -> workers.dev settings
//! (right after the Worker upload for a new Worker that gets them by default).
//!
//! How the build runs depends on the site's setup (2026-11-22):
//! - No public files: worker-build only
//! - Public files without static generation: worker-build writes the public directory (.hermet/public), which `diagnose_public` then checks
//! - Static generation (`Build::prerender()` in cloudflare.rs): calls the generator itself (`hermet_build::prerender::generate_resolved`)
//!   without starting another process (it also runs the build). The whole public directory, after the output is applied, is checked with `diagnose_public`
//!
//! `--no-build` (2026-11-22): no build and no static generation. The existing outputs (the main folder and the public directory) go through the same
//! checks (configuration, public directory, Worker files all present) and are then published. This lets a build job (no token) be separate from
//! a deploy job (which still evaluates cloudflare.rs). Hermet cannot tell which commit the outputs
//! were built from (passing on what was verified in the same run is the site's responsibility).
//!
//! If the configuration checks stop, no Cloudflare API is called. When the account is looked up from the token, GET requests that read the list
//! are sent before the build with an environment token and after the build with explicit token input. If the public file upload fails,
//! the new Worker is not published. Because cron settings, queue consumer attaches/updates, and custom domains run concurrently after the Worker upload,
//! any of those changes can take effect even if another fails; on partial failure, the steps already applied, any removed custom domains, and the failed step
//! are printed (and workers.dev settings are not changed, except on that new Worker), and the exit code is 1.
//! Running the same command again completes every step (each step replaces its settings wholesale).

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    },
};

use hermet_build::{
    credentials,
    diag::json_string,
    prerender,
    target::{
        self, Addresses, AssetsUpload, Build, QueueConsumer, QueueConsumerSettings, Resolved,
    },
    Severity, PUBLIC_DIR,
};

use crate::{
    access,
    api::{Api, Authentication, Body, Credentials, Reply},
    assets, codes, d1,
    domains::{self, Changes, Removal, Wanted},
    json::Json,
    manifest_check, preview, print_text,
    record::{self, Facts, Record},
    routes,
    shared_jobs::SharedJobs,
    token::TokenInput,
    workerd, Args,
};

/// Reads `--mode` (`default` if omitted; `--env` is another name for it) and `--dir`. The remaining arguments are returned as is.
pub(crate) fn common<'a>(
    args: &'a [String],
    command: &str,
) -> Result<(Option<String>, PathBuf, Vec<&'a str>), String> {
    let Options { env, dir, rest, .. } = options(args, command, false)?;
    Ok((env, dir, rest))
}

pub(crate) struct Options<'a> {
    pub(crate) env: Option<String>,
    pub(crate) dir: PathBuf,
    pub(crate) rest: Vec<&'a str>,
    pub(crate) input: Option<TokenInput>,
}

/// Only the four commands that call the Cloudflare API accept token options.
pub(crate) fn options<'a>(
    args: &'a [String],
    command: &str,
    remote: bool,
) -> Result<Options<'a>, String> {
    let (mut env, mut dir, mut rest, mut input) = (None, PathBuf::from("."), Vec::new(), None);
    let mut args = Args::new(args);
    while let Some(arg) = args.next() {
        match arg {
            // --env is kept as another name for --mode
            "--env" | "--mode" => env = Some(args.value(arg)?.to_string()),
            "--dir" => dir = PathBuf::from(args.value("--dir")?),
            "--token-prompt" | "--token-helper" if remote => {
                if input.is_some() {
                    return Err("use only one of --token-prompt or --token-helper, once".into());
                }
                input = Some(if arg == "--token-prompt" {
                    TokenInput::Prompt
                } else {
                    TokenInput::Helper(PathBuf::from(args.value(arg)?))
                });
            }
            a if a.starts_with("--") => return Err(format!("{command}: unknown argument: {a}")),
            a => rest.push(a),
        }
    }
    if !dir.join("Cargo.toml").is_file() {
        return Err(format!(
            "no Cargo.toml in {}. Run this in the site folder or pass --dir",
            dir.display()
        ));
    }
    Ok(Options {
        env,
        dir,
        rest,
        input,
    })
}

/// What the checks leave for the command to work with.
pub(crate) struct Checked {
    /// The deploy target, resolved
    pub(crate) me: Resolved,
    /// For the Previews' configuration ([`guard_preview`]): production's
    pub(crate) production: Option<Resolved>,
    /// The worker-build executable the checks verified (only when building)
    pub(crate) worker_build: Option<PathBuf>,
    /// The mode `me` is the configuration of. The build is started with it
    pub(crate) mode: String,
    /// How the target and the configuration are named in output
    pub(crate) words: Words,
}

/// How a command's output names the deploy target and the configuration (`mode dev`, `--mode dev`, `cloudflare.rs`).
pub(crate) struct Words {
    /// The target: `mode X` (`mode default` when none was given)
    pub(crate) target: String,
    /// The flag that selects it in a command shown as a hint (empty when none was given)
    pub(crate) flag: String,
    /// How the configuration sets the account
    account: &'static str,
}

impl Words {
    fn of(mode: &str, given: Option<&str>) -> Words {
        Words {
            target: format!("mode {mode}"),
            flag: given.map(|m| format!(" --mode {m}")).unwrap_or_default(),
            account: crate::api::IN_CLOUDFLARE_RS,
        }
    }

    fn of_previews() -> Words {
        Words {
            target: "Previews".to_string(),
            flag: " --preview".to_string(),
            account: crate::api::IN_CLOUDFLARE_RS,
        }
    }
}

/// Pre-deploy checks: the same ones as `hermet check --deploy`. If there are problems, prints them and returns `None` (no API calls).
/// When building (`will_build`), also checks the worker-build version and origin and keeps the absolute path of the executable
/// chosen then (the build runs with this path; it is not looked up again). Otherwise (`secret put` and `deploy --no-build`) the
/// build-related checks are skipped: nothing is built, so the command does not matter.
///
/// First of all, the site must be configured in `cloudflare.rs` and only there ([`target::diagnose_config_files`]): if not,
/// nothing else runs (not the configuration, not the build) and no API is called.
///
/// The configuration is evaluated once here, for the chosen mode, and that one result is both what the checks ran on and
/// what is sent ([`crate::gather_rust`] takes it only when the evaluation printed exactly one result, for that mode). It is
/// not evaluated again and no stored file is read.
///
/// `hermet_version`: also warn when the site builds with another version of Hermet than this command (the commands that
/// check the site's code or build it; not `secret put` or `d1 migrate`).
pub(crate) fn guard(
    dir: &Path,
    env: Option<&str>,
    will_build: bool,
    hermet_version: bool,
    stopped: &str,
) -> Result<Option<Checked>, String> {
    let target = crate::Target::Mode(env);
    guard_target(dir, target, will_build, hermet_version, stopped)
}

/// [`guard`] for the configuration of the site's Previews (`Site::preview`). It is evaluated from that of
/// `default`, which stops here when the two connect to the same storage.
pub(crate) fn guard_preview(
    dir: &Path,
    will_build: bool,
    stopped: &str,
) -> Result<Option<Checked>, String> {
    guard_target(dir, crate::Target::Preview, will_build, will_build, stopped)
}

fn guard_target(
    dir: &Path,
    target: crate::Target,
    will_build: bool,
    hermet_version: bool,
    stopped: &str,
) -> Result<Option<Checked>, String> {
    let files = target::diagnose_config_files(dir);
    if !files.is_empty() {
        print_text(&files);
        println!("Problems: {}. {stopped}", files.len());
        return Ok(None);
    }
    let crate::Gathered {
        mut found,
        resolved,
        production,
    } = crate::gather_rust(dir, target, true, false, hermet_version);
    let mut worker_build = None;
    if will_build {
        let (tool, path) = match &resolved {
            Some(me) => crate::worker_build_tool_of(dir, me, true),
            None => (Vec::new(), None),
        };
        found.extend(tool);
        worker_build = path;
        // Only where worker-build cannot add the target itself
        found.extend(crate::wasm_target::missing(dir, true));
    } else {
        found.retain(|d| d.code != "deploy.build_command");
    }
    let errors = found
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    print_text(&found);
    if errors > 0 {
        println!("Problems: {errors}. {stopped}");
        return Ok(None);
    }
    let env = match target {
        crate::Target::Mode(env) => env,
        crate::Target::Preview => None,
    };
    let mode = env.unwrap_or("default").to_string();
    let Some(me) = resolved else {
        // Not reachable through gather_rust (no result for the mode is an error there); kept so that a target is never guessed
        println!("Problems: the configuration of mode {mode} was not evaluated. {stopped}");
        return Ok(None);
    };
    // The resolved environment says which mode it is. It must be the one asked for
    let got = me.env.as_deref().unwrap_or("default");
    if got != mode {
        println!("Problems: asked for mode {mode}, but the evaluated configuration is of mode {got}. {stopped}");
        return Ok(None);
    }
    let words = match target {
        crate::Target::Mode(_) => Words::of(&mode, env),
        crate::Target::Preview => Words::of_previews(),
    };
    Ok(Some(Checked {
        me,
        production,
        worker_build,
        mode,
        words,
    }))
}

/// The target Worker name. Checked again before it goes into the API path (`/workers/scripts/<name>`)
/// (the checks (`guard`) verify the same thing; this guard keeps the path from being built if this is called without them).
pub(crate) fn worker_name(me: &Resolved) -> Result<String, String> {
    let name = me.name.clone().ok_or("cannot determine the Worker name")?;
    match target::worker_name_problem(&name) {
        Some(problem) => Err(problem),
        None => Ok(name),
    }
}

/// Chooses the account (the configuration's account ID -> environment variable -> the single account visible to the token).
/// If none is chosen, prints why and returns `None` (no API call that changes the Worker).
pub(crate) fn connect(credentials: Credentials, me: &Resolved, words: &Words) -> Option<Api> {
    match credentials.account(me.account_id(), words.account) {
        Ok((api, source)) => {
            println!("Account: {}", source.label(words.account));
            Some(api)
        }
        Err(why) => {
            println!("Failed: {why}");
            None
        }
    }
}

/// Prepares the build command to run without a shell, in an environment with Cloudflare credentials removed.
/// Cloudflare credentials are used only by the CLI that calls the API. The build runs the site's `build.rs`, so they are not passed
/// (2026-11-22. Before, they were inherited as is, and the site's build could read the token). The selection is in `hermet_build::credentials`.
///
/// `mode`: passed to the site's build script as `HERMET_MODE`, always, so that the Worker is built with the mode that was
/// checked and is deployed, not `default` or whatever the caller's environment happens to hold.
/// The folders of public files that are there go with it (`HERMET_PUBLIC_FOLDERS`), so that a `static/` or `public/` created or
/// removed since the last build has the build script run again: cargo is told to watch only the folders that were there.
///
/// worker-build's own error ("Compiling your crate to WebAssembly failed") comes without its stack backtrace, unless the
/// caller's environment asks for it: the compiler's lines above it are the error (`hermet_build::tool_backtrace_off`).
/// It is set here, where the process is made, so that the test of this function sees it in the process it starts.
fn build_process(argv: &[String], dir: &Path, mode: &str) -> Command {
    let mut command = credentials::command(&argv[0]);
    command
        .args(&argv[1..])
        .current_dir(dir)
        .env(hermet_build::MODE_ENV, mode)
        .env(hermet_build::FOLDERS_ENV, hermet_build::public_folders(dir));
    command.envs(hermet_build::tool_backtrace_off());
    command
}

/// Said when a command stops before it has called Cloudflare.
pub(crate) const NO_API: &str = "No Cloudflare API was called";

/// Whether `hermet dev` builds this site for development (`worker-build --dev`, not optimized; Issue #565): yes, except
/// a site with static generation that names its own build command in Cargo.toml, which is run as it is.
fn builds_for_development(dir: &Path, me: &Resolved) -> Result<bool, String> {
    Ok(match target::build_command(&me.table)? {
        Build::WorkerBuild(_) => true,
        Build::Prerender => !prerender::names_build(dir)?,
    })
}

/// The build command of `cloudflare.rs` for development: `--dev` in place of `--release`, with the same features.
fn development_command(argv: Vec<String>) -> Vec<String> {
    let mut argv: Vec<String> = argv.into_iter().filter(|a| a != "--release").collect();
    argv.insert(1, "--dev".to_string());
    argv
}

/// Runs the site's build: worker-build, or static generation. `false` if it failed (the reason is printed, ending with `stopped`).
/// `worker_build` is the executable the checks ([`guard`]) verified; `mode` is the mode being built.
/// `development`: Hermet's own build command is run with `--dev` ([`builds_for_development`] says when; `hermet dev` only),
/// and without debug information (`hermet_build::development_debug_off`).
pub(crate) fn run_build(
    dir: &Path,
    me: &Resolved,
    worker_build: Option<&Path>,
    mode: &str,
    development: bool,
    stopped: &str,
) -> Result<bool, String> {
    match target::build_command(&me.table)? {
        // Build: run worker-build and its arguments without a shell
        Build::WorkerBuild(argv) => {
            let mut argv = if development {
                development_command(argv)
            } else {
                argv
            };
            println!("Build: {}", argv.join(" "));
            // Run the same executable (absolute path) whose version and origin the checks (guard) looked at. Do not look it up again
            match worker_build {
                Some(bin) => argv[0] = bin.to_string_lossy().into_owned(),
                None => {
                    return Err(
                        "the worker-build executable was not determined (the checks did not run)"
                            .to_string(),
                    )
                }
            }
            let opts = prerender::Options {
                progress: &|line| println!("  {line}"),
            };
            let mut build = build_process(&argv, dir, mode);
            if development {
                build.envs(hermet_build::development_debug_off(dir));
            }
            let status = prerender::run_worker_build(dir, build, me.main(), &me.base_path, &opts)?;
            if !status.success() {
                println!("Failed: build. {stopped}");
                return Ok(false);
            }
        }
        // Static generation: call the generator itself (build, render, assemble, check the final HTML, apply). No other process is started for it
        Build::Prerender => {
            println!("Static generation");
            let progress = |line: &str| println!("  static generation: {line}");
            // Pass on the worker-build (the one the site's generation settings point to) whose version and origin the checks (guard) looked at
            let opts = prerender::Options {
                progress: &progress,
            };
            // Generation works from the resolved environment the checks ran on and starts the build and the rendering with its mode
            let result = if development {
                prerender::generate_development(dir, &opts, worker_build, me)
            } else if let Some(jobs) = SharedJobs::for_site(dir) {
                prerender::generate_sharing_jobs(dir, &opts, worker_build, me, &jobs)
            } else {
                prerender::generate_resolved(dir, &opts, worker_build, me)
            };
            if let Err(failures) = result {
                println!("Failed: static generation. The new HTML and _headers were not applied. {stopped}");
                for f in &failures {
                    println!("  - {}", f.message);
                }
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// What a deploy sends, read from the site folder.
pub(crate) struct Artifacts {
    /// With public files: the list to send, and the contents of `_headers` and `_redirects` (sent as Worker settings)
    pub(crate) public: Option<(Vec<assets::Entry>, Option<String>, Option<String>)>,
    /// The Worker's files by module name (the main module and everything it imports), with their contents: read once,
    /// so what is checked against the build record is what is sent
    pub(crate) modules: BTreeMap<String, Module>,
    /// The module name of `main`
    pub(crate) main_module: String,
}

impl Artifacts {
    /// The build record of these artifacts, for the mode `mode`.
    fn record(&self, mode: &str, me: &Resolved) -> Record {
        let public = self.public.as_ref().map(|(entries, headers, redirects)| {
            (entries.as_slice(), headers.as_deref(), redirects.as_deref())
        });
        Record::of(mode, me, &self.modules, public)
    }
}

/// Checks the public directory and reads what is to be sent. `None` if something is wrong or missing (the reason is printed,
/// ending with `stopped`). Every command that builds, runs or sends a Worker comes through here, before a build record is
/// written and before anything is uploaded. Nothing is written, except that after a build whose Worker names a file that
/// is not there, the next build is told to write the public files again.
pub(crate) fn artifacts(
    dir: &Path,
    me: &Resolved,
    no_build: bool,
    stopped: &str,
) -> Result<Option<Artifacts>, String> {
    // Public files: with [assets], check the whole public directory and build the list to send
    let public_dir = dir.join(PUBLIC_DIR);
    let public = if me.has_assets() {
        // Said before the check, which would find each URL of the other place. The file is not among the ones that are
        // passed on for --no-build: without it, the check and the build record tell
        let built_for = fs::read_to_string(dir.join(hermet_build::PUBLIC_BASE_PATH)).ok();
        if let Some(other) = built_for.filter(|other| no_build && *other != me.base_path) {
            println!(
                "Failed: the build in place is for the base path {other}, and {} has {}. {stopped}",
                me.label(),
                match me.base_path.as_str() {
                    "" => "none",
                    base => base,
                }
            );
            return Ok(None);
        }
        let problems = prerender::diagnose_public(&public_dir, &me.base_path);
        if !problems.is_empty() {
            for d in &problems {
                println!(
                    "error [{}] {}/{}: {}",
                    d.code, PUBLIC_DIR, d.file, d.message
                );
            }
            println!(
                "Failed: public-directory check ({} problems). {stopped}",
                problems.len()
            );
            return Ok(None);
        }
        // Links to an id the linked page does not have: said, and nothing is stopped
        for d in prerender::diagnose_fragments(&public_dir, &me.base_path) {
            println!(
                "warning [{}] {}/{}: {}",
                d.code, PUBLIC_DIR, d.file, d.message
            );
        }
        let entries = match assets::manifest(&public_dir) {
            Ok(e) => e,
            Err(why) => {
                println!("Failed: listing the public files ({why}). {stopped}");
                return Ok(None);
            }
        };
        // Read _headers and _redirects (serving rules, put into the Worker metadata) before writing anything to Cloudflare. Only a missing file means "not set".
        // If they cannot be read (not UTF-8, no permission), stop (fixed in review on 2026-11-22. Before, they were read after the upload,
        // and an unreadable file was treated as "not set", so the Worker was sent with its rules dropped)
        let mut meta_files = [None, None];
        for (slot, f) in meta_files.iter_mut().zip(["_headers", "_redirects"]) {
            *slot = match fs::read_to_string(public_dir.join(f)) {
                Ok(text) => Some(text),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => {
                    println!("Failed: cannot read {PUBLIC_DIR}/{f} ({e}). {stopped}");
                    return Ok(None);
                }
            };
        }
        let [headers, redirects] = meta_files;
        println!("Public files: {} files, {} bytes ({PUBLIC_DIR}; _headers and _redirects are sent as Worker settings)", entries.len(), entries.iter().map(|e| e.size).sum::<u64>());
        Some((entries, headers, redirects))
    } else {
        None
    };

    let main = dir.join(me.main().ok_or("main is not set")?);
    // If Worker files are missing, stop (not an argument error, so the exit code is 1)
    let modules = match collect_modules(&main) {
        Ok(m) => m,
        Err(why) => {
            println!("Failed: cannot collect the Worker files ({why}). {stopped}");
            if no_build {
                println!("  --no-build expects the built artifacts (the folder of main and, with [assets], {PUBLIC_DIR}) to be in place");
            }
            return Ok(None);
        }
    };
    let main_module = main
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("cannot read the name of main")?
        .to_string();
    // The JS and CSS files the Worker was built with, and the files of assets/ it names, read from its Wasm, against the public directory: a page would name
    // a file that is not there, and the browser would get a 404 (Issue #495)
    let mut missing = Vec::new();
    for (name, module) in modules.iter().filter(|(name, _)| name.ends_with(".wasm")) {
        let named = target::public_files_in_wasm(&module.bytes).and_then(|mut files| {
            files.extend(hermet_build::assets::urls_in_wasm(&module.bytes)?);
            Ok(files)
        });
        match named {
            Ok(files) => missing.extend(files.into_iter().filter(|url| {
                !public
                    .iter()
                    .any(|(entries, _, _)| entries.iter().any(|e| e.path == *url))
            })),
            Err(why) => {
                println!("Failed: {why} ({name}). {stopped}");
                return Ok(None);
            }
        }
    }
    if !missing.is_empty() {
        for url in &missing {
            println!("error [build.public_file] the built Worker names {url}, and the file is not in {PUBLIC_DIR}");
        }
        println!("Failed: the built Worker and the public files are not of the same build ({} missing). {stopped}", missing.len());
        if no_build {
            println!("  build again with hermet build");
        } else {
            hermet_build::request_rebuild(dir)
                .map_err(|e| format!("cannot write {}: {e}", hermet_build::REBUILD_STAMP))?;
            println!("  run the command again: the next build writes the public files again");
        }
        return Ok(None);
    }
    // The Durable Object classes the mode declares against what the built Worker exports: Cloudflare refuses the upload
    // when they disagree, and a class declared deleted loses its data. Read only when the mode declares a class
    if !me.durable_object_classes().is_empty() {
        let text = modules
            .get(&main_module)
            .map(|m| String::from_utf8_lossy(&m.bytes).into_owned())
            .unwrap_or_default();
        let problems = target::durable_object_export_problems(me, &text);
        if !problems.is_empty() {
            for problem in &problems {
                println!(
                    "error [build.durable_object_export] {}: {problem}",
                    hermet_build::CONFIG_RS
                );
            }
            println!("Failed: the Durable Object classes of {} and the built Worker do not agree ({} problems). {stopped}", me.label(), problems.len());
            return Ok(None);
        }
    }
    // The WebSocket routes the site's code registers, read from the Worker's Wasm, against the mode's state for them:
    // a mode that says nothing of them, or deletes their data, is stopped here, and so is an ID registered twice
    let mut routes = Vec::new();
    for (name, module) in modules.iter().filter(|(name, _)| name.ends_with(".wasm")) {
        match target::websocket_routes_in_wasm(&module.bytes) {
            Ok(found) => routes.extend(found),
            Err(why) => {
                println!("Failed: {why} ({name}). {stopped}");
                return Ok(None);
            }
        }
    }
    let problems = target::websocket_route_problems(me, &routes);
    if !problems.is_empty() {
        for problem in &problems {
            println!(
                "error [build.websocket_route] {}: {problem}",
                hermet_build::CONFIG_RS
            );
        }
        println!("Failed: the WebSocket routes of the site's code and {} do not agree ({} problems). {stopped}", me.label(), problems.len());
        return Ok(None);
    }
    if let Some(note) = target::websocket_routes_stopped(me, &routes) {
        println!("{note}");
    }
    Ok(Some(Artifacts {
        public,
        modules,
        main_module,
    }))
}

/// Whether a built Worker has a handler of incoming email ([`target::receives_email_in_wasm`]).
pub(crate) fn receives_email(modules: &BTreeMap<String, Module>) -> Result<bool, String> {
    for (name, module) in modules.iter().filter(|(name, _)| name.ends_with(".wasm")) {
        if target::receives_email_in_wasm(&module.bytes).map_err(|why| format!("{why} ({name})"))? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The check of the manifest ([`manifest_check`]) of the Worker a build has just made, before its record is written:
/// On success, whether the Worker uses sessions, and the paths it answers (`None`: it is built with a Hermet that does
/// not say). Otherwise why is printed, ending with `stopped`. Every build that writes
/// a record runs it (`hermet build`, the build of `hermet deploy` and of `hermet dev`), and there is no way to leave it
/// out: a record says that the build was checked. A watched rebuild can reuse the check of an identical live build.
pub(crate) fn manifest_checked(
    dir: &Path,
    me: &Resolved,
    built: &Artifacts,
    workerd: &workerd::Checked,
    stopped: &str,
) -> Result<Option<(bool, Option<manifest_check::Paths>)>, String> {
    let site = manifest_check::Site::of(me, &built.modules, &built.main_module)?;
    match manifest_check::check(dir, &site, workerd) {
        manifest_check::Outcome::Passed { sessions, paths } => {
            println!(
                "Manifest: complete (the built Worker was started once in workerd and built it)"
            );
            Ok(Some((sessions, paths)))
        }
        manifest_check::Outcome::Unsupported => {
            println!("Failed: the built Worker cannot be asked whether it completes its manifest: the site builds with a version of the hermet crate older than this check. {stopped}");
            println!("  build the site with the hermet crate of this hermet ({}). With a tag in Cargo.toml: hermet update. With a path, a branch or a commit: change it in Cargo.toml by hand", env!("CARGO_PKG_VERSION"));
            Ok(None)
        }
        manifest_check::Outcome::Stopped(message) => {
            println!("error [build.manifest] the site's manifest stopped when the built Worker started: {message}");
            println!("Failed: the site's manifest is not complete; the Worker would stop at its first request in the same way. {stopped}");
            Ok(None)
        }
        manifest_check::Outcome::Failed(why) => {
            println!("Failed: the check of the manifest ({why}). {stopped}");
            Ok(None)
        }
    }
}

/// Whether a site whose Worker has sessions names the hosts of its routes ([`routes::sessions_not_agreed`]). If not, the
/// problem is printed, ending with `stopped`.
fn sessions_agreed(me: &Resolved, sessions: bool, stopped: &str) -> bool {
    let Some(problem) = routes::sessions_not_agreed(
        &me.domains(),
        &me.routes(),
        &me.shared_session_hosts,
        &me.base_path,
    )
    .filter(|_| sessions) else {
        return true;
    };
    print_text(&[problem]);
    println!("Problems: 1. {stopped}");
    false
}

/// Whether requests reach everything the Worker answers ([`routes::unreachable`]), and the pages under the mode's routes
/// have their files under a route too ([`routes::missing_files`]). If not, the problems are printed, ending with `stopped`.
fn routes_checked(
    dir: &Path,
    me: &Resolved,
    built: &Artifacts,
    paths: Option<&manifest_check::Paths>,
    stopped: &str,
) -> Result<bool, String> {
    let declared = me.routes();
    if declared.is_empty() {
        return Ok(true);
    }
    // "Nothing" and "does not say" are told apart: without the lists, a path that no route covers would go unseen
    let Some(paths) = paths else {
        println!("Failed: the built Worker does not say which paths it answers, so whether its routes cover them is not known: the site builds with a version of the hermet crate older than this hermet. {stopped}");
        println!(
            "  build the site with the hermet crate of this hermet ({})",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(false);
    };
    // The routes are of the host, so the site's paths are compared with its base path before them
    let base = me.base_path.as_str();
    let names: Vec<&str> = built
        .public
        .iter()
        .flat_map(|(entries, _, _)| entries.iter().map(|e| e.path.as_str()))
        .collect();
    let mut generated = Vec::new();
    for file in names.iter().filter(|file| file.ends_with(".html")) {
        let path = dir.join(PUBLIC_DIR).join(&file[1..]);
        let html = fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        // /docs/index.html is served at /docs/, and /about.html at /about
        let url = file
            .strip_suffix("index.html")
            .filter(|url| url.ends_with('/'))
            .unwrap_or_else(|| file.trim_end_matches(".html"));
        generated.push((format!("{base}{url}"), html));
    }
    let files: Vec<String> = names.iter().map(|file| format!("{base}{file}")).collect();
    let rendered: Vec<String> = paths.pages.iter().map(|p| format!("{base}{p}")).collect();
    let endpoints: Vec<String> = paths
        .endpoints
        .iter()
        .map(|endpoint| match endpoint.split_once(':') {
            Some((method, path)) => format!("{method}:{base}{path}"),
            None => endpoint.clone(),
        })
        .collect();
    let pages = routes::Pages {
        rendered: &rendered,
        generated: &generated,
        files: &files,
        base_path: base,
    };
    // On its workers.dev address, a preview URL or a custom domain, the Worker answers every path
    // (asked with a route in the mode, so what the Worker has now makes no difference to workers.dev)
    let addresses = me.addresses(None);
    let elsewhere = !me.domains().is_empty() || addresses.workers_dev || addresses.preview_urls;
    print_text(&routes::unused(&declared, &endpoints, &pages));
    let mut problems = if elsewhere {
        Vec::new()
    } else {
        routes::unreachable(&declared, &endpoints, &pages)
    };
    problems.extend(routes::missing_files(&me.domains(), &declared, &pages));
    print_text(&problems);
    if !problems.is_empty() {
        println!("Problems: {}. {stopped}", problems.len());
    }
    Ok(problems.is_empty())
}

/// The checks of a build that a deploy may send, and then its record. Every build that writes such a record goes through
/// here (`hermet build`, `hermet deploy`, and `hermet dev` where it builds as they do), so `hermet deploy --no-build`
/// sends only what passed them. On success, whether the Worker uses sessions. Otherwise why is printed.
fn checked_and_recorded(
    dir: &Path,
    me: &Resolved,
    mode: &str,
    built: &Artifacts,
    workerd: &workerd::Checked,
    stopped: &str,
) -> Result<Option<bool>, String> {
    let Some((sessions, paths)) = manifest_checked(dir, me, built, workerd, stopped)? else {
        return Ok(None);
    };
    if !sessions_agreed(me, sessions, stopped)
        || !routes_checked(dir, me, built, paths.as_ref(), stopped)?
    {
        return Ok(None);
    }
    built.record(mode, me).write(
        dir,
        Facts {
            sessions,
            development: false,
        },
    )?;
    Ok(Some(sessions))
}

/// One mode's build, read from the site folder, for `hermet dev`.
pub(crate) struct Built {
    /// Kept by the live server to recognize the exact build that passed the manifest check.
    pub(crate) record: (Record, Facts),
    pub(crate) me: Resolved,
    pub(crate) mode: String,
    /// The Worker's files by module name, with their contents
    pub(crate) modules: BTreeMap<String, Module>,
    /// The module name of `main`
    pub(crate) main_module: String,
    /// With public files: their list, and the contents of `_headers` and `_redirects`
    pub(crate) public: Option<(Vec<assets::Entry>, Option<String>, Option<String>)>,
}

/// What `hermet dev` runs. Without `no_build` it is built here as `hermet build` does (same checks, same steps, the record
/// written), but for development ([`builds_for_development`]): the Worker is not optimized, and the record says so, which
/// keeps `hermet deploy --no-build` from sending it. With `no_build`, the build in place is read, of either kind, and must
/// be one build's output for this mode and configuration (the build record, as for `hermet deploy --no-build`).
/// `None` if something stopped it (the reason is printed).
///
/// `unsupported`: what `hermet dev` cannot serve in this configuration, if anything. It is asked right after the
/// checks, before the build record is removed and before anything is built: a site it cannot serve is not built first.
/// `workerd`: the one the caller starts afterwards, which the check of the manifest runs too.
pub(crate) fn built_for_dev(
    dir: &Path,
    env: Option<&str>,
    no_build: bool,
    live: Option<&(Record, Facts)>,
    workerd: &workerd::Checked,
    unsupported: impl Fn(&Resolved, &str) -> Result<Option<String>, String>,
) -> Result<Option<Built>, String> {
    const STOPPED: &str = "Nothing was started";
    let Some(Checked {
        me,
        worker_build,
        mode,
        ..
    }) = guard(dir, env, !no_build, true, STOPPED)?
    else {
        return Ok(None);
    };
    if let Some(why) = unsupported(&me, &mode)? {
        println!("Failed: {why}. {STOPPED}");
        return Ok(None);
    }
    let development = !no_build && builds_for_development(dir, &me)?;
    if !no_build {
        record::remove(dir)?;
        if !run_build(
            dir,
            &me,
            worker_build.as_deref(),
            &mode,
            development,
            STOPPED,
        )? {
            return Ok(None);
        }
    }
    let Some(found) = artifacts(dir, &me, no_build, STOPPED)? else {
        return Ok(None);
    };
    let record = found.record(&mode, &me);
    let facts = if no_build {
        match record.check_for_dev(dir) {
            Ok(facts) => facts,
            Err(why) => {
                println!("Failed: {why}. {STOPPED}");
                println!("  build again with hermet build --mode {mode}, or run hermet dev without --no-build");
                return Ok(None);
            }
        }
    } else {
        // The server still serves its own snapshot. Check any changed build in a separate
        // workerd before replacing it, even when the previous on-disk record was removed.
        match live {
            // The same files and configuration, so the checks of that build are the checks of this one. A build that a
            // deploy may send is taken from another such build only: a development build passed fewer checks
            Some((previous, passed))
                if previous == &record && (development || !passed.development) =>
            {
                let facts = Facts {
                    sessions: passed.sessions,
                    development,
                };
                record.write(dir, facts)?;
                facts
            }
            _ if development => {
                let Some((sessions, _)) = manifest_checked(dir, &me, &found, workerd, STOPPED)?
                else {
                    return Ok(None);
                };
                let facts = Facts {
                    sessions,
                    development,
                };
                record.write(dir, facts)?;
                facts
            }
            _ => {
                let Some(sessions) =
                    checked_and_recorded(dir, &me, &mode, &found, workerd, STOPPED)?
                else {
                    return Ok(None);
                };
                Facts {
                    sessions,
                    development,
                }
            }
        }
    };
    let Artifacts {
        public,
        modules,
        main_module,
    } = found;
    Ok(Some(Built {
        me,
        mode,
        modules,
        main_module,
        public,
        record: (record, facts),
    }))
}

/// `hermet build [--mode <name>]`: builds a site configured in Rust for one mode, without a Cloudflare token and without
/// calling any API. Runs the same checks as `hermet check --deploy`, then the same build as `hermet deploy` (worker-build, or
/// static generation), checks the output as a deploy would, and writes the build record ([`crate::record`]).
/// `hermet deploy --no-build --mode <name>` then sends exactly that output.
pub(crate) fn build(args: &[String]) -> Result<ExitCode, String> {
    const STOPPED: &str = "No build record was written";
    let (env, dir, rest) = common(args, "build")?;
    if let Some(extra) = rest.first() {
        return Err(format!("build: unexpected argument: {extra}"));
    }
    let Some(Checked {
        me,
        worker_build,
        mode,
        ..
    }) = guard(&dir, env.as_deref(), true, true, "Nothing was built")?
    else {
        return Ok(ExitCode::from(1));
    };
    // From here until the record is written again, what is in the site folder is not one finished build's output
    record::remove(&dir)?;
    if !run_build(&dir, &me, worker_build.as_deref(), &mode, false, STOPPED)? {
        return Ok(ExitCode::from(1));
    }
    let Some(built) = artifacts(&dir, &me, false, STOPPED)? else {
        return Ok(ExitCode::from(1));
    };
    if checked_and_recorded(
        &dir,
        &me,
        &mode,
        &built,
        &workerd::Checked::default(),
        STOPPED,
    )?
    .is_none()
    {
        return Ok(ExitCode::from(1));
    }
    println!(
        "Built mode {mode}: {} Worker files{}",
        built.modules.len(),
        built
            .public
            .as_ref()
            .map(|(e, _, _)| format!(", {} public files", e.len()))
            .unwrap_or_default()
    );
    println!("Build record: {} (it describes the folder of main{}; deploy them together with hermet deploy --no-build --mode {mode})", record::FILE, if built.public.is_some() { format!(" and {PUBLIC_DIR}") } else { String::new() });
    Ok(ExitCode::SUCCESS)
}

/// Called only when deploy has a token and is about to build. The warning never needs the token itself.
fn deploy_build_warning(os: &str) -> Option<&'static str> {
    match os {
        "macos" | "windows" => Some("hermet: warning: this deploy builds the site with CLOUDFLARE_API_TOKEN set in the CLI environment. For an interactive deploy, unset CLOUDFLARE_API_TOKEN and CF_API_TOKEN and use `hermet deploy --token-prompt` next time. For separate jobs, run `hermet build` without the token, then set it only for `hermet deploy --no-build` for the same site and mode."),
        _ => None,
    }
}

/// An environment token keeps the original order: select the account before a build or before reading a
/// secret. For explicit input, only request the token when the local operation has succeeded.
pub(crate) fn prepare_and_connect<T>(
    auth: Authentication,
    me: &Resolved,
    words: &Words,
    prepare: impl FnOnce() -> Result<Option<T>, String>,
) -> Result<Option<(Api, T)>, String> {
    match auth {
        Authentication::Environment(credentials) => {
            let Some(api) = connect(credentials, me, words) else {
                return Ok(None);
            };
            Ok(prepare()?.map(|value| (api, value)))
        }
        Authentication::Deferred { .. } => {
            let Some(value) = prepare()? else {
                return Ok(None);
            };
            Ok(connect(auth.acquire(me.account_id())?, me, words).map(|api| (api, value)))
        }
    }
}

pub(crate) fn deploy(args: &[String]) -> Result<ExitCode, String> {
    // Take out --no-build before common rejects it as an unknown argument
    let no_build = args.iter().any(|a| a == "--no-build");
    let args: Vec<String> = args
        .iter()
        .filter(|a| *a != "--no-build")
        .cloned()
        .collect();
    let Options {
        env,
        dir,
        rest,
        input,
    } = options(&args, "deploy", true)?;
    if let Some(extra) = rest.first() {
        return Err(format!("deploy: unexpected argument: {extra}"));
    }
    let auth = Authentication::prepare(&dir, input)?;
    if no_build {
        println!("--no-build: skipping the build and static generation. Deploying the existing build/ and {PUBLIC_DIR} as they are");
    }
    let Some(Checked {
        me,
        worker_build,
        mode,
        words,
        ..
    }) = guard(&dir, env.as_deref(), !no_build, true, NO_API)?
    else {
        return Ok(ExitCode::from(1));
    };
    let name = worker_name(&me)?;
    let script = format!("/workers/scripts/{name}");
    // Build the cron body before sending anything (a bad shape stops here; never silently send an empty array, which would clear the schedules)
    let schedules = me.schedules_json()?;
    const NOTHING_WRITTEN: &str = "Nothing was written to Cloudflare";
    let (
        api,
        (
            Artifacts {
                public: asset_entries,
                modules,
                main_module,
            },
            sessions,
        ),
    ) = if no_build {
        // The artifacts in place are read and checked against the build record before the account is looked up: if they
        // are not one build's output for this mode and configuration, no API is called at all
        let Some(found) = artifacts(&dir, &me, true, NOTHING_WRITTEN)? else {
            return Ok(ExitCode::from(1));
        };
        let sessions = match found.record(&mode, &me).check_for_deploy(&dir) {
            Ok(sessions) => sessions,
            Err(why) => {
                println!("Failed: {why}. {NO_API}");
                println!("  build again with hermet build --mode {mode} (with the same environment variables as this deploy), and pass the folder of main, {PUBLIC_DIR} and {} on together", record::FILE);
                return Ok(ExitCode::from(1));
            }
        };
        // Asked again: the record of an earlier Hermet was written without this check
        if !sessions_agreed(&me, sessions, NO_API) {
            return Ok(ExitCode::from(1));
        }
        let Some(api) = connect(auth.acquire(me.account_id())?, &me, &words) else {
            return Ok(ExitCode::from(1));
        };
        (api, (found, sessions))
    } else {
        let warn = matches!(auth, Authentication::Environment(_));
        let Some(result) = prepare_and_connect(auth, &me, &words, || {
            record::remove(&dir)?;
            if warn {
                if let Some(warning) = deploy_build_warning(std::env::consts::OS) {
                    eprintln!("{warning}");
                }
            }
            if !run_build(
                &dir,
                &me,
                worker_build.as_deref(),
                &mode,
                false,
                NOTHING_WRITTEN,
            )? {
                return Ok(None);
            }
            let Some(built) = artifacts(&dir, &me, false, NOTHING_WRITTEN)? else {
                return Ok(None);
            };
            // The build is complete, so it can also be sent later with --no-build.
            Ok(checked_and_recorded(
                &dir,
                &me,
                &mode,
                &built,
                &workerd::Checked::default(),
                NOTHING_WRITTEN,
            )?
            .map(|sessions| (built, sessions)))
        })?
        else {
            return Ok(ExitCode::from(1));
        };
        result
    };
    let public = dir.join(PUBLIC_DIR);
    let receives_email = receives_email(&modules)?;
    println!(
        "Target: {name} ({}). Modules to upload: {}, {} bytes",
        words.target,
        modules.len(),
        modules.values().map(|m| m.bytes.len()).sum::<usize>()
    );

    // Always check the token and the queues. Only sites that may need a key have to list secrets before the upload.
    // The token's result comes first, as it explains the failures of the other reads; then the queues'.
    let domains_wanted = Wanted::of(&me);
    let declared_routes = me.routes();
    let (access_res, (queue_res, keys_res), routes_res) = std::thread::scope(|s| {
        let routes = s.spawn(|| routes::plan(&api, &name, &declared_routes, &me.routes_detached));
        let token = s.spawn(|| check_access(&api, &name, domains_wanted.as_ref()));
        let reads = preflight(&api, &me, &name, sessions.then_some(script.as_str()));
        (
            token.join().expect("token check thread panicked"),
            reads,
            routes.join().expect("routes plan thread panicked"),
        )
    });
    let (worker, domains_planned) = match access_res {
        Ok((worker, notes, planned)) => {
            for note in &notes {
                println!("Token: {note}");
            }
            (worker, planned)
        }
        Err((what, why)) => {
            println!("Failed: {what} ({why}). {NOTHING_WRITTEN}");
            return Ok(ExitCode::from(1));
        }
    };
    // What cloudflare.rs leaves out stays as it is, so what it is has to be known. It is not guessed: a guess could open
    // an address that was closed
    let now = match worker {
        access::Worker::Exists(now) => now,
        access::Worker::New | access::Worker::Unknown => None,
    };
    let is_new = worker == access::Worker::New;
    if now.is_none() && !is_new && (me.keeps_workers_dev() || me.keeps_preview_urls()) {
        let missing = unwritten_calls(&me, "true or false");
        println!("Failed: workers.dev settings (Cloudflare did not say whether the Worker's workers.dev address and preview URLs are on, and {} does not set them, so what to keep is not known). {NOTHING_WRITTEN}", hermet_build::CONFIG_RS);
        println!(
            "  run the same command again, or write {missing} on the Worker in {}",
            hermet_build::CONFIG_RS
        );
        return Ok(ExitCode::from(1));
    }
    let mut addresses = me.addresses(now);
    let queue_plan = match queue_res {
        Ok(plan) => plan,
        Err(why) => {
            println!("Failed: queues ({why}). {NOTHING_WRITTEN}");
            return Ok(ExitCode::from(1));
        }
    };

    let route_plan = match routes_res {
        Ok(plan) => plan,
        Err(why) => {
            println!("Failed: routes ({why}). {NOTHING_WRITTEN}");
            return Ok(ExitCode::from(1));
        }
    };
    for note in &route_plan.notes {
        println!("Route: {note}");
    }

    // A site with sessions and no key gets its first one with the code that reads it. Never make a key
    // on a guess: that could replace the one the Worker's sessions were signed with.
    let worker_exists = matches!(&keys_res, Ok(Some(SessionKeys::Numbers(_))));
    let first_key = match keys_res {
        Ok(None) => None,
        Ok(Some(SessionKeys::Numbers(numbers))) if !numbers.is_empty() => None,
        Ok(Some(_)) => Some(new_session_key()?),
        Err(why) => {
            println!("Failed: session key (the names of the Worker's secrets could not be read: {why}). {NOTHING_WRITTEN}");
            return Ok(ExitCode::from(1));
        }
    };
    let first_key_name = hermet_syntax::session_key_name(1);

    let mut done: Vec<&str> = Vec::new();
    let fail = |step: &str, why: String, done: &[&str]| {
        print_failure(step, &why, done, &[]);
        Ok(ExitCode::from(1))
    };
    // A failure Hermet explains by its code (`codes`): the explanation takes the place of the line that says to run
    // the same command again, as each says what to change first (or, for a change that ran beside this one, to run
    // it again)
    let fail_explained = |step: &str, why: String, explained: &[String], done: &[&str]| {
        println!("Failed: {step} ({why})");
        for line in explained {
            println!("  {line}");
        }
        println!(
            "  steps already applied: {}",
            if done.is_empty() {
                "none".to_string()
            } else {
                done.join(", ")
            }
        );
        if explained.is_empty() {
            println!("  run the same command again to complete all steps");
        }
        Ok(ExitCode::from(1))
    };
    let step = |r: Result<Reply, String>| match r {
        Ok(reply) if reply.ok() => Ok(reply),
        Ok(reply) => Err(reply.describe()),
        Err(e) => Err(e),
    };

    // Step 0: public files (only with [assets]). If it fails, the Worker is not sent (the new Worker is not published)
    let uploaded = match &asset_entries {
        None => None,
        Some((entries, headers, redirects)) => {
            match assets::upload(&api, &name, &public, entries) {
                Ok(u) => {
                    // The parity CI records the mode and count actually used from this line (a script that compares deploys reads it)
                    match u.mode {
                    Some(mode) => println!("Uploaded public files: sent {} (mode: {}, {} requests; {} were already on Cloudflare)", u.sent, mode.label(), u.requests, entries.len() - u.sent.min(entries.len())),
                    None => println!("Uploaded public files: sent 0 (the manifest has {}; nothing to send, so the upload session response is the completion token)", entries.len()),
                }
                    done.push("public file upload");
                    // Use the contents read during the checks as is (do not read them again)
                    Some(AssetsUpload {
                        jwt: u.jwt,
                        headers: headers.clone(),
                        redirects: redirects.clone(),
                    })
                }
                Err(why) => {
                    return fail(
                        "public file upload (no new Worker was published)",
                        why,
                        &done,
                    )
                }
            }
        }
    };

    // The Worker is removed from the queues the mode declares as detached (triggers::queue_detached) before the new
    // Worker is sent: the Worker that is live until then still handles their messages, and the new one may not.
    // From then on the messages wait in the queue
    if !queue_plan.detach.is_empty() {
        if let Err((queue, why)) = detach_queues(&api, &queue_plan.detach) {
            return fail(
                &format!("queue consumers: detaching from {queue} (no new Worker was published)"),
                why,
                &done,
            );
        }
        done.push("queue consumers detached");
    }

    // Step 1: the Worker (JS and Wasm sent as multiple modules, not bundled). With public files, also their completion token, _headers, and _redirects
    let key_sent: Vec<(&str, &str)> = first_key
        .iter()
        .map(|key| (first_key_name.as_str(), key.as_str()))
        .collect();
    let metadata = me.upload_metadata_with_secrets(&main_module, uploaded.as_ref(), &key_sent);
    let form: Vec<(String, &[u8], &'static str)> = modules
        .iter()
        .map(|(n, m)| (n.clone(), m.bytes.as_slice(), m.mime))
        .collect();
    let sent = api.call(
        "PUT",
        &script,
        &[],
        Body::Form {
            metadata: &metadata,
            modules: &form,
        },
    );
    // An upload that carried a new key is described without any text of the answer (its status, its numeric codes
    // and what Hermet writes itself), whether or not it was refused: an answer can repeat what it was sent, and what
    // is printed goes into the logs of CI runs. A Worker that exists can be given its key without an upload, and
    // the deploy after that carries none, so the answer is shown in full then
    let known_classes: Vec<String> = me
        .durable_object_classes()
        .into_iter()
        .map(|class| class.name)
        .chain(
            target::WEBSOCKET_OBJECTS
                .iter()
                .map(|(_, name)| name.to_string()),
        )
        .collect();
    let key_hint = |flag: &str| {
        if worker_exists {
            format!("  to see the full error on the next deploy, run hermet session-key add{flag} first. This adds a secret and deploys a new Worker version with the current code")
        } else {
            "  the key in this upload is not used again: the next deploy makes another".to_string()
        }
    };
    // Cloudflare compares the declared Durable Object classes with the ones that exist before it takes the Worker. A
    // refusal is about cloudflare.rs or the code, so running the same command again would not help: said as such
    let quoted = if first_key.is_some() {
        Some(known_classes.as_slice())
    } else {
        None
    };
    if let Some(refused) = sent
        .as_ref()
        .ok()
        .filter(|reply| !reply.ok())
        .and_then(|reply| classes_refused(reply.json.as_ref(), &me.label(), quoted))
    {
        println!("Failed: Worker upload. Cloudflare refused the Durable Object classes, and no new Worker was published");
        for line in &refused {
            println!("  - {line}");
        }
        if first_key.is_some() {
            println!("  Cloudflare's message is not shown, because this upload carried the Worker's new session key");
            println!("{}", key_hint(&words.flag));
        }
        println!(
            "  steps already applied: {}",
            if done.is_empty() {
                "none".to_string()
            } else {
                done.join(", ")
            }
        );
        println!(
            "  nothing was created, renamed or deleted. Change {} or the code, and deploy again",
            hermet_build::CONFIG_RS
        );
        return Ok(ExitCode::from(1));
    }
    // What Hermet knows of the codes of a refusal (`codes`), from the codes and what was sent: no text of the answer,
    // so it is said also where the answer is not shown
    let explained = |reply: &Reply| {
        let sent = codes::Upload {
            worker: &name,
            modules: modules
                .iter()
                .map(|(name, module)| (name.as_str(), module.bytes.len()))
                .collect(),
            vars: me.var_sizes(),
            secrets: key_sent.len(),
        };
        codes::upload(&reply.codes(), &sent)
    };
    let classes = match sent {
        Ok(reply) if reply.ok() => ClassChanges::of(reply.result(), quoted),
        Ok(reply) if first_key.is_some() => {
            let failed = fail_explained(
                "Worker upload",
                reply.describe_upload(true),
                &explained(&reply),
                &done,
            );
            println!("{}", key_hint(&words.flag));
            return failed;
        }
        Ok(reply) => {
            return fail_explained(
                "Worker upload",
                reply.describe_upload(false),
                &explained(&reply),
                &done,
            )
        }
        Err(why) => return fail("Worker upload", why, &done),
    };
    done.push("Worker upload");
    if first_key.is_some() {
        println!("Session key: this Worker had none, so {first_key_name} was made and set with this upload (a secret: Cloudflare keeps the value, and it is written nowhere else). Later deploys leave it as it is");
    }
    // What Cloudflare did to the Durable Object classes is said here, not with the result at the end: it is done once
    // the upload is taken, and a later step that fails ends the deploy without a result. A class deleted with its data
    // must not go unsaid then. Nothing is printed for a Worker without a class, and when nothing was done or noted
    let class_lines =
        classes.lines(me.revocation_record() == Some(target::RevocationRecord::DeleteData));
    if !class_lines.is_empty() {
        println!("Worker uploaded. Durable Object classes (in effect from this upload on, also if a later step fails):");
        for line in &class_lines {
            println!("  {line}");
        }
    }

    // workers.dev and preview URLs. On a new Worker that gets them by default, they are set here and not as the last
    // step: Cloudflare makes a Worker with both off, and the next deploy could not tell that from an owner's choice if a
    // step between failed. There is no domain and no route to wait for then
    let set_addresses = |addresses: Addresses| {
        step(api.call(
            "POST",
            &format!("{script}/subdomain"),
            &["Cloudflare-Workers-Script-Api-Date: 2025-08-01"],
            Body::Json(&addresses.json()),
        ))
    };
    let addresses_first =
        is_new && (me.keeps_workers_dev() || (me.keeps_preview_urls() && addresses.preview_urls));
    if addresses_first {
        if let Err(why) = set_addresses(addresses) {
            print_failure("workers.dev settings", &why, &done, &[]);
            println!("  the Worker exists now, and a deploy does not turn on what is off on a Worker that exists. If the next one says \"disabled\", write {} on the Worker in {}", unwritten_calls(&me, "true"), hermet_build::CONFIG_RS);
            return Ok(ExitCode::from(1));
        }
        done.push("workers.dev settings");
    }

    // Steps 2 & 3 (independent post-upload writes): cron triggers, declared queue consumers, and custom domains run
    // concurrently before step 4 (workers.dev settings). Each branch's success is recorded in `done`, and failures are
    // reported in deterministic precedence order: cron triggers -> queue consumers -> custom domains.
    // The custom domains that were removed are surfaced even on partial failure, because a
    // retry will no longer see those removals, and so are the ones that a retry would remove.
    let domains = me.domains();
    let post = apply_post_upload(
        &api,
        &script,
        &name,
        &schedules,
        &queue_plan.attach,
        domains_wanted
            .as_ref()
            .map(|wanted| (wanted, domains_planned.as_slice())),
    );
    if post.cron.is_ok() {
        done.push("cron triggers");
    }
    if matches!(post.queues, Some(Ok(()))) {
        done.push("queue consumers");
    }
    let (changes, domains_err) = match post.domains {
        Some((changes, Ok(()))) => {
            done.push("custom domains");
            (changes, None)
        }
        Some((changes, Err(why))) => (changes, Some(why)),
        None => (Changes::default(), None),
    };
    let fail_with_removed = |step: &str, why: String, done: &[&str]| {
        print_failure(step, &why, done, &changes.failure_lines());
        Ok(ExitCode::from(1))
    };
    if let Err(why) = post.cron {
        return fail_with_removed("cron triggers", why, &done);
    }
    if let Some(Err((consumer, queue, why))) = post.queues {
        return fail_with_removed(
            &format!("queue consumers: {consumer} on {queue}"),
            why,
            &done,
        );
    }
    if let Some(why) = domains_err {
        return fail_with_removed(
            "custom domains (workers.dev and the preview URLs were not changed)",
            why,
            &done,
        );
    }

    // Then the routes, added before any is removed, and before workers.dev is set: a site that answers there keeps that
    // address when its first route cannot be added
    if !declared_routes.is_empty() || !me.routes_detached.is_empty() {
        if let Err(why) = routes::apply(&api, &name, &route_plan) {
            return fail_with_removed(
                "routes (workers.dev and the preview URLs were not changed)",
                why,
                &done,
            );
        }
        done.push("routes");
    }

    // Step 4: workers.dev and preview URLs. On a Worker that exists, what cloudflare.rs leaves out is read again here:
    // the steps before can take minutes, and the owner may have changed it in the dashboard since the first read.
    // Cloudflare has no call that sets one of the two and keeps the other, so nothing is sent when nothing would change
    let (keeps_workers_dev, keeps_preview_urls) = (me.keeps_workers_dev(), me.keeps_preview_urls());
    let mut unread = None;
    if !is_new && (keeps_workers_dev || keeps_preview_urls) {
        let again = match access::worker(&api, &name) {
            Ok(access::Worker::Exists(Some(now))) => Ok(now),
            Ok(_) => Err(
                "Cloudflare did not say whether the two are on when asked again at the end"
                    .to_string(),
            ),
            Err(why) => Err(why),
        };
        match again {
            Ok(now) => {
                addresses = me.addresses(Some(now));
                if addresses != now {
                    if let Err(why) = set_addresses(addresses) {
                        return fail_with_removed("workers.dev settings", why, &done);
                    }
                }
            }
            // Both stay as they are, so there is nothing to set: only the result is less sure
            Err(why) if keeps_workers_dev && keeps_preview_urls => unread = Some(why),
            Err(why) => {
                return fail_with_removed(
                    "workers.dev settings",
                    format!("{why}. What to keep is not known, so neither was changed"),
                    &done,
                )
            }
        }
    } else if !addresses_first {
        if let Err(why) = set_addresses(addresses) {
            return fail_with_removed("workers.dev settings", why, &done);
        }
    }

    report(
        &api,
        &me,
        addresses,
        is_new,
        &name,
        &script,
        &words,
        &domains,
        &changes,
        &queue_plan,
        &route_plan,
    );
    if let Some(why) = unread {
        println!("  warning: workers.dev and the preview URLs were left as they are, and are shown as they were when the deploy began ({why})");
    }
    // The address without the slash at its end, on the hosts where only a route brings requests here
    if !me.base_path.is_empty() {
        let mut hosts: Vec<&str> = declared_routes
            .iter()
            .filter_map(|route| route.strip_suffix(&format!("{}/*", me.base_path)))
            .filter(|host| !domains.iter().any(|d| d == host))
            .collect();
        hosts.sort_unstable();
        hosts.dedup();
        for host in hosts {
            match routes::without_slash(&api, host, &me.base_path) {
                None => println!(
                    "  https://{host}{0} goes to {0}/ and keeps its query",
                    me.base_path
                ),
                Some(why) => println!("  warning: {why}"),
            }
        }
    }
    // Which addresses bring email to this Worker is set at Cloudflare, and a deploy neither reads nor changes it
    if receives_email {
        println!("  incoming email: this Worker has a handler. The addresses that go to it are set in the Cloudflare dashboard (Email Routing, a routing rule with the action \"Send to a Worker\"); hermet deploy does not read or change them");
    }
    Ok(ExitCode::SUCCESS)
}

fn format_failure(step: &str, why: &str, done: &[&str], domain_lines: &[String]) -> String {
    let mut out = format!("Failed: {step} ({why})\n");
    out.push_str(&format!(
        "  steps already applied: {}\n",
        if done.is_empty() {
            "none".to_string()
        } else {
            done.join(", ")
        }
    ));
    for line in domain_lines {
        out.push_str(&format!("  {line}\n"));
    }
    out.push_str("  run the same command again to complete all steps\n");
    out
}

fn print_failure(step: &str, why: &str, done: &[&str], domain_lines: &[String]) {
    print!("{}", format_failure(step, why, done, domain_lines));
}

/// Maximum number of independent Cloudflare API requests run concurrently in one batch.
const MAX_API_CONCURRENCY: usize = 4;

fn api_ok(r: Result<Reply, String>) -> Result<Reply, String> {
    match r {
        Ok(reply) if reply.ok() => Ok(reply),
        Ok(reply) => Err(reply.describe()),
        Err(e) => Err(e),
    }
}

/// Runs `f` over `items` with at most [`MAX_API_CONCURRENCY`] scoped worker threads, preserving input order.
/// Skips thread spawning for 0 or 1 item, stops unstarted items on error, waits for in-flight items to finish,
/// and returns the lowest-index error deterministically when multiple in-flight items fail.
pub(crate) fn run_bounded<'a, T, R, E, F>(items: &'a [T], f: F) -> Result<Vec<R>, E>
where
    T: Sync,
    R: Send,
    E: Send,
    F: Fn(&'a T) -> Result<R, E> + Sync,
{
    match items.len() {
        0 => return Ok(Vec::new()),
        1 => return f(&items[0]).map(|r| vec![r]),
        _ => {}
    }
    let workers = items.len().min(MAX_API_CONCURRENCY);
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let first_err: Mutex<Option<(usize, E)>> = Mutex::new(None);
    let results: Mutex<Vec<Option<R>>> = Mutex::new((0..items.len()).map(|_| None).collect());

    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                if failed.load(Ordering::Acquire) {
                    break;
                }
                let idx = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(idx) else {
                    break;
                };
                match f(item) {
                    Ok(val) => {
                        results.lock().unwrap()[idx] = Some(val);
                    }
                    Err(err) => {
                        failed.store(true, Ordering::Release);
                        keep_lowest(&mut first_err.lock().unwrap(), idx, err);
                        break;
                    }
                }
            });
        }
    });

    if let Some((_, err)) = first_err.into_inner().unwrap() {
        return Err(err);
    }
    Ok(results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|r| r.expect("every item completed without error"))
        .collect())
}

/// Keeps the error of the lowest index in `slot`, whichever order the errors come in.
fn keep_lowest<E>(slot: &mut Option<(usize, E)>, idx: usize, err: E) {
    if slot.as_ref().is_none_or(|(best, _)| idx < *best) {
        *slot = Some((idx, err));
    }
}

fn detach_queues<'a>(api: &Api, detach: &'a [Detach]) -> Result<(), (&'a str, String)> {
    run_bounded(detach, |gone| {
        api_ok(api.call(
            "DELETE",
            &format!("/queues/{}/consumers/{}", gone.queue_id, gone.consumer_id),
            &[],
            Body::None,
        ))
        .map(|_| ())
        .map_err(|why| (gone.queue.as_str(), why))
    })
    .map(|_| ())
}

fn attach_queues<'a>(
    api: &Api,
    name: &str,
    attach: &'a [Attach],
) -> Result<(), (&'a str, &'a str, String)> {
    run_bounded(attach, |wanted| {
        let body = wanted.consumer.api_json_with(name, &wanted.settings);
        let sent = match &wanted.consumer_id {
            Some(id) => api.call(
                "PUT",
                &format!("/queues/{}/consumers/{id}", wanted.queue_id),
                &[],
                Body::Json(&body),
            ),
            None => api.call(
                "POST",
                &format!("/queues/{}/consumers", wanted.queue_id),
                &[],
                Body::Json(&body),
            ),
        };
        api_ok(sent).map(|_| ()).map_err(|why| {
            (
                wanted.consumer.consumer.as_str(),
                wanted.consumer.queue.as_str(),
                why,
            )
        })
    })
    .map(|_| ())
}

struct PostUploadOutcome {
    cron: Result<(), String>,
    queues: Option<Result<(), (String, String, String)>>,
    domains: Option<(Changes, Result<(), String>)>,
}

/// Runs the independent post-upload steps (cron triggers, queue consumers, custom domains) concurrently when more than
/// one branch is active, skipping thread spawning when only cron triggers need to run.
fn apply_post_upload(
    api: &Api,
    script: &str,
    name: &str,
    schedules: &str,
    attach: &[Attach],
    domains: Option<(&Wanted, &[Removal])>,
) -> PostUploadOutcome {
    let run_cron = || {
        api_ok(api.call(
            "PUT",
            &format!("{script}/schedules"),
            &[],
            Body::Json(schedules),
        ))
        .map(|_| ())
    };
    let has_attach = !attach.is_empty();
    let has_domains = domains.is_some();

    if !has_attach && !has_domains {
        return PostUploadOutcome {
            cron: run_cron(),
            queues: None,
            domains: None,
        };
    }

    std::thread::scope(|s| {
        let queues_handle = has_attach.then(|| {
            s.spawn(|| {
                attach_queues(api, name, attach).map_err(|(consumer, queue, why)| {
                    (consumer.to_string(), queue.to_string(), why)
                })
            })
        });
        let domains_handle = domains
            .map(|(wanted, planned)| s.spawn(move || domains::set(api, name, wanted, planned)));
        let cron = run_cron();
        let queues = queues_handle.map(|h| h.join().expect("queue attach thread panicked"));
        let domains = domains_handle.map(|h| h.join().expect("custom domains thread panicked"));
        PostUploadOutcome {
            cron,
            queues,
            domains,
        }
    })
}

/// What a Worker has of session keys.
pub(crate) enum SessionKeys {
    /// The Worker does not exist yet
    NoWorker,
    /// The numbers of its session keys (the secrets named `HERMET_SESSION_KEY_<number>`), in ascending order
    Numbers(Vec<u32>),
}

/// Reads which session keys a Worker has, from the names of its secrets (the values cannot be read back). `Err`
/// when the names could not be read: the caller must then write nothing that depends on them.
pub(crate) fn session_keys(api: &Api, script: &str) -> Result<SessionKeys, String> {
    let reply = api.call("GET", &format!("{script}/secrets"), &[], Body::None)?;
    if reply.codes().contains(&access::NO_SUCH_WORKER) {
        return Ok(SessionKeys::NoWorker);
    }
    if !reply.ok() {
        return Err(reply.describe());
    }
    let names = reply
        .result()
        .and_then(secret_names)
        .ok_or("the list of secrets is not in the expected form")?;
    let mut numbers: Vec<u32> = names
        .iter()
        .filter_map(|name| hermet_syntax::session_key_number(name))
        .collect();
    numbers.sort_unstable();
    Ok(SessionKeys::Numbers(numbers))
}

/// A new session key: 32 bytes from the operating system's random source, in the form the Worker reads.
pub(crate) fn new_session_key() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| {
        format!("cannot make a session key: the operating system gave no random bytes ({e})")
    })?;
    Ok(hermet_syntax::session_key_value(&bytes))
}

/// The code of the API error for an upload whose Durable Object classes Cloudflare refuses (seen on Cloudflare 2026-12-11).
const CLASSES_REFUSED: i64 = 100402;

/// The class of the record of each user's WebSocket connections and revocations: the second of Hermet's two.
const RECORD_CLASS: &str = target::WEBSOCKET_OBJECTS[1].1;

/// Why Cloudflare refused the Durable Object classes of an upload, one line per class, or `None` when the refusal is
/// about something else. Each line is Cloudflare's own sentence, which speaks of `exports` as the upload has it; for a
/// class that exists and is declared in no form, what to write in `cloudflare.rs` comes first.
///
/// `carried_key` is set when the upload carried a new session key: the lines then hold no text of the answer.
/// What they say is Hermet's own, chosen by the numeric code and by a scenario compared with the ones Hermet knows;
/// a class is named only when it is one of the given names (the mode's classes and Hermet's two).
fn classes_refused(
    answer: Option<&Json>,
    mode: &str,
    carried_key: Option<&[String]>,
) -> Option<Vec<String>> {
    let errors = answer
        .and_then(|j| j.get("errors"))
        .map(Json::list)
        .unwrap_or_default();
    let error = errors
        .iter()
        .find(|e| e.get("code").and_then(Json::number) == Some(CLASSES_REFUSED as f64))?;
    let details = error
        .get("meta")
        .and_then(|m| m.get("details"))
        .map(Json::list)
        .unwrap_or_default();
    let text = |d: &Json, key: &str| {
        d.get(key)
            .and_then(Json::str)
            .unwrap_or_default()
            .to_string()
    };
    if let Some(known) = carried_key {
        let lines: Vec<String> = details
            .iter()
            .map(|d| {
                let class = text(d, "class");
                let orphaned = text(d, "scenario") == "orphaned_provisioned_namespace";
                match known.iter().find(|name| **name == class) {
                    Some(class) if orphaned && class == RECORD_CLASS => format!("the class {class} exists at Cloudflare with each user's record, and {mode} has no setting that keeps or deletes it: .websockets(…) or .revocation_record(…) on the Worker"),
                    Some(class) if orphaned && target::is_websocket_class(class) => format!("the class {class} exists at Cloudflare with what the site's WebSocket routes stored, and {mode} says nothing of WebSocket routes: .websockets(…) on the Worker"),
                    Some(class) => format!("the class {class}"),
                    None => "a class whose name is not shown".to_string(),
                }
            })
            .collect();
        return Some(if lines.is_empty() {
            vec!["no class is named".to_string()]
        } else {
            lines
        });
    }
    let lines: Vec<String> = details
        .iter()
        .map(|d| {
            let (class, message) = (text(d, "class"), text(d, "message"));
            if text(d, "scenario") == "orphaned_provisioned_namespace" && class == RECORD_CLASS {
                // The record's class is kept by either of two settings, and deleted by either
                format!(
                    "the class {class} exists at Cloudflare with each user's record (the user's WebSocket connections and revocations), and {mode} has no setting that keeps or deletes it. To keep it: on a site with WebSocket routes, .websockets(WebSockets::Enabled) or .websockets(WebSockets::DisabledKeepData) on the Worker; for the record of revocations alone, .revocation_record(RevocationRecord::Enabled). To delete it: .websockets(WebSockets::DeleteData), with what the routes' rooms stored, or .revocation_record(RevocationRecord::DeleteData). Cloudflare: {message}"
                )
            } else if text(d, "scenario") == "orphaned_provisioned_namespace" && target::is_websocket_class(&class) {
                // The rooms' class: what the mode writes is a state, not an entry
                format!(
                    "the class {class} exists at Cloudflare with what the site's WebSocket routes stored, and {mode} says nothing of WebSocket routes. To keep the data, write .websockets(WebSockets::DisabledKeepData) on the Worker (the routes are stopped), or WebSockets::Enabled; to delete it, .websockets(WebSockets::DeleteData). Cloudflare: {message}"
                )
            } else if text(d, "scenario") == "orphaned_provisioned_namespace" && !class.is_empty() {
                format!(
                    "the class {class} exists at Cloudflare with its objects, and {mode} declares it in no form. To keep it, export the class and declare it (exports::durable_object({class:?}).storage(…)); to delete it with its objects and their data, declare exports::durable_object({class:?}).deleted(). Cloudflare: {message}"
                )
            } else {
                format!("Cloudflare: {message}")
            }
        })
        .collect();
    // An answer with the code and no details in the expected form: the message as a whole
    Some(if lines.is_empty() {
        vec![format!("Cloudflare: {}", text(error, "message"))]
    } else {
        lines
    })
}

/// What Cloudflare did to the Durable Object classes when it took the upload (`exports_reconciliation` in the answer).
/// Empty for a Worker without a class, and when the answer has no such part.
#[derive(Debug, Default, PartialEq, Eq)]
struct ClassChanges {
    created: Vec<String>,
    /// (the old name, the new name)
    renamed: Vec<(String, String)>,
    deleted: Vec<String>,
    /// Cloudflare's warnings and notes, or counts when this upload carried a key
    notes: Vec<String>,
    /// The entries for a rename or a deletion that have no effect any more
    removable: Vec<String>,
}

impl ClassChanges {
    /// With a new session key, use only names from the same local list as for a refused upload.
    /// Check the two sides of a rename independently. Never turn an unknown name into configuration advice.
    fn of(result: Option<&Json>, known: Option<&[String]>) -> ClassChanges {
        let Some(part) = result.and_then(|r| r.get("exports_reconciliation")) else {
            return ClassChanges::default();
        };
        let list = |key: &str| part.get(key).map(Json::list).unwrap_or_default();
        let name = |value: &str| match known {
            Some(classes) => classes
                .iter()
                .find(|class| class.as_str() == value)
                .cloned(),
            None => Some(value.to_string()),
        };
        let display = |value: &str| {
            name(value).unwrap_or_else(|| "a class whose name is not shown".to_string())
        };
        let names = |key: &str| {
            list(key)
                .iter()
                .filter_map(Json::str)
                .map(display)
                .collect()
        };
        let pair = |r: &Json| Some((display(r.get("from")?.str()?), display(r.get("to")?.str()?)));
        let removable: Vec<String> = list("removable_entries")
            .iter()
            .filter_map(Json::str)
            .filter_map(name)
            .collect();
        let mut notes = Vec::new();
        if known.is_some() {
            for (label, count) in [
                ("Cloudflare warnings not shown", list("warnings").len()),
                ("Cloudflare notes not shown", list("info").len()),
                (
                    "Removable Durable Object entries not named",
                    list("removable_entries").len() - removable.len(),
                ),
            ] {
                if count > 0 {
                    notes.push(format!(
                        "{label}: {count} (this upload carried the Worker's new session key)"
                    ));
                }
            }
        } else {
            // A warning or a note is an object with a message, or a plain sentence.
            for item in list("warnings").iter().chain(list("info")) {
                if let Some(text) = item.get("message").and_then(Json::str).or(item.str()) {
                    notes.push(format!("Durable Objects, from Cloudflare: {text}"));
                }
            }
        }
        ClassChanges {
            created: names("created"),
            renamed: list("renamed").iter().filter_map(pair).collect(),
            deleted: names("deleted"),
            notes,
            removable,
        }
    }

    /// The lines the deploy prints right after the upload, in the order: what was done, what Cloudflare said, what can
    /// be taken out. `record_deleted`: the mode writes `RevocationRecord::DeleteData`.
    fn lines(&self, record_deleted: bool) -> Vec<String> {
        let mut lines = Vec::new();
        if !self.created.is_empty() {
            lines.push(format!(
                "Durable Object classes created: {}",
                self.created.join(", ")
            ));
        }
        if !self.renamed.is_empty() {
            lines.push(format!("Durable Object classes renamed: {} (the objects and their data are the new class's)", self.renamed.iter().map(|(from, to)| format!("{from} to {to}")).collect::<Vec<_>>().join(", ")));
        }
        if !self.deleted.is_empty() {
            lines.push(format!(
                "Durable Object classes deleted, with their objects and their data: {}",
                self.deleted.join(", ")
            ));
        }
        lines.extend_from_slice(&self.notes);
        // Hermet's two classes are settings of the Worker, each said once; a class of the site's is an entry. The
        // rooms' class goes by `WebSockets::DeleteData` alone. The record's goes by that setting or by
        // `RevocationRecord::DeleteData`: the second is named where the mode writes it, the first otherwise
        let (hermets, sites): (Vec<&String>, Vec<&String>) = self
            .removable
            .iter()
            .partition(|class| target::is_websocket_class(class));
        let mut entries: Vec<String> = sites
            .iter()
            .map(|class| format!("exports::durable_object({class:?})"))
            .collect();
        let record = hermets.iter().any(|class| *class == RECORD_CLASS);
        if hermets.iter().any(|class| *class != RECORD_CLASS) || (record && !record_deleted) {
            entries.push(".websockets(WebSockets::DeleteData)".to_string());
        }
        if record && record_deleted {
            entries.push(".revocation_record(RevocationRecord::DeleteData)".to_string());
        }
        if !entries.is_empty() {
            lines.push(format!("Durable Object entries that have no effect any more and can be taken out of {}: {}", hermet_build::CONFIG_RS, entries.join(", ")));
        }
        lines
    }
}

/// A consumer the mode declares, with where it goes: the queue's ID, and the ID of the consumer this Worker has on
/// that queue already (it is updated; without one, the Worker is attached).
struct Attach {
    consumer: QueueConsumer,
    settings: QueueConsumerSettings,
    queue_id: String,
    consumer_id: Option<String>,
}

/// This Worker's consumer on a queue the mode declares as detached (`triggers::queue_detached`).
struct Detach {
    queue: String,
    queue_id: String,
    consumer_id: String,
}

/// What the deploy does to the Worker's queue consumers, decided before anything is sent.
#[derive(Default)]
struct QueuePlan {
    attach: Vec<Attach>,
    detach: Vec<Detach>,
    /// Queues declared as detached on which this Worker is not the consumer (or that are not in the account): nothing
    /// to do, and the result says so
    not_attached: Vec<String>,
    /// Why the account's queues could not be read, for a mode that names none: the deploy goes on without having
    /// looked for a queue this Worker still receives from, and the result says so
    unread: Option<String>,
}

/// A queue of the account: its name, its ID, and each consumer on it as (the consumer's ID, the Worker's name for a
/// consumer that is a Worker).
type QueueAt = (String, String, Vec<(String, Option<String>)>);

/// Total number of pages reported by Cloudflare's `result_info`, if present.
/// Uses `total_pages` when available, or computes `ceil(total_count / per_page)` (defaulting `per_page` to
/// `default_per_page` when omitted). Returns `None` when neither `total_pages` nor `total_count` is present.
fn queue_total_pages(reply: &Reply, default_per_page: usize) -> Option<usize> {
    let info = reply.json.as_ref()?.get("result_info")?;
    let uint = |key: &str| -> Option<u64> {
        let n = info.get(key)?.number()?;
        (n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n <= u64::MAX as f64).then_some(n as u64)
    };
    if let Some(total_pages) = uint("total_pages") {
        return Some(usize::try_from(total_pages).unwrap_or(usize::MAX));
    }
    let total_count = uint("total_count")?;
    let per_page = match info.get("per_page") {
        Some(_) => uint("per_page").filter(|&pp| pp > 0)?,
        None => default_per_page as u64,
    };
    Some(usize::try_from(total_count.div_ceil(per_page)).unwrap_or(usize::MAX))
}

/// Fetches a single page of `GET /queues`.
fn fetch_queues_page(
    api: &Api,
    page: usize,
    per_page: usize,
) -> Result<(Vec<Json>, Option<usize>), String> {
    let reply = api.call(
        "GET",
        &format!("/queues?page={page}&per_page={per_page}"),
        &[],
        Body::None,
    )?;
    if !reply.ok() {
        return Err(access::described(
            &reply,
            "Queues: Edit, or Workers Scripts: Edit",
        ));
    }
    let Some(Json::Arr(items)) = reply.result() else {
        return Err("Cloudflare's answer about the queues was not a list".to_string());
    };
    Ok((items.clone(), queue_total_pages(&reply, per_page)))
}

/// A queue of Cloudflare's list, without the consumers that cannot be told by an ID.
fn queue_at(item: &Json) -> Result<QueueAt, String> {
    let text = |key: &str| item.get(key).and_then(Json::str).map(str::to_string);
    let (Some(name), Some(id)) = (text("queue_name"), text("queue_id")) else {
        return Err(
            "Cloudflare's answer about the queues has a queue without its name or its ID"
                .to_string(),
        );
    };
    let consumers = item.get("consumers").map(Json::list).unwrap_or_default();
    let consumers = consumers
        .iter()
        .filter_map(|c| {
            Some((
                c.get("consumer_id").and_then(Json::str)?.to_string(),
                consumer_worker(c).map(str::to_string),
            ))
        })
        .collect();
    Ok((name, id, consumers))
}

/// The Worker of a queue's consumer. It is named `script` in a list of queues and `script_name` in what is sent.
pub(crate) fn consumer_worker(consumer: &Json) -> Option<&str> {
    ["script", "script_name", "service"]
        .iter()
        .find_map(|key| consumer.get(key).and_then(Json::str))
}

/// The queues of the account. `Err` when they cannot be read or are not in the expected form.
fn list_queues(api: &Api) -> Result<Vec<QueueAt>, String> {
    queue_items(api)?.iter().map(queue_at).collect()
}

/// The queues of the account as Cloudflare lists them (`GET /queues`, every page).
pub(crate) fn queue_items(api: &Api) -> Result<Vec<Json>, String> {
    const PER_PAGE: usize = 100;
    const MAX_PAGES: usize = 100;
    const TOO_MANY: &str = "the account has more queues than hermet deploy reads (10000)";

    let (mut queues, total_pages) = fetch_queues_page(api, 1, PER_PAGE)?;
    if let Some(total_pages) = total_pages {
        if total_pages > MAX_PAGES {
            return Err(TOO_MANY.to_string());
        }
        if total_pages <= 1 {
            return Ok(queues);
        }
        let pages: Vec<usize> = (2..=total_pages).collect();
        let rest = run_bounded(&pages, |&page| {
            fetch_queues_page(api, page, PER_PAGE).map(|(items, _)| items)
        })?;
        for page_items in rest {
            queues.extend(page_items);
        }
        return Ok(queues);
    }

    if queues.len() < PER_PAGE {
        return Ok(queues);
    }
    for page in 2..=MAX_PAGES {
        let (items, _) = fetch_queues_page(api, page, PER_PAGE)?;
        let done = items.len() < PER_PAGE;
        queues.extend(items);
        if done {
            return Ok(queues);
        }
    }
    Err(TOO_MANY.to_string())
}

/// Decides what the deploy does about queues. The account's queues are read for every mode, also one that names
/// none: that is how a queue this Worker still receives from is found.
///
/// The declared consumers are attached or updated. The Worker is removed from a queue only where the mode says so
/// (`triggers::queue_detached`): the Worker's name on a consumer does not say who attached it (the dashboard or
/// another tool can), so being absent from `cloudflare.rs` is not taken as a reason to remove it.
///
/// Stops (`Err`) before anything is sent when
/// - a queue the mode sends to or receives from, or a dead letter queue, is not in the account (`hermet deploy`
///   creates none);
/// - a queue it receives from has a consumer that is not this Worker (a queue has one consumer, and another
///   Worker's is not taken over);
/// - this Worker is the consumer of a queue the mode names neither with `triggers::queue` nor with
///   `triggers::queue_detached`. The new Worker would go on receiving from it, and `hermet::queue` retries every
///   message of a queue the manifest has no consumer for, so the messages would end in the dead letter queue or be
///   dropped. The deploy does not guess which of the two lines is meant;
/// - the queues cannot be read and the mode names one. A mode that names none is deployed without the check, and
///   the result says so (`unread`).
fn plan_queues(api: &Api, me: &Resolved, name: &str) -> Result<QueuePlan, String> {
    let (producers, declared, detached) = (
        me.queue_producers(),
        me.queue_consumer_settings(),
        me.queue_detached(),
    );
    let queues = match list_queues(api) {
        Ok(queues) => queues,
        Err(why) if producers.is_empty() && declared.is_empty() && detached.is_empty() => {
            return Ok(QueuePlan {
                unread: Some(why),
                ..QueuePlan::default()
            })
        }
        Err(why) => return Err(why),
    };
    plan_queues_from(&queues, &producers, declared, &detached, name)
}

/// Pure queue-planning logic over the fetched account queues.
fn plan_queues_from(
    queues: &[QueueAt],
    producers: &[(String, String)],
    declared: Vec<(QueueConsumer, QueueConsumerSettings)>,
    detached: &[String],
    name: &str,
) -> Result<QueuePlan, String> {
    let mut queues_by_name: HashMap<&str, Vec<usize>> = HashMap::with_capacity(queues.len());
    for (idx, (queue_name, _, _)) in queues.iter().enumerate() {
        queues_by_name
            .entry(queue_name.as_str())
            .or_default()
            .push(idx);
    }

    let mut named: Vec<&str> = producers
        .iter()
        .map(|(_, queue)| queue.as_str())
        .chain(declared.iter().flat_map(|(c, _)| {
            std::iter::once(c.queue.as_str()).chain(c.dead_letter_queue.as_deref())
        }))
        .collect();
    named.sort_unstable();
    named.dedup();
    let missing: Vec<&str> = named
        .into_iter()
        .filter(|queue| !queues_by_name.contains_key(queue))
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "{} not in this account: {}. hermet deploy uses queues that are there and creates none. Create {} (in the Cloudflare dashboard, or with wrangler queues create <name>), then deploy again",
            if missing.len() == 1 { "a queue this mode names is" } else { "queues this mode names are" },
            missing.join(", "),
            if missing.len() == 1 { "it" } else { "them" }
        ));
    }
    let mut plan = QueuePlan::default();
    let mut attached_ids: HashSet<&str> = HashSet::with_capacity(declared.len());
    let mut taken = Vec::new();
    for (consumer, settings) in declared {
        let Some(&first_idx) = queues_by_name
            .get(consumer.queue.as_str())
            .and_then(|indices| indices.first())
        else {
            continue;
        };
        let (_, queue_id, consumers) = &queues[first_idx];
        let own = consumers
            .iter()
            .find(|(_, worker)| worker.as_deref() == Some(name));
        if own.is_none() {
            if let Some((_, other)) = consumers.first() {
                taken.push(match other {
                    Some(other) => {
                        format!("{} has the Worker {other} as its consumer", consumer.queue)
                    }
                    None => format!("{} has a consumer that is not a Worker", consumer.queue),
                });
                continue;
            }
        }
        attached_ids.insert(queue_id.as_str());
        plan.attach.push(Attach {
            queue_id: queue_id.clone(),
            consumer_id: own.map(|(id, _)| id.clone()),
            consumer,
            settings,
        });
    }
    if !taken.is_empty() {
        return Err(format!("{}. A queue has one consumer, and hermet deploy does not take over another one's. Remove that consumer (in the Cloudflare dashboard), or receive from another queue", taken.join("; ")));
    }
    // A queue this Worker is the consumer of, named in neither way
    let detached_set: HashSet<&str> = detached.iter().map(String::as_str).collect();
    let unnamed: Vec<&str> = queues
        .iter()
        .filter(|(queue, queue_id, consumers)| {
            consumers
                .iter()
                .any(|(_, worker)| worker.as_deref() == Some(name))
                && !attached_ids.contains(queue_id.as_str())
                && !detached_set.contains(queue.as_str())
        })
        .map(|(queue, _, _)| queue.as_str())
        .collect();
    if !unnamed.is_empty() {
        let (first, one) = (unnamed[0], unnamed.len() == 1);
        return Err(format!(
            "the Worker {name} is the consumer of {}, which this mode does not name: {}. Say which is meant in cloudflare.rs: triggers::queue(…).name({first:?}) to go on receiving from it, or triggers::queue_detached({first:?}) to have this deploy remove the Worker from it{}. Without a consumer in the manifest, every message of such a queue is retried until it is moved to the dead letter queue or dropped",
            if one { "a queue" } else { "queues" },
            unnamed.join(", "),
            if one { "" } else { " (one line for each queue)" }
        ));
    }
    // Removed: this Worker's own consumer, on the queues the mode names for it and on no other
    for queue in detached {
        let own: Vec<Detach> = queues_by_name
            .get(queue.as_str())
            .into_iter()
            .flatten()
            .flat_map(|&idx| {
                let (_, queue_id, consumers) = &queues[idx];
                consumers
                    .iter()
                    .filter(|(_, worker)| worker.as_deref() == Some(name))
                    .map(move |(consumer_id, _)| (queue_id, consumer_id))
            })
            .map(|(queue_id, consumer_id)| Detach {
                queue: queue.clone(),
                queue_id: queue_id.clone(),
                consumer_id: consumer_id.clone(),
            })
            .collect();
        if own.is_empty() {
            plan.not_attached.push(queue.clone());
        }
        plan.detach.extend(own);
    }
    Ok(plan)
}

/// The reads that say, before anything is written, whether the token can deploy the Worker. `Ok`: the Worker as it is,
/// what to tell about the token, and the custom domains to remove after the upload.
/// `Err`: what stops the deploy, and why.
///
/// On a Worker that exists, the custom domains are planned here with the call the step after the upload starts with, so
/// what would stop that step stops the deploy before the upload. The step plans them again: a name can be taken in between.
/// It removes no domain that is not in the plan made here. When the read did not say whether the Worker exists, the plan is
/// made too, and the deploy stops without one: which domains were there before would not be known.
fn check_access(
    api: &Api,
    name: &str,
    domains: Option<&Wanted>,
) -> Result<(access::Worker, Vec<String>, Vec<Removal>), (&'static str, String)> {
    let worker = access::worker(api, name).map_err(|why| ("token", why))?;
    let Some(wanted) = domains else {
        return Ok((worker, Vec::new(), Vec::new()));
    };
    let stop = |why| ("custom domains", why);
    let (added, planned) = match worker {
        access::Worker::Exists(_) | access::Worker::Unknown => {
            let plan = domains::plan(api, name, wanted).map_err(stop)?;
            (plan.add, plan.remove)
        }
        access::Worker::New => {
            domains::check_detached(api, name, wanted).map_err(stop)?;
            (wanted.hosts(), Vec::new())
        }
    };
    let notes = access::zones(api, &added);
    Ok((worker, notes, planned))
}

/// Check queues and, when the manifest needs a session key, read its Worker's secret names concurrently.
/// The separate, best-effort list of secrets in the final report is still useful on every site.
fn preflight(
    api: &Api,
    me: &Resolved,
    name: &str,
    session_script: Option<&str>,
) -> (
    Result<QueuePlan, String>,
    Result<Option<SessionKeys>, String>,
) {
    let Some(script) = session_script else {
        return (plan_queues(api, me, name), Ok(None));
    };
    std::thread::scope(|s| {
        let keys = s.spawn(|| session_keys(api, script));
        let queues = plan_queues(api, me, name);
        (
            queues,
            keys.join()
                .expect("session keys lookup thread panicked")
                .map(Some),
        )
    })
}

/// Fetches the account subdomain (only when `workers_dev` is true) and the Worker's secret names concurrently.
fn fetch_report_info(
    api: &Api,
    script: &str,
    workers_dev: bool,
) -> (Option<String>, Option<Vec<String>>) {
    let fetch_subdomain = || {
        api.call("GET", "/workers/subdomain", &[], Body::None)
            .ok()
            .and_then(|r| {
                r.result()
                    .and_then(|j| j.get("subdomain"))
                    .and_then(|s| s.str())
                    .map(str::to_string)
            })
    };
    let fetch_secrets = || {
        api.call("GET", &format!("{script}/secrets"), &[], Body::None)
            .ok()
            .filter(Reply::ok)
            .and_then(|r| r.result().and_then(secret_names))
    };
    if workers_dev {
        std::thread::scope(|s| {
            let secrets = s.spawn(fetch_secrets);
            let subdomain = fetch_subdomain();
            (
                subdomain,
                secrets.join().expect("secrets lookup thread panicked"),
            )
        })
    } else {
        (None, fetch_secrets())
    }
}

/// The calls of the two settings that `cloudflare.rs` leaves out and a deploy keeps, with `value` in each.
fn unwritten_calls(me: &Resolved, value: &str) -> String {
    [
        (me.keeps_workers_dev(), "workers_dev"),
        (me.keeps_preview_urls(), "preview_urls"),
    ]
    .iter()
    .filter(|(kept, _)| *kept)
    .map(|(_, name)| format!(".{name}({value})"))
    .collect::<Vec<_>>()
    .join(" and ")
}

/// The custom domains of the Worker: those that bring production traffic to it, and those for Previews alone. `None`: they
/// could not be read.
fn attached_domains(api: &Api, name: &str) -> Option<(Vec<String>, Vec<String>)> {
    let reply = api
        .call(
            "GET",
            &format!("/workers/domains?service={name}"),
            &[],
            Body::None,
        )
        .ok()
        .filter(Reply::ok)?;
    let Some(Json::Arr(items)) = reply.result() else {
        return None;
    };
    let (mut production, mut previews) = (Vec::new(), Vec::new());
    for domain in items {
        let host = domain.get("hostname").and_then(Json::str)?.to_string();
        // One for previews only has `enabled: false`
        if domain.get("enabled") == Some(&Json::Bool(false)) {
            previews.push(host);
        } else {
            production.push(host);
        }
    }
    Some((production, previews))
}

/// What to say about the two settings that `cloudflare.rs` leaves out, on a Worker that existed before the deploy and in a
/// mode without a domain. `attached`: [`attached_domains`]. `other_routes`: whether routes are known that the mode does not name.
fn address_warnings(
    me: &Resolved,
    addresses: Addresses,
    attached: Option<&[String]>,
    other_routes: bool,
) -> Vec<String> {
    let config = hermet_build::CONFIG_RS;
    let open: Vec<(&str, &str)> = [
        (
            me.keeps_workers_dev() && addresses.workers_dev,
            "its workers.dev address",
            ".workers_dev(false)",
        ),
        (
            me.keeps_preview_urls() && addresses.preview_urls,
            "its preview URLs",
            ".preview_urls(false)",
        ),
    ]
    .into_iter()
    .filter(|(open, ..)| *open)
    .map(|(_, what, call)| (what, call))
    .collect();
    let all = |pick: fn(&(&'static str, &'static str)) -> &'static str| {
        open.iter().map(pick).collect::<Vec<_>>().join(" and ")
    };
    let mut lines = Vec::new();
    match attached {
        None => lines.push("the Worker's custom domains could not be read, so whether one is attached that cloudflare.rs does not name is not known".to_string()),
        Some(hosts) if !hosts.is_empty() && !open.is_empty() => lines.push(format!(
            "the Worker has a custom domain that {config} does not name ({}), and it also answers at {}. What you set for the domain at Cloudflare (WAF rules, rate limits, Access) does not apply there. Write {} on the Worker to turn that off, or the same with true to keep it",
            hosts.join(", "),
            all(|(what, _)| what),
            all(|(_, call)| call),
        )),
        Some(_) => {}
    }
    if me.keeps_workers_dev()
        && !addresses.workers_dev
        && !other_routes
        && attached.is_none_or(<[String]>::is_empty)
    {
        lines.push(format!("this deploy knows of no address where visitors reach the Worker: {config} names no domain and no route, and workers.dev was off and stays off. Write .workers_dev(true) on the Worker to turn it on, or .workers_dev(false) if it is meant to be off. (A route made in the Cloudflare dashboard is not looked for)"));
    }
    lines
}

/// Output on success. A failure to fetch anything here does not fail the deploy (the steps are already applied).
#[allow(clippy::too_many_arguments)]
fn report(
    api: &Api,
    me: &Resolved,
    addresses: Addresses,
    is_new: bool,
    name: &str,
    script: &str,
    words: &Words,
    domains: &[String],
    changes: &Changes,
    queues: &QueuePlan,
    routes: &routes::Plan,
) {
    let crons = me.crons().unwrap_or_default();
    // The domains are of interest only where a setting was left as it was: a new Worker has none, and a mode with
    // domains has just set them
    let ask_domains =
        !is_new && domains.is_empty() && (me.keeps_workers_dev() || me.keeps_preview_urls());
    let ((subdomain, names), attached) = std::thread::scope(|s| {
        let attached = ask_domains.then(|| s.spawn(|| attached_domains(api, name)));
        (
            fetch_report_info(api, script, addresses.workers_dev),
            attached.map(|t| t.join().expect("custom domains lookup thread panicked")),
        )
    });
    println!("Deployed: {name}");
    // Where the site begins under each address
    let at = match me.base_path.as_str() {
        "" => String::new(),
        base => format!("{base}/"),
    };
    // Fetch the account's subdomain only when a URL is shown
    let disabled = |kept: bool| {
        if kept && !is_new {
            format!(
                "disabled (as before; {} does not set it)",
                hermet_build::CONFIG_RS
            )
        } else {
            "disabled".to_string()
        }
    };
    let url = if addresses.workers_dev {
        match subdomain {
            Some(s) => format!("https://{name}.{s}.workers.dev{at}"),
            None => format!(
                "enabled (could not fetch the account subdomain; {name}.<subdomain>.workers.dev)"
            ),
        }
    } else {
        disabled(me.keeps_workers_dev())
    };
    println!("  workers.dev URL: {url}");
    println!(
        "  preview URLs: {}",
        if addresses.preview_urls {
            "enabled".to_string()
        } else {
            disabled(me.keeps_preview_urls())
        }
    );
    let mut kept = changes.kept.clone();
    if let Some(attached) = attached {
        let other_routes = !routes.undeclared.is_empty();
        let (production, previews) = attached.unzip();
        for line in address_warnings(me, addresses, production.as_deref(), other_routes) {
            println!("  warning: {line}");
        }
        // Read for the warnings, and said on the side: no call is made for it alone
        for host in previews.unwrap_or_default() {
            if me.preview_domain.as_ref() != Some(&host) && !kept.contains(&host) {
                kept.push(host);
            }
        }
    }
    // Shown only when the mode lists domains: without them the deploy neither reads nor changes the Worker's domains
    if !domains.is_empty() {
        println!(
            "  domains: {}",
            domains
                .iter()
                .map(|d| format!("https://{d}{at}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if let Some(domain) = &me.preview_domain {
        println!("  domain for Previews: https://<preview>.{domain}{at}");
    }
    for line in changes.removed_lines() {
        println!("  {line}");
    }
    if !changes.gone.is_empty() {
        println!("  Worker::preview_domain_detached: nothing to remove at {} (there is no such domain); the line can go", changes.gone.join(", "));
    }
    if !changes.late.is_empty() {
        println!("  {}", domains::late_line(&changes.late));
    }
    if !kept.is_empty() {
        println!("  {}", domains::kept_line(&kept));
    }
    // The same for routes
    if !me.routes().is_empty() {
        println!("  routes: {}", me.routes().join(", "));
    }
    let removed = routes.removed();
    if !removed.is_empty() {
        println!(
            "  routes removed (triggers::fetch_detached): {}",
            removed.join(", ")
        );
    }
    if !routes.gone.is_empty() {
        println!("  triggers::fetch_detached: nothing to remove at {} (there is no such route); the line can go", routes.gone.join(", "));
    }
    if !routes.undeclared.is_empty() {
        println!("  routes left as they are (this Worker's, not in {}): {}. To remove one, write triggers::fetch_detached(\"…\") with its pattern", hermet_build::CONFIG_RS, routes.undeclared.join(", "));
    }
    println!(
        "  cron: {}",
        if crons.is_empty() {
            "none".to_string()
        } else {
            crons.join(", ")
        }
    );
    // Shown only when there is something to say: a mode without queues, on a Worker that had no consumer, says nothing
    if !queues.attach.is_empty() {
        println!(
            "  queue consumers: {}",
            queues
                .attach
                .iter()
                .map(|a| format!("{} receives from {}", a.consumer.consumer, a.consumer.queue))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if !queues.detach.is_empty() {
        println!(
            "  queue consumers removed (triggers::queue_detached): {}",
            queues
                .detach
                .iter()
                .map(|d| d.queue.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if !queues.not_attached.is_empty() {
        println!("  triggers::queue_detached: nothing to remove from {} (this Worker is not its consumer); the line can go", queues.not_attached.join(", "));
    }
    if let Some(why) = &queues.unread {
        println!("  queues: the account's queues could not be read ({why}). This mode names none, so the deploy went on; whether this Worker is still the consumer of a queue was not looked at");
    }
    match names {
        Some(names) if names.is_empty() => println!(
            "  secrets: none (set the ones you need with hermet secret put <KEY>{})",
            words.flag
        ),
        Some(names) => println!("  secrets: {}", names.join(", ")),
        // Never report a failure or an unexpected response as "none" (so installed Secrets are not mistaken for missing ones. Fixed on 2026-11-21,
        // after "none" was shown once even though a Secret was set)
        None => println!("  secrets: could not fetch the list"),
    }
}

/// Extracts names from the Secret list response (`result`). `Some` only for the expected shape (an array where every item has a string `name`).
/// An empty array gives `Some(empty)`. `None` when `result` is not an array or an item has no name.
pub(crate) fn secret_names(result: &Json) -> Option<Vec<String>> {
    match result {
        Json::Arr(items) => items
            .iter()
            .map(|s| s.get("name").and_then(Json::str).map(str::to_string))
            .collect(),
        _ => None,
    }
}

/// One file of the Worker: its contents, read once, and the type it is uploaded as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Module {
    pub(crate) bytes: Vec<u8>,
    pub(crate) mime: &'static str,
}

/// Follows relative imports from `main` and collects the modules to send: name (path relative to `main`'s folder) -> (file, type).
/// File names are not hard-coded (so a change in the layout of worker-build's output is less likely to break this).
/// Non-relative imports such as `cloudflare:workers` are provided by the runtime, so they are not sent.
pub(crate) fn collect_modules(main: &Path) -> Result<BTreeMap<String, Module>, String> {
    let main = fs::canonicalize(main).map_err(|e| {
        format!(
            "{} does not exist (check the build output): {e}",
            main.display()
        )
    })?;
    let base = main
        .parent()
        .ok_or("cannot read the folder of main")?
        .to_path_buf();
    let mut found = BTreeMap::new();
    let mut queue = vec![main];
    while let Some(file) = queue.pop() {
        let name = file
            .strip_prefix(&base)
            .map_err(|_| format!("{} is outside the folder of main", file.display()))?
            .to_string_lossy()
            .replace('\\', "/");
        if found.contains_key(&name) {
            continue;
        }
        let mime = match file.extension().and_then(|e| e.to_str()) {
            Some("js" | "mjs") => "application/javascript+module",
            Some("wasm") => "application/wasm",
            // A data module, which an import gives as an ArrayBuffer: the record of the languages the URLs of lists were
            // written in (#302)
            Some("bin") => "application/octet-stream",
            _ => return Err(format!("unsupported module type: {name}")),
        };
        // Each file is read exactly once: its imports are found in, its record hash is taken of, and the upload sends these bytes
        let bytes = fs::read(&file).map_err(|e| format!("cannot read {name}: {e}"))?;
        if mime == "application/javascript+module" {
            let text =
                std::str::from_utf8(&bytes).map_err(|e| format!("cannot read {name}: {e}"))?;
            for spec in import_specifiers(text)
                .into_iter()
                .filter(|s| s.starts_with('.'))
            {
                let next = file.parent().unwrap_or(&base).join(&spec);
                queue.push(
                    fs::canonicalize(&next)
                        .map_err(|e| format!("{spec}, imported by {name}, does not exist: {e}"))?,
                );
            }
        }
        found.insert(name, Module { bytes, mime });
    }
    Ok(found)
}

/// Extracts import targets from JS source: `from "x"`, `import "x"`, `import("x")`.
/// Does not tell strings or comments apart (it assumes generated JS; if a relative target is missing, the caller stops).
pub(crate) fn import_specifiers(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    for keyword in ["from", "import"] {
        let key: Vec<char> = keyword.chars().collect();
        let mut i = 0;
        while i + key.len() <= chars.len() {
            let at_word = chars[i..i + key.len()] == key[..]
                && (i == 0 || !is_word(chars[i - 1]) && chars[i - 1] != '.');
            if !at_word {
                i += 1;
                continue;
            }
            let mut j = i + key.len();
            while chars.get(j).is_some_and(|c| c.is_whitespace()) {
                j += 1;
            }
            if keyword == "import" && chars.get(j) == Some(&'(') {
                j += 1;
                while chars.get(j).is_some_and(|c| c.is_whitespace()) {
                    j += 1;
                }
            }
            if let Some(&quote) = chars.get(j).filter(|c| **c == '"' || **c == '\'') {
                if let Some(len) = chars[j + 1..]
                    .iter()
                    .position(|c| *c == quote || *c == '\n')
                {
                    if chars[j + 1 + len] == quote {
                        out.push(chars[j + 1..j + 1 + len].iter().collect());
                    }
                }
            }
            i += key.len();
        }
    }
    out
}

/// `hermet secret put <KEY> [--mode <name> | --preview [--name <name>]]`: the value is read from stdin (so it does not stay on the command line).
pub(crate) fn secret(args: &[String]) -> Result<ExitCode, String> {
    let (mut preview, mut name, mut others) = (false, None, Vec::new());
    let mut given = Args::new(args);
    while let Some(arg) = given.next() {
        match arg {
            "--preview" => preview = true,
            "--name" => name = Some(given.value(arg)?),
            other => others.push(other.to_string()),
        }
    }
    let Options {
        env,
        dir,
        rest,
        input,
    } = options(&others, "secret put", true)?;
    let key = match rest.as_slice() {
        ["put", key] => *key,
        _ => return Err("usage: hermet secret put <KEY> [--mode <name> | --preview [--name <name>]] (the value is read from standard input)".to_string()),
    };
    if key.is_empty()
        || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        || key.starts_with(|c: char| c.is_ascii_digit())
    {
        return Err(format!("the secret name ({key}) must contain only alphanumeric characters and _ and must not start with a digit"));
    }
    // The binding Hermet adds to every Worker: a secret of that name would be a second binding of the name
    if key == hermet_syntax::WORKER_VERSION_BINDING {
        return Err(format!("{key} is the name of Hermet's own binding (the Worker reads its version from it). Give the secret another name"));
    }
    // The session keys are Hermet's own secrets: a value typed in would be a key somebody knows, or one too short
    if key.starts_with(hermet_syntax::SESSION_KEY_PREFIX) {
        return Err(format!("{key} is the name of one of Hermet's session keys. hermet deploy makes the first one, and hermet session-key add makes the next; give the secret another name"));
    }
    if preview {
        if env.is_some() {
            return Err("secret put: --preview and --mode cannot be used together (Previews are made from the mode default)".to_string());
        }
        return preview::put_secret(key, name, &dir, input);
    }
    if name.is_some() {
        return Err("secret put: --name is the name of a Preview. Add --preview to set the secret there; without it, secret put is for the Worker of a mode".to_string());
    }
    let auth = Authentication::prepare(&dir, input)?;
    // Same checks as deploy (no build tools needed)
    let Some(Checked { me, words, .. }) = guard(&dir, env.as_deref(), false, false, NO_API)? else {
        return Ok(ExitCode::from(1));
    };
    let name = worker_name(&me)?;
    let options = d1::target_options(&words.flag, None, &dir);
    let again = format!("hermet secret put {key}{options}");
    let Some((api, value)) =
        prepare_and_connect(auth, &me, &words, || secret_value(&again).map(Some))?
    else {
        return Ok(ExitCode::from(1));
    };
    let body = format!(
        "{{\"name\":{},\"text\":{},\"type\":\"secret_text\"}}",
        json_string(key),
        json_string(&value)
    );
    let reply = api.call(
        "PUT",
        &format!("/workers/scripts/{name}/secrets"),
        &[],
        Body::Json(&body),
    )?;
    if reply.ok() {
        println!("Set secret {key} on {name} ({})", words.target);
        return Ok(ExitCode::SUCCESS);
    }
    // The Worker does not exist yet (10007). A Secret can only be set once the Worker exists, so ask for a deploy first
    if reply.codes().contains(&10007) {
        println!("Failed: the Worker {name} does not exist yet. Nothing was written");
        println!("  run hermet deploy{options} first, then run secret put again");
    } else {
        // Not `describe()`: an answer that repeats the value must not put it on the terminal (and into a CI log).
        // The status and the numeric codes only, whatever the answer holds and however it writes it
        println!("Failed: setting the secret ({})", reply.describe_codes());
        println!("  the API's message is not shown by this command, because a message can repeat the value that was sent");
        // What Hermet knows of the code: chosen by the code alone, so it holds nothing of the answer
        for line in codes::secret(
            &reply.codes(),
            &format!("the Worker {name}"),
            codes::ROOM_ON_WORKER,
            &again,
        ) {
            println!("  {line}");
        }
    }
    Ok(ExitCode::from(1))
}

/// The value of a secret, from standard input. One newline at its end is not part of it. `again`: the command as it was
/// given, for the message that says how to pass a value. Without its options, it could put the secret in production.
pub(crate) fn secret_value(again: &str) -> Result<String, String> {
    let mut value = String::new();
    std::io::stdin()
        .read_to_string(&mut value)
        .map_err(|e| format!("cannot read the value from standard input: {e}"))?;
    if value.ends_with('\n') {
        value.pop();
        if value.ends_with('\r') {
            value.pop();
        }
    }
    if value.is_empty() {
        return Err(format!("the secret value is empty. Pass it on standard input (for example: printf '%s' \"$VALUE\" | {again})"));
    }
    Ok(value)
}

/// `hermet session-key add [--mode <name>]` and `hermet session-key remove <number> [--mode <name>]`: the way to
/// change the key the cookies of sessions are signed with, without ending the sessions there are. `add` makes the
/// key of the next number; the Worker signs new cookies with the highest number it has and still accepts the others.
/// `remove` takes an older key away, and with it the sessions whose cookies it signed.
pub(crate) fn session_key(args: &[String]) -> Result<ExitCode, String> {
    const USAGE: &str = "usage: hermet session-key add [--mode <name>]  or  hermet session-key remove <number> [--mode <name>]";
    let Options {
        env,
        dir,
        rest,
        input,
    } = options(args, "session-key", true)?;
    let remove = match rest.as_slice() {
        ["add"] => None,
        ["remove", number] => Some(hermet_syntax::session_key_digits(number).ok_or_else(|| {
            format!(
                "session-key remove: {number} is not the number of a session key (1 to {})",
                hermet_syntax::SESSION_KEY_NUMBER_MAX
            )
        })?),
        _ => return Err(USAGE.to_string()),
    };
    let auth = Authentication::prepare(&dir, input)?;
    // Same checks as deploy (no build tools needed)
    let Some(Checked { me, words, .. }) = guard(&dir, env.as_deref(), false, false, NO_API)? else {
        return Ok(ExitCode::from(1));
    };
    let name = worker_name(&me)?;
    let script = format!("/workers/scripts/{name}");
    let Some(api) = connect(auth.acquire(me.account_id())?, &me, &words) else {
        return Ok(ExitCode::from(1));
    };
    let numbers = match session_keys(&api, &script) {
        Ok(SessionKeys::Numbers(numbers)) => numbers,
        Ok(SessionKeys::NoWorker) => {
            println!("Failed: the Worker {name} does not exist yet. Nothing was written");
            println!("  run hermet deploy{} first: it makes the Worker's first session key if the site uses sessions", words.flag);
            return Ok(ExitCode::from(1));
        }
        Err(why) => {
            println!("Failed: the names of the Worker's secrets could not be read ({why}). Nothing was written");
            return Ok(ExitCode::from(1));
        }
    };
    let list = |numbers: &[u32]| {
        if numbers.is_empty() {
            "none".to_string()
        } else {
            numbers
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        }
    };
    let newest = numbers.last().copied();
    let check_previews = || {
        println!(
            "  check the preview URLs for {name} in Cloudflare. Older versions keep their keys"
        );
        println!("  to disable previews, set .preview_urls(false) in cloudflare.rs and run hermet deploy{}", words.flag);
    };
    let Some(number) = remove else {
        if newest.is_none() {
            println!("This Worker has no session keys. A site without sessions does not need one. This command adds one explicitly");
        }
        let next = newest.map_or(1, |n| n + 1);
        if next > hermet_syntax::SESSION_KEY_NUMBER_MAX {
            println!("Failed: the Worker {name} has the session key {}, the highest number there is. Nothing was written", hermet_syntax::SESSION_KEY_NUMBER_MAX);
            return Ok(ExitCode::from(1));
        }
        let key_name = hermet_syntax::session_key_name(next);
        let body = format!(
            "{{\"name\":{},\"text\":{},\"type\":\"secret_text\"}}",
            json_string(&key_name),
            json_string(&new_session_key()?)
        );
        let reply = api.call("PUT", &format!("{script}/secrets"), &[], Body::Json(&body))?;
        if !reply.ok() {
            // Not `describe()`: the request carried the key (see `secret`)
            println!(
                "Failed: adding the session key {next} ({})",
                reply.describe_codes()
            );
            println!("  the API's message is not shown by this command, because a message can repeat the value that was sent");
            for line in codes::secret(
                &reply.codes(),
                &format!("the Worker {name}"),
                codes::ROOM_ON_WORKER,
                &format!("hermet session-key add{}", words.flag),
            ) {
                println!("  {line}");
            }
            println!(
                "  the Worker's session keys before this command: {}",
                list(&numbers)
            );
            return Ok(ExitCode::from(1));
        }
        println!(
            "Added the session key {next} to {name} ({}), as the secret {key_name}",
            words.target
        );
        println!("  new sessions are signed with it from now on");
        if !numbers.is_empty() {
            println!("  the sessions signed with the earlier keys ({}) go on as they are. Once they may end, or have expired, take a key away with hermet session-key remove <number>{}", list(&numbers), words.flag);
        }
        check_previews();
        return Ok(ExitCode::SUCCESS);
    };
    if !numbers.contains(&number) {
        println!("Failed: the Worker {name} has no session key {number} (its session keys: {}). Nothing was written", list(&numbers));
        return Ok(ExitCode::from(1));
    }
    // The highest number is the key new sessions are signed with: without it the Worker would go back to an older
    // key, or have none
    if newest == Some(number) {
        println!("Failed: {number} is the key the Worker {name} signs new sessions with. Nothing was written");
        println!(
            "  add the next key first (hermet session-key add{}), then remove this one",
            words.flag
        );
        return Ok(ExitCode::from(1));
    }
    let key_name = hermet_syntax::session_key_name(number);
    if let Err(why) = api
        .call(
            "DELETE",
            &format!("{script}/secrets/{key_name}"),
            &[],
            Body::None,
        )
        .and_then(|reply| {
            if reply.ok() {
                Ok(())
            } else {
                Err(reply.describe())
            }
        })
    {
        println!("Failed: removing the session key {number} ({why})");
        return Ok(ExitCode::from(1));
    }
    println!(
        "Removed the session key {number} from {name} ({})",
        words.target
    );
    println!("  the new Worker version no longer accepts cookies signed with it. The Worker's session keys now: {}", list(&numbers.iter().copied().filter(|n| *n != number).collect::<Vec<_>>()));
    check_previews();
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// hermet dev's build keeps the features and gives one profile, whether or not the command names --release
    #[test]
    fn the_development_command_replaces_the_profile_alone() {
        let of = |command: &str| {
            development_command(command.split(' ').map(str::to_string).collect()).join(" ")
        };
        assert_eq!(of("worker-build --release"), "worker-build --dev");
        assert_eq!(
            of("worker-build --release --features a,b"),
            "worker-build --dev --features a,b"
        );
        assert_eq!(
            of("worker-build --features a"),
            "worker-build --dev --features a"
        );
    }

    #[test]
    fn only_macos_and_windows_warn_about_building_with_a_deploy_token() {
        for os in ["macos", "windows"] {
            let warning = deploy_build_warning(os).unwrap();
            assert_eq!(warning.lines().count(), 1);
            assert!(warning.contains("unset CLOUDFLARE_API_TOKEN and CF_API_TOKEN"));
            assert!(warning.contains("`hermet deploy --token-prompt`"));
            assert!(warning.contains("`hermet build` without the token"));
            assert!(warning.contains("`hermet deploy --no-build`"));
        }
        for os in ["linux", "freebsd"] {
            assert_eq!(deploy_build_warning(os), None);
        }
    }

    #[test]
    fn token_sources_are_exclusive_and_only_for_remote_operations() {
        let args = |line: &str| {
            line.split_whitespace()
                .map(str::to_string)
                .collect::<Vec<String>>()
        };
        for flags in [
            "--token-helper",
            "--token-helper --mode test",
            "--token-prompt --token-helper helper",
            "--token-prompt --token-prompt",
            "--token-helper one --token-helper two",
        ] {
            assert!(options(&args(flags), "deploy", true).is_err(), "{flags}");
        }
        for flags in ["--token-prompt", "--token-helper helper"] {
            assert!(common(&args(flags), "build").is_err());
            assert!(common(&args(flags), "dev").is_err());
            assert!(options(&args(flags), "deploy", true)
                .unwrap()
                .input
                .is_some());
        }
    }

    const CREDENTIALS_SET: [&str; 3] = [
        "CLOUDFLARE_API_TOKEN",
        "CLOUDFLARE_HERMET_TEST_TOKEN",
        "CF_API_TOKEN",
    ];
    const CREDENTIALS_CHILD: &str = "HERMET_TEST_CREDENTIALS_CHILD";

    /// Cloudflare credentials are not passed to the build child process (other environment variables are).
    /// This test process's environment is not changed (set_var is unsafe while other threads read the environment, and the values would linger).
    /// Instead, this test alone runs again in a separate process with dummy values, and the check happens there (the function below).
    /// Even on failure, environment variable values are not printed (fixed in review on 2026-11-22. Before, the failure message included the child's full env output)
    ///
    /// The same run sees what the build is given for `RUST_LIB_BACKTRACE` (2026-12-02): `0` when the caller's environment
    /// does not set it, and the caller's value when it does. So the separate process runs twice, once for each.
    #[cfg(unix)]
    #[test]
    fn build_process_drops_cloudflare_credentials() {
        if let Ok(backtrace) = std::env::var(CREDENTIALS_CHILD) {
            return check_build_process_env(&backtrace);
        }
        // (what the caller's environment holds for RUST_LIB_BACKTRACE, what the build must see)
        for (callers, expected) in [(None, "0"), (Some("1"), "1")] {
            let mut c = Command::new(std::env::current_exe().unwrap());
            c.args([
                "--exact",
                "deploy::tests::build_process_drops_cloudflare_credentials",
                "--test-threads=1",
            ])
            .env(CREDENTIALS_CHILD, expected)
            .env("HERMET_TEST_KEPT", "kept");
            // Whatever the machine that runs the tests has for it does not decide the result
            c.env_remove(hermet_build::LIB_BACKTRACE_ENV);
            if let Some(value) = callers {
                c.env(hermet_build::LIB_BACKTRACE_ENV, value);
            }
            for k in CREDENTIALS_SET {
                c.env(k, "hermet-test-dummy");
            }
            // The separate process's output holds only test names and results (no environment variable values)
            let out = c.output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "the check in a separate process failed (RUST_LIB_BACKTRACE of the caller: {callers:?}): {text}{}", String::from_utf8_lossy(&out.stderr));
            assert!(
                text.contains("1 passed"),
                "expected exactly this one test to run in the separate process: {text}"
            );
        }
    }

    /// The body of the separate process. With the dummy values set, it calls `build_process`, checks only whether the names exist inside the child renderer,
    /// and reports the result only through the exit code: 3 if any planted name is visible, 4 if other environment variables (PATH, HERMET_TEST_KEPT) are gone,
    /// 5 if `RUST_LIB_BACKTRACE` in the child is not `backtrace`
    #[cfg(unix)]
    fn check_build_process_env(backtrace: &str) {
        for k in CREDENTIALS_SET {
            assert!(
                std::env::var_os(k).is_some(),
                "precondition: this process has {k}"
            );
        }
        let script = format!(
            "for v in {}; do eval \"[ -z \\\"\\${{$v+x}}\\\" ]\" || exit 3; done; [ -n \"${{PATH+x}}\" ] && [ \"$HERMET_TEST_KEPT\" = kept ] || exit 4; [ \"$RUST_LIB_BACKTRACE\" = \"{backtrace}\" ] || exit 5",
            CREDENTIALS_SET.join(" ")
        );
        let status = build_process(
            &["sh".to_string(), "-c".to_string(), script],
            Path::new("."),
            "default",
        )
        .status()
        .unwrap();
        assert_eq!(status.code(), Some(0), "3: a planted name was visible to the child. 4: other environment variables were lost. 5: RUST_LIB_BACKTRACE in the child is not {backtrace:?}");
    }

    #[test]
    fn a_successful_upload_with_a_new_key_uses_only_local_class_names() {
        let result = Json::parse(r#"{"exports_reconciliation":{
            "created":["Counter","CounterExtra"],"deleted":["Old","old"],
            "renamed":[{"from":"Old","to":"Room"},{"from":"Old","to":"other"},{"from":"other","to":"Room"}],
            "warnings":["warning text",{"message":"another warning"}],"info":[{"message":"note text"}],
            "removable_entries":["Old","other","unlisted"]
        }}"#).unwrap();
        let known = ["Counter", "Room", "Old"].map(String::from);
        let lines = ClassChanges::of(Some(&result), Some(&known)).lines(false);
        assert_eq!(lines, [
            "Durable Object classes created: Counter, a class whose name is not shown",
            "Durable Object classes renamed: Old to Room, Old to a class whose name is not shown, a class whose name is not shown to Room (the objects and their data are the new class's)",
            "Durable Object classes deleted, with their objects and their data: Old, a class whose name is not shown",
            "Cloudflare warnings not shown: 2 (this upload carried the Worker's new session key)",
            "Cloudflare notes not shown: 1 (this upload carried the Worker's new session key)",
            "Removable Durable Object entries not named: 2 (this upload carried the Worker's new session key)",
            r#"Durable Object entries that have no effect any more and can be taken out of cloudflare.rs: exports::durable_object("Old")"#,
        ]);
        assert!(ClassChanges::of(None, Some(&known)).lines(false).is_empty());
        let empty = Json::parse(r#"{"exports_reconciliation":{"warnings":[],"deleted":[]}}"#);
        assert!(ClassChanges::of(empty.as_ref(), Some(&known))
            .lines(false)
            .is_empty());
    }

    /// What Cloudflare answered to the uploads of the check on 2026-12-11, and what the deploy says from each
    #[test]
    fn the_answer_about_durable_object_classes_is_read() {
        let changes = |part: &str| {
            ClassChanges::of(
                Json::parse(&format!("{{\"exports_reconciliation\":{part}}}")).as_ref(),
                None,
            )
        };
        let empty = r#""updated":[],"transferred":[],"transfer_pending":[],"warnings":[]"#;
        let first = changes(&format!(
            r#"{{"created":["Counter"],"deleted":[],"renamed":[],{empty},"info":[],"removable_entries":[]}}"#
        ));
        assert_eq!(
            first.lines(false),
            ["Durable Object classes created: Counter"]
        );
        // The same declaration again: nothing was done, and nothing is said
        assert_eq!(changes(&format!(r#"{{"created":[],"deleted":[],"renamed":[],{empty},"info":[],"removable_entries":[]}}"#)).lines(false), [] as [String; 0]);
        let renamed = changes(&format!(
            r#"{{"created":[],"deleted":["Unused"],"renamed":[{{"from":"Counter","to":"Room"}}],{empty},"info":[],"removable_entries":[]}}"#
        ));
        assert_eq!(renamed.lines(false), ["Durable Object classes renamed: Counter to Room (the objects and their data are the new class's)", "Durable Object classes deleted, with their objects and their data: Unused"]);
        let stale = changes(&format!(
            r#"{{"created":[],"deleted":[],"renamed":[],"updated":[],"transferred":[],"transfer_pending":[],"warnings":["a plain warning"],"info":[{{"class":"Counter","scenario":"stale_tombstone","message":"`renamed` tombstone for class 'Counter' has no effect."}}],"removable_entries":["Counter","Unused"]}}"#
        ));
        assert_eq!(
            stale.lines(false),
            [
                "Durable Objects, from Cloudflare: a plain warning",
                "Durable Objects, from Cloudflare: `renamed` tombstone for class 'Counter' has no effect.",
                "Durable Object entries that have no effect any more and can be taken out of cloudflare.rs: exports::durable_object(\"Counter\"), exports::durable_object(\"Unused\")",
            ]
        );
        // Hermet's two classes for WebSocket routes are one setting in cloudflare.rs: once their deletion is carried
        // out, the setting is what can be taken out, said once, after the site's own entries
        let gone = changes(&format!(
            r#"{{"created":[],"deleted":[],"renamed":[],{empty},"info":[],"removable_entries":["HermetWebSocketRegistry","HermetWebSocketRoom","Unused"]}}"#
        ));
        assert_eq!(gone.lines(false), ["Durable Object entries that have no effect any more and can be taken out of cloudflare.rs: exports::durable_object(\"Unused\"), .websockets(WebSockets::DeleteData)"]);
        // The record's class alone, deleted by the setting of its own; and both settings written
        let record_gone = changes(&format!(
            r#"{{"created":[],"deleted":[],"renamed":[],{empty},"info":[],"removable_entries":["HermetWebSocketRegistry"]}}"#
        ));
        assert_eq!(record_gone.lines(true), ["Durable Object entries that have no effect any more and can be taken out of cloudflare.rs: .revocation_record(RevocationRecord::DeleteData)"]);
        assert_eq!(record_gone.lines(false), ["Durable Object entries that have no effect any more and can be taken out of cloudflare.rs: .websockets(WebSockets::DeleteData)"]);
        assert_eq!(gone.lines(true), ["Durable Object entries that have no effect any more and can be taken out of cloudflare.rs: exports::durable_object(\"Unused\"), .websockets(WebSockets::DeleteData), .revocation_record(RevocationRecord::DeleteData)"]);
        let deleted = changes(&format!(
            r#"{{"created":[],"deleted":["HermetWebSocketRegistry","HermetWebSocketRoom"],"renamed":[],{empty},"info":[],"removable_entries":[]}}"#
        ));
        assert_eq!(deleted.lines(false), ["Durable Object classes deleted, with their objects and their data: HermetWebSocketRegistry, HermetWebSocketRoom"]);
        // A Worker without a class, and an answer without the part
        assert_eq!(
            ClassChanges::of(Json::parse("{}").as_ref(), None),
            ClassChanges::default()
        );
        assert_eq!(ClassChanges::of(None, None), ClassChanges::default());

        let refused = |errors: &str| {
            classes_refused(
                Json::parse(&format!("{{\"success\":false,\"errors\":{errors}}}")).as_ref(),
                "mode default",
                None,
            )
        };
        let orphan = refused(
            r#"[{"code":100402,"message":"Durable Object exports reconciliation failed:\n- [orphaned_provisioned_namespace] class 'Room': …","meta":{"details":[{"class":"Room","scenario":"orphaned_provisioned_namespace","message":"class 'Room' has a provisioned Durable Object namespace but is neither in code nor in `exports`.","suggestion":"declare …"}]}}]"#,
        )
        .unwrap();
        assert_eq!(orphan.len(), 1);
        assert!(orphan[0].starts_with("the class Room exists at Cloudflare with its objects, and mode default declares it in no form. To keep it, export the class and declare it (exports::durable_object(\"Room\").storage(…)); to delete it with its objects and their data, declare exports::durable_object(\"Room\").deleted(). Cloudflare: class 'Room' has"), "{orphan:?}");
        // One of Hermet's two classes exists and the mode says nothing of WebSocket routes: what to write is a state
        let hermets = refused(
            r#"[{"code":100402,"message":"failed","meta":{"details":[{"class":"HermetWebSocketRoom","scenario":"orphaned_provisioned_namespace","message":"class 'HermetWebSocketRoom' has a provisioned Durable Object namespace but is neither in code nor in `exports`."}]}}]"#,
        )
        .unwrap();
        assert_eq!(
            hermets,
            ["the class HermetWebSocketRoom exists at Cloudflare with what the site's WebSocket routes stored, and mode default says nothing of WebSocket routes. To keep the data, write .websockets(WebSockets::DisabledKeepData) on the Worker (the routes are stopped), or WebSockets::Enabled; to delete it, .websockets(WebSockets::DeleteData). Cloudflare: class 'HermetWebSocketRoom' has a provisioned Durable Object namespace but is neither in code nor in `exports`."]
        );
        // The record's class: either setting keeps it, and either deletes it
        let record = refused(r#"[{"code":100402,"message":"failed","meta":{"details":[{"class":"HermetWebSocketRegistry","scenario":"orphaned_provisioned_namespace","message":"class 'HermetWebSocketRegistry' has a provisioned Durable Object namespace."}]}}]"#).unwrap();
        assert_eq!(
            record,
            ["the class HermetWebSocketRegistry exists at Cloudflare with each user's record (the user's WebSocket connections and revocations), and mode default has no setting that keeps or deletes it. To keep it: on a site with WebSocket routes, .websockets(WebSockets::Enabled) or .websockets(WebSockets::DisabledKeepData) on the Worker; for the record of revocations alone, .revocation_record(RevocationRecord::Enabled). To delete it: .websockets(WebSockets::DeleteData), with what the routes' rooms stored, or .revocation_record(RevocationRecord::DeleteData). Cloudflare: class 'HermetWebSocketRegistry' has a provisioned Durable Object namespace."]
        );
        let other = refused(r#"[{"code":100402,"message":"failed","meta":{"details":[{"class":"Room","scenario":"config_export_not_in_code","message":"class 'Room' is declared as a live entry but is not exported."}]}}]"#).unwrap();
        assert_eq!(
            other,
            ["Cloudflare: class 'Room' is declared as a live entry but is not exported."]
        );
        // The code without details: the message as a whole. Another code is not this refusal
        assert_eq!(
            refused(r#"[{"code":100402,"message":"reconciliation failed"}]"#).unwrap(),
            ["Cloudflare: reconciliation failed"]
        );
        assert_eq!(
            refused(r#"[{"code":10021,"message":"script will never generate a response"}]"#),
            None
        );

        // An upload that carried a new session key: no text of the answer, also when the answer repeats the key in a
        // message, a class name or a scenario. A class is named only when it is one Hermet knows of
        let key = "k3yTHATwasSENTwithTHEupload0123456789abcdef";
        let known = [
            "Room".to_string(),
            "HermetWebSocketRoom".to_string(),
            "HermetWebSocketRegistry".to_string(),
        ];
        let carried = |errors: &str| {
            classes_refused(
                Json::parse(&format!("{{\"success\":false,\"errors\":{errors}}}")).as_ref(),
                "mode default",
                Some(&known),
            )
        };
        let echoed = carried(&format!(
            r#"[{{"code":100402,"message":"failed: {key}","meta":{{"details":[{{"class":"{key}","scenario":"orphaned_provisioned_namespace","message":"class '{key}'"}},{{"class":"Room","scenario":"{key}","message":"{key}"}},{{"class":"HermetWebSocketRoom","scenario":"orphaned_provisioned_namespace","message":"{key}"}},{{"class":"HermetWebSocketRegistry","scenario":"orphaned_provisioned_namespace","message":"{key}"}}]}}}}]"#
        ))
        .unwrap();
        assert_eq!(
            echoed,
            [
                "a class whose name is not shown",
                "the class Room",
                "the class HermetWebSocketRoom exists at Cloudflare with what the site's WebSocket routes stored, and mode default says nothing of WebSocket routes: .websockets(…) on the Worker",
                "the class HermetWebSocketRegistry exists at Cloudflare with each user's record, and mode default has no setting that keeps or deletes it: .websockets(…) or .revocation_record(…) on the Worker",
            ]
        );
        assert_eq!(
            carried(&format!(r#"[{{"code":100402,"message":"{key}"}}]"#)).unwrap(),
            ["no class is named"]
        );
        assert_eq!(
            carried(&format!(r#"[{{"code":10021,"message":"{key}"}}]"#)),
            None
        );
    }

    /// A session key is 32 random bytes in the form the Worker reads, and no two are the same
    #[test]
    fn session_keys_are_made_in_the_form_the_worker_reads() {
        let (a, b) = (new_session_key().unwrap(), new_session_key().unwrap());
        assert!(
            hermet_syntax::session_key_value_ok(&a) && hermet_syntax::session_key_value_ok(&b),
            "{} {}",
            a.len(),
            b.len()
        );
        assert_ne!(a, b);
    }

    #[test]
    fn secret_names_only_from_a_proper_list() {
        let names = |text: &str| secret_names(&Json::parse(text).unwrap());
        assert_eq!(names(r#"[]"#), Some(vec![]));
        assert_eq!(
            names(r#"[{"name":"A","type":"secret_text"},{"name":"B"}]"#),
            Some(vec!["A".to_string(), "B".to_string()])
        );
        // An unexpected shape is not "none"
        assert_eq!(names("null"), None);
        assert_eq!(names(r#"{"name":"A"}"#), None);
        assert_eq!(names(r#"[{"type":"secret_text"}]"#), None);
        assert_eq!(names(r#"[{"name":1}]"#), None);
    }

    #[test]
    fn finds_import_specifiers() {
        let js = "import { WorkerEntrypoint } from \"cloudflare:workers\";\nimport * as exports from './index_bg.js';\nimport \"./side.js\";\nexport * from \"./re.js\";\nconst m = await import( \"./lazy.js\" );\nconst platform = x.from(\"y\"); let important = 1; obj.import(\"./no.js\");";
        assert_eq!(
            import_specifiers(js),
            [
                "cloudflare:workers",
                "./index_bg.js",
                "./re.js",
                "./side.js",
                "./lazy.js"
            ]
        );
    }

    #[test]
    fn collects_modules_by_following_imports() {
        let dir = std::env::temp_dir().join(format!("hermet-modules-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("build/snippets/a")).unwrap();
        fs::write(
            dir.join("build/index.js"),
            "import { X } from \"cloudflare:workers\";\nimport * as e from \"./index_bg.js\";",
        )
        .unwrap();
        fs::write(
            dir.join("build/index_bg.js"),
            "import w from \"./index_bg.wasm\";\nimport { f } from \"./snippets/a/inline0.js\";",
        )
        .unwrap();
        fs::write(dir.join("build/index_bg.wasm"), [0, 97, 115, 109]).unwrap();
        fs::write(
            dir.join("build/snippets/a/inline0.js"),
            "export function f() {}",
        )
        .unwrap();
        fs::write(dir.join("build/unused.js"), "").unwrap();
        let found = collect_modules(&dir.join("build/index.js")).unwrap();
        let listed: Vec<(&str, &str)> = found.iter().map(|(n, m)| (n.as_str(), m.mime)).collect();
        // The contents are the files' (read once, here)
        assert_eq!(found["index_bg.wasm"].bytes, [0, 97, 115, 109]);
        assert_eq!(
            listed,
            [
                ("index.js", "application/javascript+module"),
                ("index_bg.js", "application/javascript+module"),
                ("index_bg.wasm", "application/wasm"),
                ("snippets/a/inline0.js", "application/javascript+module")
            ]
        );
        // A missing import target, or one outside the main folder, stops
        fs::write(dir.join("build/index.js"), "import \"./missing.js\";").unwrap();
        assert!(collect_modules(&dir.join("build/index.js"))
            .unwrap_err()
            .contains("missing.js"));
        fs::write(dir.join("outside.js"), "").unwrap();
        fs::write(dir.join("build/index.js"), "import \"../outside.js\";").unwrap();
        assert!(collect_modules(&dir.join("build/index.js"))
            .unwrap_err()
            .contains("outside"));
        let _ = fs::remove_dir_all(&dir);
    }

    pub(crate) struct MockServer {
        pub(crate) base: String,
        addr: std::net::SocketAddr,
        stop: std::sync::Arc<AtomicBool>,
        accept_thread: Option<std::thread::JoinHandle<()>>,
    }

    impl MockServer {
        pub(crate) fn start<F>(handler: F) -> Self
        where
            F: Fn(String, String) -> (u16, String) + Send + Sync + 'static,
        {
            use std::io::Write;
            use std::net::TcpListener;
            use std::sync::Arc;

            let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock listener");
            let addr = listener.local_addr().unwrap();
            let base = format!("http://127.0.0.1:{}", addr.port());
            let stop = Arc::new(AtomicBool::new(false));
            let stop_srv = Arc::clone(&stop);
            let handler = Arc::new(handler);

            let accept_thread = std::thread::spawn(move || {
                let mut workers = Vec::new();
                while let Ok((mut stream, _)) = listener.accept() {
                    if stop_srv.load(Ordering::Acquire) {
                        break;
                    }
                    let h = Arc::clone(&handler);
                    workers.push(std::thread::spawn(move || {
                        let Some((method, path)) = read_http_request_head(&mut stream) else {
                            return;
                        };
                        let (status, body) = h(method, path);
                        let resp = format!(
                            "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }));
                }
                for w in workers {
                    let _ = w.join();
                }
            });

            Self {
                base,
                addr,
                stop,
                accept_thread: Some(accept_thread),
            }
        }
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            let _ = std::net::TcpStream::connect(self.addr);
            if let Some(t) = self.accept_thread.take() {
                let _ = t.join();
            }
        }
    }

    fn read_http_request_head(stream: &mut std::net::TcpStream) -> Option<(String, String)> {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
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
        let len = head
            .split("\r\n")
            .find_map(|l| {
                l.split_once(':')
                    .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                    .and_then(|(_, v)| v.trim().parse::<usize>().ok())
            })
            .unwrap_or(0);
        let mut body_len = buf.len() - (head_end + 4);
        while body_len < len {
            let n = stream.read(&mut chunk).ok()?;
            if n == 0 {
                break;
            }
            body_len += n;
        }
        Some((method, path))
    }

    #[test]
    fn run_bounded_caps_concurrency_preserves_order_and_fails_fast() {
        use crate::overlap::Overlap;

        // 0 and 1 items run inline on the current thread.
        let main_id = std::thread::current().id();
        assert_eq!(
            run_bounded::<usize, usize, String, _>(&[], |x| Ok(*x)).unwrap(),
            Vec::<usize>::new()
        );
        let one = run_bounded(&[42usize], |x| {
            assert_eq!(
                std::thread::current().id(),
                main_id,
                "single item must not spawn a worker thread"
            );
            Ok::<usize, String>(*x + 1)
        })
        .unwrap();
        assert_eq!(one, vec![43]);

        // 8 items: MAX_API_CONCURRENCY (4) of them run at the same time, never more, and the results keep the input
        // order. Item 0 ends only after the 3 items that started with it, so the order of the results is not the order in
        // which the items ended.
        const ITEMS: usize = 8;
        let items: Vec<usize> = (0..ITEMS).collect();
        let overlap = Overlap::new(MAX_API_CONCURRENCY);
        let out = run_bounded(&items, |&i| {
            overlap.call(|| {
                if i == 0 {
                    overlap.wait_done(MAX_API_CONCURRENCY - 1);
                }
                Ok::<usize, String>(i * 10)
            })
        })
        .unwrap();
        assert_eq!(out, vec![0, 10, 20, 30, 40, 50, 60, 70]);
        assert_eq!(
            overlap.peak(),
            MAX_API_CONCURRENCY,
            "expected exactly MAX_API_CONCURRENCY items in flight at the same time"
        );
        assert!(overlap.kept(), "a wait for the other calls ran out");

        // Fail-fast: 12 items. Items 0..4 run at the same time; item 0 fails, and the other three end after it. A worker
        // that has not failed may have taken its next item before it sees the failure, so at most one more item per worker
        // starts: those items hold their worker (PATIENCE), so no worker gets further. The other items never start.
        let started = AtomicUsize::new(0);
        let first = Overlap::new(MAX_API_CONCURRENCY);
        let many: Vec<usize> = (0..12).collect();
        let err = run_bounded(&many, |&i| {
            started.fetch_add(1, Ordering::SeqCst);
            if i >= MAX_API_CONCURRENCY {
                std::thread::sleep(crate::overlap::PATIENCE);
                return Ok(i);
            }
            first.call(|| {
                if i == 0 {
                    return Err("err-0");
                }
                first.wait_done(1);
                Ok(i)
            })
        })
        .unwrap_err();
        assert_eq!(err, "err-0");
        assert!(first.kept(), "items 0..MAX_API_CONCURRENCY were not in flight at the same time, or item 0 did not end first");
        let started = started.load(Ordering::SeqCst);
        assert!(
            (MAX_API_CONCURRENCY..=2 * MAX_API_CONCURRENCY - 1).contains(&started),
            "expected fail-fast to stop unstarted items, started={started}"
        );

        // Error precedence: both items are in flight at the same time and fail, item 1 first and item 0 after it -> item 0's
        // error wins. (Which error reaches the slot first is up to the scheduler; keep_lowest is tested with both orders
        // below.)
        let both = Overlap::new(2);
        let err = run_bounded(&[0usize, 1usize], |&i| {
            both.call(|| {
                if i == 0 {
                    both.wait_done(1);
                    Err::<usize, _>("err-0")
                } else {
                    Err("err-1")
                }
            })
        })
        .unwrap_err();
        assert_eq!(err, "err-0");
        assert!(
            both.kept(),
            "the two items were not in flight at the same time, or item 1 did not end first"
        );
    }

    #[test]
    fn the_error_of_the_lowest_index_is_kept_in_either_order() {
        let mut slot = None;
        keep_lowest(&mut slot, 1, "err-1");
        keep_lowest(&mut slot, 0, "err-0");
        assert_eq!(
            slot,
            Some((0, "err-0")),
            "a lower index replaces a higher one"
        );
        let mut slot = None;
        keep_lowest(&mut slot, 0, "err-0");
        keep_lowest(&mut slot, 1, "err-1");
        assert_eq!(
            slot,
            Some((0, "err-0")),
            "a higher index does not replace a lower one"
        );
        keep_lowest(&mut slot, 0, "again");
        assert_eq!(
            slot,
            Some((0, "err-0")),
            "the same index does not replace the error kept"
        );
    }

    #[test]
    fn the_domains_plan_looks_records_up_in_parallel_and_keeps_input_order() {
        use std::sync::Arc;

        // The lookups are answered once MAX_API_CONCURRENCY of them are in flight at the same time. rec-0 is answered only
        // after the three that started with it, so the order of the list is not the order of the answers.
        let overlap = Arc::new(crate::overlap::Overlap::new(MAX_API_CONCURRENCY));
        let overlap_srv = Arc::clone(&overlap);

        let server = MockServer::start(move |method, path| {
            if method == "POST" && path.contains("/domains/changeset") {
                return (
                    200,
                    r#"{"success":true,"errors":[],"result":{"added":[],"updated":[
                        {"id":"rec-0","hostname":"d0.example.com","modified":true},
                        {"id":"rec-1","hostname":"d1.example.com","modified":true},
                        {"id":"rec-2","hostname":"d2.example.com","modified":true},
                        {"id":"rec-3","hostname":"d3.example.com","modified":true},
                        {"id":"rec-4","hostname":"d4.example.com","modified":true},
                        {"id":"rec-5","hostname":"d5.example.com","modified":true}
                    ],"removed":[],"conflicting":[]}}"#
                        .to_string(),
                );
            }
            assert_eq!(method, "GET");
            let id = path.rsplit('/').next().unwrap();
            let idx: u64 = id.strip_prefix("rec-").unwrap().parse().unwrap();
            overlap_srv.call(|| {
                if idx == 0 {
                    overlap_srv.wait_done(MAX_API_CONCURRENCY - 1);
                }
            });
            (
                200,
                format!(
                    r#"{{"success":true,"errors":[],"result":{{"id":"{id}","service":"other-{idx}"}}}}"#
                ),
            )
        });

        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let err = domains::plan(&api, "app", &Wanted::default()).unwrap_err();

        assert_eq!(
            overlap.peak(),
            MAX_API_CONCURRENCY,
            "expected exactly MAX_API_CONCURRENCY lookups in flight at the same time"
        );
        assert!(overlap.kept(), "a wait for the other calls ran out");
        assert!(
            err.starts_with(
                "d0.example.com is a custom domain of the Worker other-0; d1.example.com is a custom domain of the Worker other-1; d2.example.com is a custom domain of the Worker other-2; d3.example.com is a custom domain of the Worker other-3; d4.example.com is a custom domain of the Worker other-4; d5.example.com is a custom domain of the Worker other-5."
            ),
            "expected exact input order in taken list: {err}"
        );
    }

    #[test]
    fn post_upload_runs_branches_in_parallel_and_preserves_error_precedence() {
        use std::sync::Arc;

        // There are 4 requests: the schedules, the 2 queue attaches and the domains changeset (it updates nothing, so no
        // record is looked up). They are answered only once all 4 are in flight at the same time, which needs the three
        // branches, and the two attaches, to run at the same time.
        let removed_plan = r#"{"success":true,"errors":[],"result":{"added":[],"updated":[],"removed":[{"id":"d-old","hostname":"old.example.com","enabled":true,"previews_enabled":false}],"conflicting":[]}}"#;
        let old_domain = r#"{"success":true,"errors":[],"result":{"id":"d-old","hostname":"old.example.com","service":"app","enabled":true,"previews_enabled":false}}"#;
        let wanted = Wanted {
            production: vec!["a.example.com".to_string()],
            ..Wanted::default()
        };
        let overlap = Arc::new(crate::overlap::Overlap::new(4));
        let overlap_srv = Arc::clone(&overlap);

        let server = MockServer::start(move |method, path| {
            overlap_srv.call(|| {
                if method == "POST" && path.contains("/domains/changeset") {
                    (200, removed_plan.to_string())
                } else if path.ends_with("/workers/domains/d-old") {
                    (200, old_domain.to_string())
                } else {
                    (
                        200,
                        r#"{"success":true,"errors":[],"result":{}}"#.to_string(),
                    )
                }
            })
        });

        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let attach = vec![
            Attach {
                consumer: QueueConsumer {
                    consumer: "C1".to_string(),
                    queue: "q1".to_string(),
                    max_batch_size: None,
                    max_batch_timeout: None,
                    max_retries: None,
                    dead_letter_queue: None,
                },
                settings: QueueConsumerSettings::default(),
                queue_id: "qid-1".to_string(),
                consumer_id: None,
            },
            Attach {
                consumer: QueueConsumer {
                    consumer: "C2".to_string(),
                    queue: "q2".to_string(),
                    max_batch_size: None,
                    max_batch_timeout: None,
                    max_retries: None,
                    dead_letter_queue: None,
                },
                settings: QueueConsumerSettings::default(),
                queue_id: "qid-2".to_string(),
                consumer_id: Some("cid-2".to_string()),
            },
        ];

        let outcome = apply_post_upload(
            &api,
            "/workers/scripts/app",
            "app",
            "[]",
            &attach,
            Some((
                &wanted,
                &[Removal::of_production("d-old", "old.example.com")],
            )),
        );

        assert!(outcome.cron.is_ok());
        assert!(matches!(outcome.queues, Some(Ok(()))));
        let (changes, result) = outcome.domains.unwrap();
        assert_eq!(result, Ok(()));
        assert_eq!(changes.removed, ["old.example.com"]);
        assert_eq!(
            overlap.peak(),
            4,
            "expected the 4 post-upload requests in flight at the same time"
        );
        assert!(overlap.kept(), "a wait for the other calls ran out");

        // Partial failure: domains succeeds and removes a hostname while cron fails -> outcome preserves removed
        // hostnames and format_failure surfaces them alongside steps already applied.
        let server = MockServer::start(move |method, path| {
            if method == "PUT" && path.ends_with("/schedules") {
                (500, r#"{"success":false,"errors":[{"code":10000,"message":"cron boom"}],"result":null}"#.to_string())
            } else if method == "POST" && path.contains("/domains/changeset") {
                (200, removed_plan.to_string())
            } else if path.ends_with("/workers/domains/d-old") {
                (200, old_domain.to_string())
            } else {
                (
                    200,
                    r#"{"success":true,"errors":[],"result":{}}"#.to_string(),
                )
            }
        });
        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let outcome = apply_post_upload(
            &api,
            "/workers/scripts/app",
            "app",
            "[]",
            &[],
            Some((
                &wanted,
                &[Removal::of_production("d-old", "old.example.com")],
            )),
        );
        let cron_err = outcome.cron.unwrap_err();
        let (changes, result) = outcome.domains.unwrap();
        assert_eq!(result, Ok(()));
        let msg = format_failure(
            "cron triggers",
            &cron_err,
            &["Worker upload", "custom domains"],
            &changes.removed_lines(),
        );
        assert!(
            msg.contains("Failed: cron triggers (HTTP 500: cron boom (10000))\n"),
            "{msg}"
        );
        assert!(
            msg.contains("  steps already applied: Worker upload, custom domains\n"),
            "{msg}"
        );
        assert!(
            msg.contains("  domains removed (not in Worker::domains): old.example.com\n"),
            "{msg}"
        );
        assert!(
            msg.contains("  run the same command again to complete all steps\n"),
            "{msg}"
        );
        let msg_no_removed = format_failure("cron triggers", &cron_err, &["Worker upload"], &[]);
        assert!(
            !msg_no_removed.contains("domains removed"),
            "{msg_no_removed}"
        );
    }

    #[test]
    fn detach_queues_runs_with_bounded_concurrency_and_fails_fast() {
        use std::sync::Arc;

        // The deletes are answered once MAX_API_CONCURRENCY of them are in flight at the same time
        let overlap = Arc::new(crate::overlap::Overlap::new(MAX_API_CONCURRENCY));
        let overlap_srv = Arc::clone(&overlap);

        let server = MockServer::start(move |method, _| {
            assert_eq!(method, "DELETE");
            overlap_srv.call(|| {
                (
                    200,
                    r#"{"success":true,"errors":[],"result":{}}"#.to_string(),
                )
            })
        });

        let detaches: Vec<Detach> = (0..6)
            .map(|i| Detach {
                queue: format!("q-{i}"),
                queue_id: format!("qid-{i}"),
                consumer_id: format!("cid-{i}"),
            })
            .collect();
        let api = Api::for_test(server.base.clone(), "acc", "tok");
        detach_queues(&api, &detaches).expect("all detaches succeed");

        assert_eq!(
            overlap.peak(),
            MAX_API_CONCURRENCY,
            "expected exactly MAX_API_CONCURRENCY deletes in flight at the same time"
        );
        assert!(overlap.kept(), "a wait for the other calls ran out");
    }

    #[test]
    fn fetch_report_info_parallelizes_when_workers_dev_enabled_and_skips_subdomain_when_disabled() {
        use std::sync::Arc;

        // The two requests are answered once both are in flight at the same time (after that, requests do not wait)
        let overlap = Arc::new(crate::overlap::Overlap::new(2));
        let overlap_srv = Arc::clone(&overlap);
        let subdomain_calls = Arc::new(AtomicUsize::new(0));
        let subdomain_srv = Arc::clone(&subdomain_calls);

        let server = MockServer::start(move |method, path| {
            assert_eq!(method, "GET");
            overlap_srv.call(|| {
                if path.ends_with("/workers/subdomain") {
                    subdomain_srv.fetch_add(1, Ordering::SeqCst);
                    (200, r#"{"success":true,"errors":[],"result":{"subdomain":"my-sub"}}"#.to_string())
                } else {
                    (200, r#"{"success":true,"errors":[],"result":[{"name":"API_KEY","type":"secret_text"}]}"#.to_string())
                }
            })
        });

        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let (sub, secrets) = fetch_report_info(&api, "/workers/scripts/app", true);
        assert_eq!(sub.as_deref(), Some("my-sub"));
        assert_eq!(secrets, Some(vec!["API_KEY".to_string()]));
        assert_eq!(
            overlap.peak(),
            2,
            "expected /workers/subdomain and /secrets to be in flight at the same time"
        );
        assert!(overlap.kept(), "a wait for the other calls ran out");

        // When workers_dev is false, /workers/subdomain is not called.
        subdomain_calls.store(0, Ordering::SeqCst);
        let (sub, secrets) = fetch_report_info(&api, "/workers/scripts/app", false);
        assert_eq!(sub, None);
        assert_eq!(secrets, Some(vec!["API_KEY".to_string()]));
        assert_eq!(
            subdomain_calls.load(Ordering::SeqCst),
            0,
            "expected /workers/subdomain not to be called when workers_dev is false"
        );
    }

    fn queue_items_json(start: usize, count: usize) -> String {
        (start..start + count)
            .map(|i| format!(r#"{{"queue_id":"qid-{i}","queue_name":"q-{i}","consumers":[]}}"#))
            .collect::<Vec<_>>()
            .join(",")
    }

    /// The check of the token: which answers stop a deploy, which are only said, and which are not known.
    #[test]
    fn a_token_is_stopped_only_for_what_its_own_deploy_would_meet() {
        type Answer = (u16, &'static str);
        const OK: Answer = (200, r#"{"success":true,"errors":[],"result":{}}"#);
        const REFUSED: Answer = (
            403,
            r#"{"success":false,"errors":[{"code":10000,"message":"Authentication error"}],"result":null}"#,
        );
        const INVALID: Answer = (
            401,
            r#"{"success":false,"errors":[{"code":1000,"message":"Invalid API Token"}],"result":null}"#,
        );
        const NONE: Answer = (
            404,
            r#"{"success":false,"errors":[{"code":10007,"message":"no such Worker"}],"result":null}"#,
        );
        const ACTIVE: Answer = (
            200,
            r#"{"success":true,"errors":[],"result":{"status":"active"}}"#,
        );
        const EXPIRED: Answer = (
            200,
            r#"{"success":true,"errors":[],"result":{"status":"expired"}}"#,
        );
        const MALFORMED: Answer = (
            400,
            r#"{"success":false,"errors":[{"code":6003,"message":"Invalid request headers"}],"result":null}"#,
        );
        const BUSY: Answer = (
            500,
            r#"{"success":false,"errors":[{"code":10000,"message":"internal"}],"result":null}"#,
        );
        const CHALLENGE: Answer = (403, "<html>");
        // The Worker's setting, the user's token, the account's token, the list of accounts -> what is concluded
        let check_with = |worker: Answer, user: Answer, account: Answer, accounts: Answer| {
            let server = MockServer::start(move |method, path| {
                assert_eq!(method, "GET", "the check only reads");
                let (status, body) = match path.as_str() {
                    "/accounts/acc/workers/scripts/app/subdomain" => worker,
                    "/user/tokens/verify" => user,
                    "/accounts/acc/tokens/verify" => account,
                    "/accounts" => accounts,
                    other => panic!("{other}"),
                };
                (status, body.to_string())
            });
            access::worker(&Api::for_test(server.base.clone(), "acc", "tok"), "app")
        };
        let check = |worker, user, account| check_with(worker, user, account, INVALID);
        // A token of another account than the one the deploy goes to: it is valid, and the account is what to look at
        assert!(check_with(REFUSED, INVALID, INVALID, OK)
            .unwrap_err()
            .starts_with("it cannot use the Worker app in the account acc ("));
        assert_eq!(
            check(OK, INVALID, INVALID),
            Ok(access::Worker::Exists(None)),
            "the setting is not in the answer"
        );
        const SET: Answer = (
            200,
            r#"{"success":true,"errors":[],"result":{"enabled":true,"previews_enabled":false}}"#,
        );
        assert_eq!(
            check(SET, INVALID, INVALID),
            Ok(access::Worker::Exists(Some(Addresses {
                workers_dev: true,
                preview_urls: false,
            })))
        );
        assert_eq!(check(NONE, INVALID, INVALID), Ok(access::Worker::New));
        // Not the token's failure, or not known to be: the deploy goes on as before
        for (worker, user, account) in [
            (BUSY, INVALID, INVALID),
            (CHALLENGE, INVALID, INVALID),
            (MALFORMED, ACTIVE, INVALID),
            (MALFORMED, BUSY, INVALID),
        ] {
            assert_eq!(
                check(worker, user, account),
                Ok(access::Worker::Unknown),
                "{worker:?}"
            );
        }
        // A token that is active, of a user or of the account, or that could not be asked about: its permissions
        for (user, account) in [(ACTIVE, INVALID), (INVALID, ACTIVE), (BUSY, BUSY)] {
            let why = check(REFUSED, user, account).unwrap_err();
            assert!(why.starts_with("it cannot use the Worker app in the account acc (HTTP 403: Authentication error (10000))") && why.contains("Workers Scripts: Edit"), "{why}");
        }
        for worker in [REFUSED, INVALID, MALFORMED] {
            assert!(
                check(worker, INVALID, REFUSED)
                    .unwrap_err()
                    .starts_with("Cloudflare does not accept the token ("),
                "{worker:?}"
            );
        }
        assert!(check(REFUSED, EXPIRED, INVALID)
            .unwrap_err()
            .starts_with("the token is expired, not active ("));
    }

    /// The zones of the domains a deploy adds: found by name from the longest, asked once each, and never a failure.
    #[test]
    fn a_zone_the_token_may_not_change_is_named() {
        let log = std::sync::Arc::new(Mutex::new(Vec::new()));
        let shared = std::sync::Arc::clone(&log);
        let server = MockServer::start(move |method, path| {
            assert_eq!(method, "GET");
            shared.lock().unwrap().push(path.clone());
            let zone = |name: &str, id: &str| {
                (
                    200,
                    format!(
                        r#"{{"success":true,"errors":[],"result":[{{"name":"{name}","id":"{id}"}}]}}"#
                    ),
                )
            };
            match path.as_str() {
                "/zones?name=good.example&account.id=acc" => zone("good.example", "z1"),
                "/zones?name=closed.example&account.id=acc" => zone("closed.example", "z2"),
                "/zones/z1/workers/routes" => (200, r#"{"success":true,"errors":[],"result":[]}"#.to_string()),
                "/zones/z2/workers/routes" => (403, r#"{"success":false,"errors":[{"code":10000,"message":"Authentication error"}],"result":null}"#.to_string()),
                p if p.starts_with("/zones?name=") => (200, r#"{"success":true,"errors":[],"result":[]}"#.to_string()),
                other => panic!("{other}"),
            }
        });
        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let hosts = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert!(access::zones(&api, &hosts(&["good.example", "a.b.good.example"])).is_empty());
        let asked = log.lock().unwrap().clone();
        assert_eq!(
            asked
                .iter()
                .filter(|p| p.contains("name=good.example&"))
                .count(),
            1,
            "{asked:?}"
        );
        assert_eq!(
            asked
                .iter()
                .filter(|p| p.ends_with("/z1/workers/routes"))
                .count(),
            1,
            "{asked:?}"
        );
        let lines = access::zones(
            &api,
            &hosts(&["www.closed.example", "closed.example", "hidden.example"]),
        );
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(
            lines[0]
                .starts_with("the token cannot read the Workers routes of the zone closed.example")
                && lines[0].contains("Workers Routes: Edit"),
            "{lines:?}"
        );
        assert!(
            lines[1].starts_with("the token does not show the zone of hidden.example"),
            "{lines:?}"
        );
    }

    /// The routes of a mode: read before the deploy writes, added when they are missing, removed when they are given up, and never taken.
    #[test]
    fn routes_are_added_and_removed_and_never_taken() {
        let log = std::sync::Arc::new(Mutex::new(Vec::new()));
        let shared = std::sync::Arc::clone(&log);
        let server = MockServer::start(move |method, path| {
            shared.lock().unwrap().push(format!("{method} {path}"));
            let ok = |result: &str| {
                (
                    200,
                    format!(r#"{{"success":true,"errors":[],"result":{result}}}"#),
                )
            };
            let refused = (403, r#"{"success":false,"errors":[{"code":10000,"message":"Authentication error"}],"result":null}"#.to_string());
            match (method.as_str(), path.as_str()) {
                (_, "/zones?name=example.com&account.id=acc") => ok(r#"[{"name":"example.com","id":"z1"}]"#),
                (_, "/zones?name=closed.example&account.id=acc") => ok(r#"[{"name":"closed.example","id":"z2"}]"#),
                (_, "/zones?name=read.example&account.id=acc") => ok(r#"[{"name":"read.example","id":"z3"}]"#),
                (_, "/zones?name=late.example&account.id=acc") => ok(r#"[{"name":"late.example","id":"z5"}]"#),
                (_, "/zones?name=odd.example&account.id=acc") => ok(r#"[{"name":"odd.example","id":"z4"}]"#),
                (_, p) if p.starts_with("/zones?name=") => ok("[]"),
                ("GET", "/zones/z1/workers/routes") => ok(
                    r#"[{"id":"1","pattern":"example.com/api/*","script":"app"},{"id":"2","pattern":"example.com/old/*","script":"app"},
                        {"id":"3","pattern":"example.com/taken/*","script":"other"},{"id":"4","pattern":"example.com/off/*"},
                        {"id":"5","pattern":"*example.com/*","script":"front"},{"id":"6","pattern":"https://example.com/new/special*","script":"other"}]"#,
                ),
                ("GET", "/zones/z1/workers/routes/2") => ok(r#"{"id":"2","pattern":"example.com/old/*","script":"app"}"#),
                ("GET", "/zones/z1/workers/routes/1") => ok(r#"{"id":"1","pattern":"example.com/api/*","script":"other"}"#),
                ("DELETE", "/zones/z1/workers/routes/2") => ok(r#"{"id":"2"}"#),
                ("GET", "/zones/z3/workers/routes") => ok("[]"),
                ("GET", "/zones/z4/workers/routes") => ok("{}"),
                ("POST", "/zones/z1/workers/routes") => ok(r#"{"id":"7"}"#),
                // A list that is behind: it has the routes once an addition was refused
                ("GET", "/zones/z5/workers/routes") if shared.lock().unwrap().iter().any(|call| call.starts_with("POST /zones/z5/")) => {
                    ok(r#"[{"id":"8","pattern":"late.example/a","script":"app"},{"id":"9","pattern":"late.example/b","script":"other"}]"#)
                }
                ("GET", "/zones/z5/workers/routes") => ok("[]"),
                ("POST", "/zones/z5/workers/routes") => (409, r#"{"success":false,"errors":[{"code":10020,"message":"A route with the same pattern already exists"}],"result":null}"#.to_string()),
                _ => refused,
            }
        });
        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let list = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let plan = |names: &[&str]| routes::plan(&api, "app", &list(names), &[]);
        let written = || {
            log.lock()
                .unwrap()
                .iter()
                .filter(|call| !call.starts_with("GET "))
                .cloned()
                .collect::<Vec<_>>()
        };

        // No route declared: nothing is asked
        plan(&[]).unwrap();
        assert!(log.lock().unwrap().is_empty());

        // The same routes again: nothing is written. The one that is not declared stays, and is named
        let same = plan(&["example.com/api/*"]).unwrap();
        assert_eq!(
            (same.undeclared.clone(), same.notes.len()),
            (list(&["example.com/old/*"]), 0)
        );
        routes::apply(&api, "app", &same).unwrap();
        assert!(written().is_empty(), "{:?}", written());

        // A missing one is added alone, and what it shares paths with is said: the broader pattern and the narrower one
        let new = plan(&["example.com/api/*", "example.com/new/*"]).unwrap();
        assert_eq!(new.notes.len(), 2, "{:?}", new.notes);
        assert!(
            new.notes[0].contains("shares paths with *example.com/* (the Worker front)")
                && new.notes[1].contains("https://example.com/new/special* (the Worker other)"),
            "{:?}",
            new.notes
        );
        routes::apply(&api, "app", &new).unwrap();
        assert_eq!(written(), ["POST /zones/z1/workers/routes"]);
        assert_eq!(
            log.lock()
                .unwrap()
                .iter()
                .filter(|call| call.starts_with("GET /zones?name=example.com"))
                .count(),
            2,
            "a zone is looked up once for each plan"
        );

        // Not free: another Worker's, and one with no Worker. All are named, and nothing is written
        let why = plan(&[
            "example.com/taken/*",
            "example.com/off/*",
            "example.com/new/*",
        ])
        .unwrap_err();
        assert!(why.starts_with("example.com/taken/* is a route of the Worker other; example.com/off/* is a route with no Worker"), "{why}");
        // A zone the token does not show, one whose routes it cannot read, and an answer in another form
        assert!(plan(&["hidden.example/api/*"])
            .unwrap_err()
            .starts_with("the token does not show the zone of hidden.example"));
        let why = plan(&["closed.example/api/*"]).unwrap_err();
        assert!(
            why.contains("the zone closed.example could not be read")
                && why.contains("Workers Routes: Edit"),
            "{why}"
        );
        assert!(plan(&["odd.example/api/*"])
            .unwrap_err()
            .contains("not in the expected form"));
        assert_eq!(written().len(), 1);

        // A token that may only read passes the plan and is refused at the write: what was added before it is said
        let part = plan(&["example.com/new/*", "read.example/a", "read.example/b"]).unwrap();
        let why = routes::apply(&api, "app", &part).unwrap_err();
        assert!(
            why.starts_with("read.example/a: HTTP 403") && why.contains("Workers Routes: Edit"),
            "{why}"
        );
        assert!(why.ends_with("Done before it, and it stays: example.com/new/* added. Not done: read.example/a (to add), read.example/b (to add)"), "{why}");

        // Made since the list was read: this Worker's is as declared, and another Worker's is not taken
        let why = routes::apply(
            &api,
            "app",
            &plan(&["late.example/a", "late.example/b"]).unwrap(),
        )
        .unwrap_err();
        assert!(
            why.starts_with("late.example/b: HTTP 409") && why.contains("late.example/a added"),
            "{why}"
        );

        // Given up: this Worker's is removed, after what is added. One that is not there is no failure, and one that is
        // another Worker's stops before anything is written
        log.lock().unwrap().clear();
        let detach =
            |names: &[&str], gone: &[&str]| routes::plan(&api, "app", &list(names), &list(gone));
        let last = detach(
            &["example.com/new/*"],
            &["example.com/old/*", "example.com/never/*"],
        )
        .unwrap();
        assert_eq!(
            (last.removed(), last.gone.clone(), last.undeclared.clone()),
            (
                list(&["example.com/old/*"]),
                list(&["example.com/never/*"]),
                list(&["example.com/api/*"])
            )
        );
        routes::apply(&api, "app", &last).unwrap();
        assert_eq!(
            written(),
            [
                "POST /zones/z1/workers/routes",
                "DELETE /zones/z1/workers/routes/2"
            ]
        );
        assert!(detach(&[], &["example.com/taken/*"])
            .unwrap_err()
            .starts_with(
                "example.com/taken/* is a route of the Worker other. No route was changed"
            ));
        // Given to another Worker, or removed, since the plan was read
        log.lock().unwrap().clear();
        let why =
            routes::apply(&api, "app", &detach(&[], &["example.com/api/*"]).unwrap()).unwrap_err();
        assert!(
            why.starts_with("example.com/api/*: it is not this Worker's any more")
                && why.ends_with("Not done: example.com/api/* (to remove)"),
            "{why}"
        );
        assert!(written().is_empty(), "{:?}", written());
    }

    #[test]
    fn preflight_runs_plan_queues_and_session_keys_in_parallel_and_preserves_error_precedence() {
        use std::sync::Arc;

        // Both pre-flight reads are answered once both are in flight at the same time.
        let overlap = Arc::new(crate::overlap::Overlap::new(2));
        let overlap_srv = Arc::clone(&overlap);

        let server = MockServer::start(move |method, path| {
            assert_eq!(method, "GET");
            overlap_srv.call(|| {
                if path.contains("/secrets") {
                    (200, r#"{"success":true,"errors":[],"result":[{"name":"HERMET_SESSION_KEY_1","type":"secret_text"}]}"#.to_string())
                } else {
                    (200, r#"{"success":true,"errors":[],"result":[],"result_info":{"page":1,"per_page":100,"total_count":0,"total_pages":0}}"#.to_string())
                }
            })
        });

        let me =
            Resolved::from_config_json(r#"{"mode":"default","wrangler":{"name":"app"}}"#, false)
                .unwrap();
        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let (queue_res, keys_res) = preflight(&api, &me, "app", Some("/workers/scripts/app"));
        assert!(queue_res.unwrap().unread.is_none());
        assert!(matches!(keys_res.unwrap(), Some(SessionKeys::Numbers(v)) if v == [1]));
        assert_eq!(
            overlap.peak(),
            2,
            "expected plan_queues and session_keys to be in flight at the same time"
        );
        assert!(overlap.kept(), "a wait for the other calls ran out");

        // Error precedence: when both pre-flight calls fail, both errors are returned and matching queue_res first
        // reports the queue failure before the session-key failure.
        let server = MockServer::start(|_method, path| {
            if path.contains("/secrets") {
                (500, r#"{"success":false,"errors":[{"code":10000,"message":"secrets boom"}],"result":null}"#.to_string())
            } else {
                (403, r#"{"success":false,"errors":[{"code":10000,"message":"queues refused"}],"result":null}"#.to_string())
            }
        });
        let me_with_queue = Resolved::from_config_json(
            r#"{"mode":"default","wrangler":{"name":"app","queues":{"producers":[{"binding":"JOBS","queue":"jobs"}]}}}"#,
            false,
        )
        .unwrap();
        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let (queue_res, keys_res) =
            preflight(&api, &me_with_queue, "app", Some("/workers/scripts/app"));
        let first_err = match queue_res {
            Err(why) => format!("Failed: queues ({why})"),
            Ok(_) => match keys_res {
                Err(ref why) => format!("Failed: session key ({why})"),
                Ok(_) => panic!("expected failure"),
            },
        };
        assert!(first_err.contains("Failed: queues (HTTP 403: queues refused (10000). This takes the token permission Queues: Edit"), "{first_err}");
        assert!(keys_res.err().unwrap().contains("secrets boom"));

        // The same site without sessions still checks queues, but a failed secret lookup cannot block it.
        let (queue_res, keys_res) = preflight(&api, &me_with_queue, "app", None);
        assert!(queue_res.err().unwrap().contains("queues refused"));
        assert!(keys_res.unwrap().is_none());
    }

    #[test]
    fn list_queues_paginates_with_result_info_and_bounded_concurrency() {
        use std::sync::Arc;

        // 6 pages (520 queues): page 1 runs first, then pages 2..=6 run via run_bounded with MAX_API_CONCURRENCY (4)
        // in flight at once. Page 2 finishes after the other 3 in its wave, proving result order is preserved.
        let overlap = Arc::new(crate::overlap::Overlap::new(MAX_API_CONCURRENCY));
        let overlap_srv = Arc::clone(&overlap);

        let server = MockServer::start(move |method, path| {
            assert_eq!(method, "GET");
            let page: usize = path
                .split("page=")
                .nth(1)
                .and_then(|s| s.split('&').next())
                .and_then(|s| s.parse().ok())
                .unwrap();
            let start = (page - 1) * 100;
            let count = (520usize.saturating_sub(start)).min(100);
            let body = format!(
                r#"{{"success":true,"errors":[],"result":[{}],"result_info":{{"page":{page},"per_page":100,"total_count":520,"total_pages":6}}}}"#,
                queue_items_json(start, count)
            );
            if page == 1 {
                return (200, body);
            }
            overlap_srv.call(|| {
                if page == 2 {
                    overlap_srv.wait_done(MAX_API_CONCURRENCY - 1);
                }
                (200, body)
            })
        });

        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let queues = list_queues(&api).expect("multi-page list succeeds");
        assert_eq!(queues.len(), 520);
        for (i, (name, id, _)) in queues.iter().enumerate() {
            assert_eq!(name, &format!("q-{i}"));
            assert_eq!(id, &format!("qid-{i}"));
        }
        assert_eq!(
            overlap.peak(),
            MAX_API_CONCURRENCY,
            "expected exactly MAX_API_CONCURRENCY page fetches in flight"
        );
        assert!(overlap.kept(), "a wait for the other calls ran out");

        // result_info with total_count + per_page (without total_pages) also paginates concurrently.
        let overlap = Arc::new(crate::overlap::Overlap::new(2));
        let overlap_srv = Arc::clone(&overlap);
        let server = MockServer::start(move |_method, path| {
            let page: usize = path
                .split("page=")
                .nth(1)
                .and_then(|s| s.split('&').next())
                .and_then(|s| s.parse().ok())
                .unwrap();
            let start = (page - 1) * 100;
            let count = (250usize.saturating_sub(start)).min(100);
            let body = format!(
                r#"{{"success":true,"errors":[],"result":[{}],"result_info":{{"page":{page},"per_page":100,"total_count":250}}}}"#,
                queue_items_json(start, count)
            );
            if page == 1 {
                (200, body)
            } else {
                overlap_srv.call(|| (200, body))
            }
        });
        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let queues = list_queues(&api).expect("total_count pagination succeeds");
        assert_eq!(queues.len(), 250);
        assert_eq!(queues[0].0, "q-0");
        assert_eq!(queues[249].0, "q-249");
        assert_eq!(overlap.peak(), 2);
        assert!(overlap.kept());

        // Error precedence across concurrent pages: page 3 fails before page 2, but page 2's error wins.
        let both = Arc::new(crate::overlap::Overlap::new(2));
        let both_srv = Arc::clone(&both);
        let server = MockServer::start(move |_method, path| {
            let page: usize = path
                .split("page=")
                .nth(1)
                .and_then(|s| s.split('&').next())
                .and_then(|s| s.parse().ok())
                .unwrap();
            if page == 1 {
                return (
                    200,
                    format!(
                        r#"{{"success":true,"errors":[],"result":[{}],"result_info":{{"page":1,"per_page":100,"total_count":300,"total_pages":3}}}}"#,
                        queue_items_json(0, 100)
                    ),
                );
            }
            both_srv.call(|| {
                if page == 2 {
                    both_srv.wait_done(1);
                    (500, r#"{"success":false,"errors":[{"code":10000,"message":"page 2 boom"}],"result":null}"#.to_string())
                } else {
                    (500, r#"{"success":false,"errors":[{"code":10000,"message":"page 3 boom"}],"result":null}"#.to_string())
                }
            })
        });
        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let err = list_queues(&api).unwrap_err();
        assert!(
            err.contains("page 2 boom"),
            "expected lowest-page error, got: {err}"
        );
        assert!(both.kept());
    }

    #[test]
    fn list_queues_stops_after_page_one_on_exact_100_and_fails_fast_over_limit() {
        use std::sync::Arc;

        // Exact 100 queues with total_pages: 1 -> 1 request, 0 extra empty-page requests.
        for result_info in [
            r#""result_info":{"page":1,"per_page":100,"total_count":100,"total_pages":1}"#,
            r#""result_info":{"page":1,"per_page":100,"total_count":100}"#,
        ] {
            let calls = Arc::new(AtomicUsize::new(0));
            let calls_srv = Arc::clone(&calls);
            let server = MockServer::start(move |_method, _path| {
                calls_srv.fetch_add(1, Ordering::SeqCst);
                (
                    200,
                    format!(
                        r#"{{"success":true,"errors":[],"result":[{}],{result_info}}}"#,
                        queue_items_json(0, 100)
                    ),
                )
            });
            let api = Api::for_test(server.base.clone(), "acc", "tok");
            let queues = list_queues(&api).expect("exact 100 succeeds");
            assert_eq!(queues.len(), 100);
            assert_eq!(
                calls.load(Ordering::SeqCst),
                1,
                "expected 1 request with {result_info}"
            );
        }

        // total_pages > 100 (or total_count > 10000) fails fast after page 1 without fetching pages 2..100.
        for result_info in [
            r#""result_info":{"page":1,"per_page":100,"total_count":10100,"total_pages":101}"#,
            r#""result_info":{"page":1,"per_page":100,"total_count":10001}"#,
        ] {
            let calls = Arc::new(AtomicUsize::new(0));
            let calls_srv = Arc::clone(&calls);
            let server = MockServer::start(move |_method, _path| {
                calls_srv.fetch_add(1, Ordering::SeqCst);
                (
                    200,
                    format!(
                        r#"{{"success":true,"errors":[],"result":[{}],{result_info}}}"#,
                        queue_items_json(0, 100)
                    ),
                )
            });
            let api = Api::for_test(server.base.clone(), "acc", "tok");
            let err = list_queues(&api).unwrap_err();
            assert_eq!(
                err,
                "the account has more queues than hermet deploy reads (10000)"
            );
            assert_eq!(
                calls.load(Ordering::SeqCst),
                1,
                "expected fail-fast after page 1 with {result_info}"
            );
        }
    }

    #[test]
    fn list_queues_falls_back_to_sequential_when_result_info_missing() {
        use std::sync::Arc;

        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_srv = Arc::clone(&seen);
        let server = MockServer::start(move |_method, path| {
            let page: usize = path
                .split("page=")
                .nth(1)
                .and_then(|s| s.split('&').next())
                .and_then(|s| s.parse().ok())
                .unwrap();
            seen_srv.lock().unwrap().push(page);
            let (start, count) = match page {
                1 => (0, 100),
                2 => (100, 100),
                3 => (200, 3),
                _ => (0, 0),
            };
            (
                200,
                format!(
                    r#"{{"success":true,"errors":[],"result":[{}]}}"#,
                    queue_items_json(start, count)
                ),
            )
        });

        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let queues = list_queues(&api).expect("fallback pagination succeeds");
        assert_eq!(queues.len(), 203);
        assert_eq!(queues[0].0, "q-0");
        assert_eq!(queues[202].0, "q-202");
        assert_eq!(*seen.lock().unwrap(), vec![1, 2, 3]);
    }

    fn declared_consumer(
        queue: &str,
        dead_letter_queue: Option<&str>,
    ) -> (QueueConsumer, QueueConsumerSettings) {
        (
            QueueConsumer {
                consumer: String::new(),
                queue: queue.to_string(),
                max_batch_size: None,
                max_batch_timeout: None,
                max_retries: None,
                dead_letter_queue: dead_letter_queue.map(str::to_string),
            },
            QueueConsumerSettings::default(),
        )
    }

    #[test]
    fn plan_queues_from_reports_missing_queues_sorted_and_deduped() {
        let queues: Vec<QueueAt> = vec![("present".into(), "q-present".into(), vec![])];
        let producers = vec![
            ("P1".into(), "zeta".into()),
            ("P2".into(), "present".into()),
            ("P3".into(), "alpha".into()),
        ];
        let declared = vec![declared_consumer("alpha", Some("dlq-beta"))];

        let err = match plan_queues_from(&queues, &producers, declared, &[], "app") {
            Ok(_) => panic!("expected missing queues error"),
            Err(e) => e,
        };
        assert!(
            err.starts_with(
                "queues this mode names are not in this account: alpha, dlq-beta, zeta."
            ),
            "{err}"
        );
        assert!(err.contains("Create them"), "{err}");

        // Single missing queue uses singular phrasing.
        let err = match plan_queues_from(
            &queues,
            &[("P1".into(), "only-one".into())],
            vec![],
            &[],
            "app",
        ) {
            Ok(_) => panic!("expected single missing queue error"),
            Err(e) => e,
        };
        assert!(
            err.starts_with("a queue this mode names is not in this account: only-one."),
            "{err}"
        );
        assert!(err.contains("Create it"), "{err}");
    }

    #[test]
    fn plan_queues_from_reports_taken_consumers_in_declared_order() {
        let queues: Vec<QueueAt> = vec![
            (
                "q-worker".into(),
                "id-1".into(),
                vec![("c-1".into(), Some("other-worker".into()))],
            ),
            ("q-http".into(), "id-2".into(), vec![("c-2".into(), None)]),
            (
                "q-own".into(),
                "id-3".into(),
                vec![("c-3".into(), Some("app".into()))],
            ),
        ];
        let declared = vec![
            declared_consumer("q-http", None),
            declared_consumer("q-own", None),
            declared_consumer("q-worker", None),
        ];

        let err = match plan_queues_from(&queues, &[], declared, &[], "app") {
            Ok(_) => panic!("expected taken consumer error"),
            Err(e) => e,
        };
        assert!(
            err.starts_with(
                "q-http has a consumer that is not a Worker; q-worker has the Worker other-worker as its consumer."
            ),
            "{err}"
        );
    }

    #[test]
    fn plan_queues_from_reports_unnamed_consumers_in_account_order() {
        let queues: Vec<QueueAt> = vec![
            (
                "q-declared".into(),
                "id-1".into(),
                vec![("c-1".into(), Some("app".into()))],
            ),
            (
                "q-orphan-z".into(),
                "id-2".into(),
                vec![("c-2".into(), Some("app".into()))],
            ),
            (
                "q-detached".into(),
                "id-3".into(),
                vec![("c-3".into(), Some("app".into()))],
            ),
            (
                "q-orphan-a".into(),
                "id-4".into(),
                vec![("c-4".into(), Some("app".into()))],
            ),
        ];
        let declared = vec![declared_consumer("q-declared", None)];
        let detached = vec!["q-detached".to_string()];

        let err = match plan_queues_from(&queues, &[], declared, &detached, "app") {
            Ok(_) => panic!("expected unnamed consumer error"),
            Err(e) => e,
        };
        assert!(
            err.contains("the Worker app is the consumer of queues, which this mode does not name: q-orphan-z, q-orphan-a."),
            "{err}"
        );
        assert!(err.contains(r#".name("q-orphan-z")"#), "{err}");
        assert!(err.contains(" (one line for each queue)"), "{err}");
    }

    #[test]
    fn plan_queues_from_handles_duplicate_queue_names_and_error_precedence() {
        // Duplicate queue names: Pass 2 matches the first entry; Pass 4 detaches every matching entry.
        let queues: Vec<QueueAt> = vec![
            (
                "dup-attach".into(),
                "id-first".into(),
                vec![("c-first".into(), Some("app".into()))],
            ),
            ("dup-attach".into(), "id-second".into(), vec![]),
            (
                "dup-detach".into(),
                "id-d1".into(),
                vec![("c-d1".into(), Some("app".into()))],
            ),
            (
                "dup-detach".into(),
                "id-d2".into(),
                vec![
                    ("c-other".into(), Some("other".into())),
                    ("c-d2".into(), Some("app".into())),
                ],
            ),
            ("not-mine".into(), "id-nm".into(), vec![]),
        ];
        let declared = vec![declared_consumer("dup-attach", None)];
        let detached = vec![
            "dup-detach".to_string(),
            "not-mine".to_string(),
            "absent".to_string(),
        ];

        let plan = plan_queues_from(&queues, &[], declared, &detached, "app")
            .expect("duplicate queue names plan succeeds");
        assert_eq!(plan.attach.len(), 1);
        assert_eq!(plan.attach[0].queue_id, "id-first");
        assert_eq!(plan.attach[0].consumer_id.as_deref(), Some("c-first"));

        let detached_pairs: Vec<(&str, &str, &str)> = plan
            .detach
            .iter()
            .map(|d| {
                (
                    d.queue.as_str(),
                    d.queue_id.as_str(),
                    d.consumer_id.as_str(),
                )
            })
            .collect();
        assert_eq!(
            detached_pairs,
            vec![
                ("dup-detach", "id-d1", "c-d1"),
                ("dup-detach", "id-d2", "c-d2"),
            ]
        );
        assert_eq!(plan.not_attached, vec!["not-mine", "absent"]);

        // Error precedence: missing > taken > unnamed.
        let queues_all_errors: Vec<QueueAt> = vec![
            (
                "taken-q".into(),
                "id-t".into(),
                vec![("c-t".into(), Some("other".into()))],
            ),
            (
                "orphan-q".into(),
                "id-o".into(),
                vec![("c-o".into(), Some("app".into()))],
            ),
        ];
        let err_missing = match plan_queues_from(
            &queues_all_errors,
            &[("P".into(), "missing-q".into())],
            vec![declared_consumer("taken-q", None)],
            &[],
            "app",
        ) {
            Ok(_) => panic!("expected missing error first"),
            Err(e) => e,
        };
        assert!(
            err_missing.contains("not in this account: missing-q"),
            "{err_missing}"
        );

        let err_taken = match plan_queues_from(
            &queues_all_errors,
            &[],
            vec![declared_consumer("taken-q", None)],
            &[],
            "app",
        ) {
            Ok(_) => panic!("expected taken error before unnamed"),
            Err(e) => e,
        };
        assert!(
            err_taken.contains("taken-q has the Worker other"),
            "{err_taken}"
        );

        let err_unnamed = match plan_queues_from(&queues_all_errors, &[], vec![], &[], "app") {
            Ok(_) => panic!("expected unnamed error"),
            Err(e) => e,
        };
        assert!(err_unnamed.contains("orphan-q"), "{err_unnamed}");
    }

    #[test]
    fn plan_queues_from_scales_to_10000_queues() {
        let total = 10_000usize;
        let queues: Vec<QueueAt> = (0..total)
            .map(|i| {
                let consumers = if i < 200 || (5000..5200).contains(&i) {
                    vec![(format!("cid-{i}"), Some("app".to_string()))]
                } else {
                    vec![]
                };
                (format!("queue-{i}"), format!("qid-{i}"), consumers)
            })
            .collect();
        let producers: Vec<(String, String)> = (200..400)
            .map(|i| (format!("BIND_{i}"), format!("queue-{i}")))
            .collect();
        let declared: Vec<(QueueConsumer, QueueConsumerSettings)> = (0..200)
            .map(|i| declared_consumer(&format!("queue-{i}"), Some(&format!("queue-{}", i + 1000))))
            .collect();
        let detached: Vec<String> = (5000..5250).map(|i| format!("queue-{i}")).collect();

        let plan = plan_queues_from(&queues, &producers, declared, &detached, "app")
            .expect("10,000-queue plan succeeds");
        assert_eq!(plan.attach.len(), 200);
        assert_eq!(plan.attach[0].queue_id, "qid-0");
        assert_eq!(plan.attach[199].queue_id, "qid-199");
        assert_eq!(plan.detach.len(), 200);
        assert_eq!(plan.detach[0].queue_id, "qid-5000");
        assert_eq!(plan.detach[199].queue_id, "qid-5199");
        assert_eq!(plan.not_attached.len(), 50);
        assert_eq!(plan.not_attached[0], "queue-5200");
        assert_eq!(plan.not_attached[49], "queue-5249");
    }
}
