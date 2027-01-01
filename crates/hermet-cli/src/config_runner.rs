//! The config runner: how the CLI evaluates a site's `cloudflare.rs`.
//!
//! `cloudflare.rs` is ordinary Rust, so the CLI builds a small program around it (natively) and runs it:
//! `<site>/.hermet/config-runner`, whose `main` is `hermet_config::run_cli(&site::site())`. The CLI reads what that run
//! printed. Nothing is kept between commands but the compiled program: the values are evaluated on every command, so a
//! changed environment variable is always seen. Within one command (`hermet dev`, for every build it makes), what
//! `cargo metadata` resolved is kept for as long as the files it was resolved from stay as they are ([`Resolution`]).
//!
//! - **Cargo decides whether anything needs rebuilding.** It knows every input: `cloudflare.rs`, the files it pulls in
//!   (`mod`, `include!`, `include_str!`), `hermet-config`, the toolchain. The CLI keeps no fingerprint of its own.
//! - **`cargo run`, not a build followed by a fixed path.** What runs is what cargo just built, wherever a
//!   `CARGO_TARGET_DIR` or `build.target` setting would put it; `--target-dir` keeps the build under the site and
//!   `--target` is this machine's own (a Worker site often sets `wasm32-unknown-unknown`).
//! - **The same `hermet-config` as the site's build script.** The runner depends on the copy the site's own build
//!   dependencies resolve to (`cargo metadata`: the site's package, then its dependency graph, so its `Cargo.lock`), so
//!   `hermet check` and `build.rs` evaluate with the same code, whether the site takes Hermet from a path or from git.
//!   Another member of the same workspace, with another `hermet-config` or the only one, does not matter.
//! - **Filtered environment.** Cargo and the runner do not inherit `CLOUDFLARE_*` or the legacy `CF_*` credentials,
//!   so `ctx.require_env` cannot see those names. This filter does not isolate processes. Even `deploy --no-build`
//!   evaluates the site's `cloudflare.rs`, which must be trusted.

use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::{Duration, SystemTime},
};

use hermet_build::{credentials, json::Json};

/// The site's configuration file (at the site root, beside `Cargo.toml`).
pub(crate) const CONFIG_RS: &str = "cloudflare.rs";

/// What to ask the runner (`hermet_config::run_cli`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ask<'a> {
    /// One mode's resolved configuration. Only that mode's function is called
    Mode(&'a str),
    /// The mode names. No function is called (no command asks for only this yet)
    #[cfg_attr(not(test), allow(dead_code))]
    Modes,
    /// Every mode, to the end
    All,
    /// The same, and what the site gives its Previews (`Site::preview`), which is no mode
    AllAndPreview,
    /// The configuration of the site's Previews, made from `default`
    Preview,
}

/// What the runner printed (one JSON record per line; see `hermet_config::run_cli`), and whether it reported a problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Output {
    /// `false` when the runner exited with 1: at least one record is an `error`
    pub ok: bool,
    pub stdout: String,
}

/// What Cargo resolves the site's build script to (`cargo metadata` run in the site folder, so after Cargo has brought
/// `Cargo.lock` in step with the manifests as they are now).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SiteCrates {
    /// The folder of the `hermet-config` the site's build script is built with
    pub config_dir: PathBuf,
    /// The `hermet-build` the site's build script is built with (none when the site depends on `hermet-config` alone)
    pub hermet_build: Vec<HermetBuild>,
    /// The `Cargo.lock` those come from, relative to the site folder (`Cargo.lock`; `../Cargo.lock` for a member of a
    /// workspace one folder up). Cargo names the workspace root; it is not worked out here
    pub lock: String,
}

/// One `hermet-build` package as Cargo resolved it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HermetBuild {
    pub version: String,
    /// Where it comes from (`git+https://…?tag=v0.1.0#<commit>`, `registry+…`). `None` for a path dependency
    pub source: Option<String>,
}

/// Builds the runner if needed and runs it. `Err` when it could not be run at all (no `cloudflare.rs`, `hermet-config`
/// not among the site's dependencies, `cloudflare.rs` does not compile): the text says what to do.
#[cfg(test)]
pub(crate) fn run(site: &Path, ask: Ask) -> Result<Output, String> {
    evaluate(site, ask).1
}

/// [`run`], and what Cargo resolved the site's build script to. That part is there whenever `cargo metadata` could be
/// read, also when the configuration then could not be evaluated: a site on another version of Hermet is a likely reason.
pub(crate) fn evaluate(site: &Path, ask: Ask) -> (Option<SiteCrates>, Result<Output, String>) {
    let site = match crate::canonical(site) {
        Ok(site) => site,
        Err(e) => {
            return (
                None,
                Err(format!(
                    "cannot read the site folder {}: {e}",
                    site.display()
                )),
            )
        }
    };
    let config = site.join(CONFIG_RS);
    if !config.is_file() {
        return (
            None,
            Err(format!(
                "{} has no {CONFIG_RS} (the site's Cloudflare configuration)",
                site.display()
            )),
        );
    }
    let crates = match site_crates(&site) {
        Ok(crates) => crates,
        Err((crates, e)) => return (crates, Err(e)),
    };
    let result = run_runner(&site, &config, &crates.config_dir, ask);
    (Some(crates), result)
}

fn run_runner(site: &Path, config: &Path, config_crate: &Path, ask: Ask) -> Result<Output, String> {
    let runner = site.join(".hermet").join("config-runner");
    fs::create_dir_all(runner.join("src"))
        .map_err(|e| format!("cannot create {}: {e}", runner.display()))?;
    write_if_changed(&runner.join("Cargo.toml"), &runner_manifest(config_crate))?;
    write_if_changed(&runner.join("src").join("main.rs"), &runner_main(config))?;

    let mut cargo = credentials::command("cargo");
    cargo
        .args(["run", "--quiet", "--manifest-path"])
        .arg(runner.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(runner.join("target"));
    cargo.args(["--target", env!("HERMET_HOST_TARGET"), "--"]);
    cargo.env_remove(hermet_build::CHECK_PREVIEW_ENV);
    match ask {
        Ask::Mode(mode) => cargo.arg(mode),
        Ask::Modes => cargo.arg("--modes"),
        Ask::All => cargo.arg("--all"),
        Ask::AllAndPreview => cargo.arg("--all").env(hermet_build::CHECK_PREVIEW_ENV, "1"),
        Ask::Preview => cargo.arg("--preview"),
    };
    // stderr goes to the user as it is: when cloudflare.rs does not compile, that is where the compiler points at the line
    let output = cargo
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| hermet_build::cargo_start_problem(&format!("evaluate {CONFIG_RS}"), &e))?;
    let stdout = String::from_utf8(output.stdout)
        .map_err(|_| format!("the evaluation of {CONFIG_RS} printed text that is not UTF-8"))?;
    match output.status.code() {
        Some(0) => Ok(Output { ok: true, stdout }),
        // 1 is the runner's "there is a problem", and it always says which: without a line, this is not its answer
        Some(1) if !stdout.trim().is_empty() => Ok(Output { ok: false, stdout }),
        // Anything else is not the runner's answer: cargo could not build it (the compiler's message is above), or it was killed
        _ => Err(format!("{CONFIG_RS} could not be evaluated: the program around it did not build or did not finish ({})", output.status)),
    }
}

/// The folder of the `hermet-config` the site's build script is built with.
#[cfg(test)]
fn hermet_config_dir(site: &Path) -> Result<PathBuf, String> {
    site_crates(site).map(|c| c.config_dir).map_err(|(_, e)| e)
}

/// Show Cargo's progress even while it waits for a lock or a download. Drain stdout concurrently
/// so a large dependency graph cannot fill the other pipe and block Cargo.
fn metadata_output(cargo: &mut std::process::Command) -> std::io::Result<std::process::Output> {
    let mut child = cargo
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stderr = child.stderr.take().expect("piped stderr");
    let messages = std::thread::spawn(move || -> std::io::Result<Vec<u8>> {
        let mut copy = Vec::new();
        let mut buf = [0; 8192];
        loop {
            match stderr.read(&mut buf) {
                Ok(0) => return Ok(copy),
                Ok(n) => {
                    let _ = std::io::stderr().write_all(&buf[..n]);
                    copy.extend_from_slice(&buf[..n]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
    });
    let mut output = child.wait_with_output()?;
    output.stderr = messages
        .join()
        .map_err(|_| std::io::Error::other("Cargo stderr reader stopped"))??;
    Ok(output)
}

/// The answers of [`site_crates`] so far in this process, by site folder.
static RESOLVED: Mutex<BTreeMap<PathBuf, (SiteCrates, Resolution)>> = Mutex::new(BTreeMap::new());

/// The files Cargo resolves a site's dependencies from, as they were when it did: each path, with its contents (`None`:
/// there is no such file, which also decides the answer. A `Cargo.toml` created in a folder above can make the site a
/// member of its workspace).
///
/// - the site's `Cargo.toml`, the `Cargo.toml` of every package that comes from a path (only those can change in place: one
///   from git or a registry is named in `Cargo.lock` by its commit or its checksum), and each one in a folder above those;
/// - the workspace's `Cargo.lock`;
/// - Cargo's configuration and the toolchain file, in the site folder, above it, and in Cargo's home.
///
/// The environment is not in the list: it is the same for as long as this process runs.
#[derive(Debug, PartialEq, Eq)]
struct Resolution(Vec<(PathBuf, Option<Vec<u8>>)>);

impl Resolution {
    /// `None` when the answer is not to be kept:
    ///
    /// - one of the files was written after the resolution began or just before it, so that Cargo may have read an earlier
    ///   text than the one here (the next build is the one that keeps it);
    /// - something else than these files takes part: a workspace whose members are given as a pattern (a new folder is a new
    ///   member), replaced packages (`[patch]`, `[replace]`, `paths`), or a configuration that includes other files.
    fn read(site: &Path, metadata: &Json, began: SystemTime) -> Option<Resolution> {
        let site = &hermet_build::cargo_folder(site);
        let root = PathBuf::from(metadata.get("workspace_root")?.str()?);
        let mut manifests = vec![site.join("Cargo.toml"), root.join("Cargo.toml")];
        for package in metadata.get("packages")?.list() {
            if package.get("source").and_then(Json::str).is_none() {
                manifests.push(PathBuf::from(package.get("manifest_path")?.str()?));
            }
        }
        let mut paths: Vec<PathBuf> = manifests
            .iter()
            .filter_map(|m| m.parent())
            .flat_map(|dir| dir.ancestors().map(|d| d.join("Cargo.toml")))
            .collect();
        paths.push(root.join("Cargo.lock"));
        let mut configs: Vec<PathBuf> = site
            .ancestors()
            .map(|d| d.join(".cargo"))
            .chain(hermet_build::cargo_home(site))
            .flat_map(|d| [d.join("config.toml"), d.join("config")])
            .collect();
        configs.sort();
        configs.dedup();
        for dir in site.ancestors() {
            paths.extend([dir.join("rust-toolchain.toml"), dir.join("rust-toolchain")]);
        }
        paths.extend(configs.iter().cloned());
        paths.sort();
        paths.dedup();

        let mut files = Vec::new();
        for path in paths {
            let text = match fs::read(&path) {
                Ok(text) => Some(text),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                // Cannot be read, so it cannot be compared either
                Err(_) => return None,
            };
            if text.is_some() {
                let written = fs::metadata(&path).and_then(|m| m.modified()).ok()?;
                // Two seconds: the coarsest step in which a file system writes the time down
                if written + Duration::from_secs(2) > began {
                    return None;
                }
            }
            files.push((path, text));
        }
        let table = |path: &Path| -> Option<hermet_build::toml::Table> {
            match files.iter().find(|(p, _)| p == path)? {
                (_, Some(text)) => std::str::from_utf8(text).ok()?.parse().ok(),
                (_, None) => Some(hermet_build::toml::Table::new()),
            }
        };
        let workspace = table(&root.join("Cargo.toml"))?;
        let pattern = workspace
            .get("workspace")
            .and_then(|w| w.get("members"))
            .and_then(|m| m.as_array())
            .is_some_and(|members| {
                members
                    .iter()
                    .any(|m| m.as_str().is_none_or(|m| m.contains(['*', '?', '['])))
            });
        if pattern
            || ["patch", "replace"]
                .iter()
                .any(|k| workspace.contains_key(*k))
        {
            return None;
        }
        for config in &configs {
            let config = table(config)?;
            if ["patch", "paths", "include"]
                .iter()
                .any(|k| config.contains_key(*k))
            {
                return None;
            }
        }
        Some(Resolution(files))
    }

    /// Whether every one of the files is as it was.
    fn holds(&self) -> bool {
        self.0.iter().all(|(path, text)| match fs::read(path) {
            Ok(now) => text.as_ref() == Some(&now),
            Err(e) => e.kind() == std::io::ErrorKind::NotFound && text.is_none(),
        })
    }
}

/// [`resolve_site_crates`], or what it answered before in this process when the files it depends on are unchanged
/// ([`Resolution`]). An error is not kept.
fn site_crates(site: &Path) -> Result<SiteCrates, (Option<SiteCrates>, String)> {
    if let Some((crates, resolution)) = RESOLVED.lock().expect("not poisoned").get(site) {
        // Without the folder (Cargo's copy of a git dependency can be removed), Cargo has to fetch it again
        if crates.config_dir.is_dir() && resolution.holds() {
            return Ok(crates.clone());
        }
    }
    let began = SystemTime::now();
    let (crates, metadata) = resolve_site_crates(site)?;
    let mut resolved = RESOLVED.lock().expect("not poisoned");
    match Resolution::read(site, &metadata, began) {
        Some(resolution) => resolved.insert(site.to_path_buf(), (crates.clone(), resolution)),
        None => resolved.remove(site),
    };
    Ok(crates)
}

/// What the site's build script is built with ([`SiteCrates`]), and the output of `cargo metadata` that says it. When `hermet-config` cannot be told (the error), the
/// `hermet-build` found is still returned with it, if `cargo metadata` could be read.
fn resolve_site_crates(site: &Path) -> Result<(SiteCrates, Json), (Option<SiteCrates>, String)> {
    let output = metadata_output(
        credentials::command("cargo")
            // --filter-platform: only the dependencies that are active for this machine. A build script (and what it links) is
            // built for the machine doing the build, so a dependency under [target.'cfg(windows)'.build-dependencies] counts
            // only on Windows. Cargo evaluates the cfg expressions; without the filter every target's dependencies are listed
            .args([
                "metadata",
                "--format-version",
                "1",
                "--filter-platform",
                env!("HERMET_HOST_TARGET"),
            ])
            .current_dir(site)
            .stdin(Stdio::null()),
    )
    .map_err(|e| {
        (
            None,
            hermet_build::cargo_start_problem("read the site's dependencies (cargo metadata)", &e),
        )
    })?;
    if !output.status.success() {
        let mut reason = format!(
            "cargo metadata failed in {} ({})",
            site.display(),
            output.status
        );
        if let Some((name, version)) = locked_conflict(&String::from_utf8_lossy(&output.stderr)) {
            reason.push_str(&format!(". Cargo.lock holds {name} at {version}. In the site folder, try: cargo update -p {name}@{version}"));
        }
        return Err((None, reason));
    }
    let text = String::from_utf8(output.stdout).map_err(|_| {
        (
            None,
            "cargo metadata printed text that is not UTF-8".to_string(),
        )
    })?;
    let metadata =
        Json::parse(&text).ok_or((None, "cannot read the output of cargo metadata".to_string()))?;
    let manifest = site.join("Cargo.toml");
    let hermet_build = hermet_build_of(&metadata, &manifest);
    let lock = lock_from(
        site,
        metadata
            .get("workspace_root")
            .and_then(Json::str)
            .unwrap_or_default(),
    );
    match hermet_config_of(&metadata, &manifest) {
        Ok(config_dir) => Ok((
            SiteCrates {
                config_dir,
                hermet_build,
                lock,
            },
            metadata,
        )),
        Err(e) => Err((
            Some(SiteCrates {
                config_dir: PathBuf::new(),
                hermet_build,
                lock,
            }),
            e,
        )),
    }
}

/// Cargo has no structured diagnostic for this resolver error. Only suggest a targeted update when the
/// previously selected version of the same crate is locked. An incompatible requirement alone is different.
fn locked_conflict(stderr: &str) -> Option<(&str, &str)> {
    let mut lines = stderr.lines().map(str::trim);
    // With CARGO_TERM_COLOR=always the word "error" carries ANSI color codes.
    let (_, crate_message) =
        lines.find_map(|line| line.split_once(": failed to select a version for `"))?;
    let name = crate_message.split_once('`')?.0;
    // This name will appear in a command someone may copy.
    if name.starts_with('-')
        || name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    let selected = lines.find_map(|line| line.strip_prefix("previously selected package `"))?;
    let version = selected
        .strip_prefix(name)?
        .strip_prefix(" v")?
        .split(['`', ' '])
        .next()?;
    if !version.starts_with(|c: char| c.is_ascii_digit())
        || !version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
    {
        return None;
    }
    let via = lines
        .next()?
        .strip_prefix("... which satisfies dependency `")?;
    let (requirement, rest) = via
        .strip_prefix(name)?
        .strip_prefix(" = \"")?
        .split_once("\"` ")?;
    // Updating the lockfile cannot change an exact requirement in Cargo.toml.
    if requirement
        .split(',')
        .any(|part| part.trim().starts_with('='))
    {
        return None;
    }
    rest.starts_with(&format!("(locked to {version})"))
        .then_some((name, version))
}

/// `Cargo.lock` of the workspace root Cargo named, as a path relative to the site folder: `Cargo.lock` when the site is the
/// root, `../Cargo.lock` one folder below it, and so on. The bare name when the root is not above the site.
fn lock_from(site: &Path, workspace_root: &str) -> String {
    let root = crate::canonical(Path::new(workspace_root))
        .unwrap_or_else(|_| PathBuf::from(workspace_root));
    let up = site
        .strip_prefix(&root)
        .map(|below| below.components().count())
        .unwrap_or(0);
    format!("{}Cargo.lock", "../".repeat(up))
}

/// The packages the build script of the package at `site_manifest` links: reached from it through a build dependency, then
/// through ordinary dependencies. `Err` when `cargo metadata` does not list that package.
fn build_script_packages<'a>(
    metadata: &'a Json,
    site_manifest: &Path,
) -> Result<Vec<&'a Json>, String> {
    let packages = metadata.get("packages").map(Json::list).unwrap_or_default();
    let field = |p: &Json, key: &str| {
        p.get(key)
            .and_then(Json::str)
            .unwrap_or_default()
            .to_string()
    };
    let Some(site_id) = packages
        .iter()
        .find(|p| Path::new(&field(p, "manifest_path")) == site_manifest)
        .map(|p| field(p, "id"))
    else {
        return Err(format!(
            "cargo metadata does not list the package of {}",
            site_manifest.display()
        ));
    };
    let nodes = metadata
        .get("resolve")
        .and_then(|r| r.get("nodes"))
        .map(Json::list)
        .unwrap_or_default();
    // The dependencies of one package: (package id, whether the edge is a build dependency, whether it is an ordinary one)
    let deps_of = |id: &str| -> Vec<(String, bool, bool)> {
        let Some(node) = nodes
            .iter()
            .find(|n| n.get("id").and_then(Json::str) == Some(id))
        else {
            return Vec::new();
        };
        node.get("deps")
            .map(Json::list)
            .unwrap_or_default()
            .iter()
            .map(|d| {
                let kinds: Vec<Option<&str>> = d
                    .get("dep_kinds")
                    .map(Json::list)
                    .unwrap_or_default()
                    .iter()
                    .map(|k| k.get("kind").and_then(Json::str))
                    .collect();
                (
                    field(d, "pkg"),
                    kinds.contains(&Some("build")),
                    kinds.contains(&None),
                )
            })
            .collect()
    };
    // From the site: build dependencies first, then whatever those depend on ordinarily (a build script links those, not their
    // dev or build dependencies)
    let mut queue: Vec<String> = deps_of(&site_id)
        .into_iter()
        .filter(|(_, build, _)| *build)
        .map(|(id, _, _)| id)
        .collect();
    let mut seen: Vec<String> = Vec::new();
    while let Some(id) = queue.pop() {
        if seen.contains(&id) {
            continue;
        }
        queue.extend(
            deps_of(&id)
                .into_iter()
                .filter(|(_, _, normal)| *normal)
                .map(|(id, _, _)| id),
        );
        seen.push(id);
    }
    Ok(packages
        .into_iter()
        .filter(|p| seen.contains(&field(p, "id")))
        .collect())
}

/// Picks `hermet-config` out of `cargo metadata`'s output for the package whose manifest is `site_manifest`:
/// the one reached from that package through a build dependency (directly, or through `hermet-build`), then through
/// ordinary dependencies. That is the copy the site's build script links, which Cargo resolves to exactly one.
///
/// `metadata` must be filtered to this machine's platform (see [`hermet_config_dir`]), so a dependency that is declared
/// for another target is not in the graph.
///
/// Searching all packages by name would be wrong in a workspace: another member may use another `hermet-config`
/// (two found, though this site's is unambiguous), or be the only one that has it (found, though this site has none).
fn hermet_config_of(metadata: &Json, site_manifest: &Path) -> Result<PathBuf, String> {
    let field = |p: &Json, key: &str| {
        p.get(key)
            .and_then(Json::str)
            .unwrap_or_default()
            .to_string()
    };
    let found: Vec<String> = build_script_packages(metadata, site_manifest)?
        .into_iter()
        .filter(|p| field(p, "name") == "hermet-config")
        .map(|p| field(p, "manifest_path"))
        .collect();
    match found.as_slice() {
        [one] => Path::new(one).parent().map(Path::to_path_buf).ok_or_else(|| format!("unexpected manifest path {one}")),
        [] => Err(format!(
            "the site's build does not depend on hermet-config. {CONFIG_RS} is taken in by build.rs, so the site needs hermet-build (or hermet-config) in [build-dependencies] in Cargo.toml"
        )),
        many => Err(format!("the site's build depends on more than one hermet-config ({}). Use one source for the Hermet crates", many.join(", "))),
    }
}

/// The `hermet-build` packages the site's build script links, as Cargo resolved them (the same graph as
/// [`hermet_config_of`], so another workspace member's copy does not count). Empty when there is none or the site's
/// package is not listed.
fn hermet_build_of(metadata: &Json, site_manifest: &Path) -> Vec<HermetBuild> {
    let field = |p: &Json, key: &str| p.get(key).and_then(Json::str).map(str::to_string);
    build_script_packages(metadata, site_manifest)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| field(p, "name").as_deref() == Some("hermet-build"))
        .map(|p| HermetBuild {
            version: field(p, "version").unwrap_or_default(),
            source: field(p, "source"),
        })
        .collect()
}

fn runner_manifest(config_crate: &Path) -> String {
    format!(
        "# Written by hermet. The program that evaluates the site's {CONFIG_RS}\n[package]\nname = \"config-runner\"\nversion = \"0.0.0\"\nedition = \"2021\"\npublish = false\n\n[dependencies]\nhermet-config = {{ path = {} }}\n\n# Its own workspace (it sits under the site but is not part of it), and no debug info: it only needs to build fast\n[workspace]\n[profile.dev]\ndebug = false\n",
        toml_string(&config_crate.to_string_lossy())
    )
}

fn runner_main(config: &Path) -> String {
    // {:?} writes the path as a Rust string literal (quotes and backslashes escaped)
    format!("// Written by hermet\n#[path = {:?}]\nmod site;\nfn main() -> std::process::ExitCode {{\n    hermet_config::run_cli(&site::site())\n}}\n", config.to_string_lossy())
}

/// A TOML basic string.
fn toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\u{:04X}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Writes a generated file only when its content differs, so an unchanged run does not touch it (cargo would rebuild).
fn write_if_changed(path: &Path, content: &str) -> Result<(), String> {
    if fs::read_to_string(path).ok().as_deref() == Some(content) {
        return Ok(());
    }
    fs::write(path, content).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_locked_version_of_the_conflicting_crate_gets_an_update_hint() {
        let error = "error: failed to select a version for `serde_json`.\n  previously selected package `serde_json v1.0.140`\n    ... which satisfies dependency `serde_json = \"^1\"` (locked to 1.0.140) of package `site v0.1.0`";
        assert_eq!(locked_conflict(error), Some(("serde_json", "1.0.140")));
        assert_eq!(
            locked_conflict(&error.replace("error:", "\x1b[91merror\x1b[0m:")),
            Some(("serde_json", "1.0.140"))
        );
        assert_eq!(
            locked_conflict(&error.replace("serde_json", "some-crate")),
            Some(("some-crate", "1.0.140"))
        );
        assert_eq!(
            locked_conflict(&error.replace(" (locked to 1.0.140)", "")),
            None
        );
        assert_eq!(
            locked_conflict(&error.replace("locked to 1.0.140", "locked to 1.0.142")),
            None
        );
        assert_eq!(
            locked_conflict(&error.replacen("serde_json", "different", 1)),
            None
        );
        assert_eq!(locked_conflict(&error.replace("serde_json", "--all")), None);
        assert_eq!(locked_conflict(&error.replace("serde_json", "a;b")), None);
        assert_eq!(locked_conflict(&error.replace("^1", "=1.0.140")), None);
        assert_eq!(
            locked_conflict(&error.replace("1.0.140", "1.0.140;x")),
            None
        );
        assert_eq!(locked_conflict("error: failed to download a package"), None);
    }

    /// Held by every test that changes this process's environment, so they do not see each other's variables
    /// (cargo test runs tests of one binary in parallel, and the environment is shared).
    static ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());
    fn env_lock() -> std::sync::MutexGuard<'static, ()> {
        ENV.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A site with only what the runner needs: a package that depends on hermet-config (as a real site's build.rs does),
    /// and cloudflare.rs. The folder name has a space and a quote on purpose.
    fn site(name: &str, cloudflare_rs: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("hermet runner '{name}' {}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        let config_crate = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("hermet-config");
        fs::write(
            root.join("Cargo.toml"),
            format!("[package]\nname = \"runner-test-site\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[build-dependencies]\nhermet-config = {{ path = {} }}\n\n[workspace]\n", toml_string(&config_crate.to_string_lossy())),
        )
        .unwrap();
        fs::write(root.join("src/lib.rs"), "").unwrap();
        fs::write(root.join(CONFIG_RS), cloudflare_rs).unwrap();
        root
    }

    const TWO_MODES: &str = r#"use hermet_config::*;
pub fn site() -> Site { Site::new(default).mode("dev", dev) }
fn base() -> Config { Config::new() }
fn default(_: &Ctx) -> Result<Config, ConfigError> { Ok(base().worker(Worker::new("runner-site").compatibility_date("2026-11-13"))) }
fn dev(ctx: &Ctx) -> Result<Config, ConfigError> { Ok(base().worker(Worker::new(format!("runner-site-{}", ctx.require_env("HERMET_RUNNER_TEST_WHO")?)).compatibility_date("2026-11-13"))) }
"#;

    #[test]
    fn evaluates_modes_and_reports_problems_as_the_runner_prints_them() {
        let root = site("modes", TWO_MODES);
        // Expects dev's variable to be unset, so it must not overlap the test that sets it
        let _env = env_lock();
        // The names: no function is called, so dev's variable is not needed
        assert_eq!(
            run(&root, Ask::Modes).unwrap(),
            Output {
                ok: true,
                stdout: "{\"result\":\"modes\",\"modes\":[\"default\",\"dev\"]}\n".into()
            }
        );
        let default = run(&root, Ask::Mode("default")).unwrap();
        assert!(
            default.ok
                && default.stdout.starts_with(
                    r#"{"result":"ok","mode":"default","wrangler":{"name":"runner-site","#
                ),
            "{default:?}"
        );
        // An unregistered mode, and a mode whose variable is not set: the runner's own records, and ok = false
        assert_eq!(
            run(&root, Ask::Mode("staging")).unwrap(),
            Output { ok: false, stdout: "{\"result\":\"error\",\"mode\":\"staging\",\"code\":\"config.mode_unknown\",\"message\":\"there is no mode \\\"staging\\\" (modes: default, dev)\"}\n".into() }
        );
        assert_eq!(
            run(&root, Ask::Mode("dev")).unwrap(),
            Output { ok: false, stdout: "{\"result\":\"error\",\"mode\":\"dev\",\"code\":\"config.env_missing\",\"message\":\"the environment variable HERMET_RUNNER_TEST_WHO is not set\"}\n".into() }
        );
        // Every mode: dev is skipped (only a variable is missing), which is not a failure
        let all = run(&root, Ask::All).unwrap();
        assert!(all.ok, "{all:?}");
        assert!(
            all.stdout.contains(r#"{"result":"ok","mode":"default","#)
                && all
                    .stdout
                    .contains(r#"{"result":"skipped","mode":"dev","code":"config.env_missing","#),
            "{all:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Values are evaluated on every command, and an edit is picked up: to cloudflare.rs, and to a file it pulls in.
    /// The only test that sets HERMET_RUNNER_TEST_WHO (tests share the process environment).
    #[test]
    fn every_run_sees_the_current_environment_and_sources() {
        let root = site(
            "fresh",
            &TWO_MODES
                .replace(
                    "use hermet_config::*;",
                    "use hermet_config::*;\nmod shared;",
                )
                .replace("Worker::new(\"runner-site\")", "Worker::new(shared::NAME)"),
        );
        fs::write(
            root.join("shared.rs"),
            "pub const NAME: &str = \"from-shared-one\";\n",
        )
        .unwrap();
        let name = |ask| {
            let out = run(&root, ask).unwrap();
            assert!(out.ok, "{out:?}");
            Json::parse(&out.stdout)
                .unwrap()
                .get("wrangler")
                .unwrap()
                .get("name")
                .unwrap()
                .str()
                .unwrap()
                .to_string()
        };
        let _env = env_lock();
        // Only the environment changes between these two
        std::env::set_var("HERMET_RUNNER_TEST_WHO", "alice");
        assert_eq!(name(Ask::Mode("dev")), "runner-site-alice");
        std::env::set_var("HERMET_RUNNER_TEST_WHO", "bob");
        assert_eq!(name(Ask::Mode("dev")), "runner-site-bob");
        std::env::remove_var("HERMET_RUNNER_TEST_WHO");
        // Only a file cloudflare.rs pulls in changes
        assert_eq!(name(Ask::Mode("default")), "from-shared-one");
        fs::write(
            root.join("shared.rs"),
            "pub const NAME: &str = \"from-shared-two\";\n",
        )
        .unwrap();
        assert_eq!(name(Ask::Mode("default")), "from-shared-two");
        let _ = fs::remove_dir_all(&root);
    }

    /// The runner is built for this machine and runs what cargo built, whatever the environment says about targets.
    #[test]
    fn target_settings_of_the_environment_do_not_reach_the_runner() {
        let root = site("targets", TWO_MODES);
        let _env = env_lock();
        // What a Worker site's renderer often has, and a shared target directory. Set for this process: the runner's cargo inherits them
        std::env::set_var("CARGO_BUILD_TARGET", "wasm32-unknown-unknown");
        std::env::set_var("CARGO_TARGET_DIR", root.join("elsewhere"));
        let out = run(&root, Ask::Mode("default"));
        std::env::remove_var("CARGO_BUILD_TARGET");
        std::env::remove_var("CARGO_TARGET_DIR");
        let out = out.unwrap();
        assert!(
            out.ok && out.stdout.contains(r#""name":"runner-site""#),
            "{out:?}"
        );
        // Built under the site, not in the shared directory
        assert!(root.join(".hermet/config-runner/target").is_dir());
        assert!(!root.join("elsewhere").exists());
        let _ = fs::remove_dir_all(&root);
    }

    /// cloudflare.rs is the site's code: it is evaluated without the Cloudflare credentials of the CLI's environment.
    #[test]
    fn the_configuration_cannot_read_cloudflare_credentials() {
        let reads_token = r#"use hermet_config::*;
pub fn site() -> Site { Site::new(default) }
fn default(ctx: &Ctx) -> Result<Config, ConfigError> {
    // Through ctx, and directly
    let direct = std::env::var("CLOUDFLARE_API_TOKEN").is_ok() || std::env::var("CF_API_TOKEN").is_ok();
    let through_ctx = ctx.require_env("CLOUDFLARE_API_TOKEN").is_ok();
    Ok(Config::new().worker(Worker::new(format!("seen-{direct}-{through_ctx}")).compatibility_date("2026-11-13")))
}
"#;
        let root = site("credentials", reads_token);
        let _env = env_lock();
        std::env::set_var("CLOUDFLARE_API_TOKEN", "planted-for-the-runner-test");
        std::env::set_var("CF_API_TOKEN", "planted-for-the-runner-test");
        let out = run(&root, Ask::Mode("default"));
        std::env::remove_var("CLOUDFLARE_API_TOKEN");
        std::env::remove_var("CF_API_TOKEN");
        let out = out.unwrap();
        assert!(
            out.stdout.contains(r#""name":"seen-false-false""#),
            "{out:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn what_cannot_be_run_says_what_to_do() {
        // No cloudflare.rs
        let root = site("missing", TWO_MODES);
        fs::remove_file(root.join(CONFIG_RS)).unwrap();
        assert!(run(&root, Ask::Modes)
            .unwrap_err()
            .ends_with("has no cloudflare.rs (the site's Cloudflare configuration)"));
        // The site does not depend on hermet-config
        fs::write(root.join(CONFIG_RS), TWO_MODES).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"runner-test-site\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n").unwrap();
        assert!(run(&root, Ask::Modes)
            .unwrap_err()
            .starts_with("the site's build does not depend on hermet-config."));
        let _ = fs::remove_dir_all(&root);
        // cloudflare.rs does not compile: not the runner's answer
        let root = site(
            "broken",
            "use hermet_config::*;\npub fn site() -> Site { Site::new(nothing_by_this_name) }\n",
        );
        let e = run(&root, Ask::Modes).unwrap_err();
        assert!(e.starts_with("cloudflare.rs could not be evaluated: the program around it did not build or did not finish"), "{e}");
        let _ = fs::remove_dir_all(&root);
    }

    /// Two sites in one workspace, each building with its own hermet-config, and a third member without one:
    /// each runner uses its own site's copy, and the member without one is told so (it does not borrow a neighbour's).
    #[test]
    fn a_workspace_member_gets_its_own_hermet_config() {
        let root =
            std::env::temp_dir().join(format!("hermet runner workspace {}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let original = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("hermet-config");
        // A second copy of hermet-config that is visibly different: another version, and it writes another `main`
        let other = root.join("other-hermet-config");
        fs::create_dir_all(other.join("src")).unwrap();
        fs::write(
            other.join("Cargo.toml"),
            fs::read_to_string(original.join("Cargo.toml"))
                .unwrap()
                .replace(
                    concat!("version = \"", env!("CARGO_PKG_VERSION"), "\""),
                    "version = \"9.9.9\"",
                ),
        )
        .unwrap();
        let lib = fs::read_to_string(original.join("src/lib.rs")).unwrap();
        assert!(lib.contains("text(\"build/index.js\")"));
        fs::write(
            other.join("src/lib.rs"),
            lib.replace(
                "text(\"build/index.js\")",
                "text(\"build/from-the-other-copy.js\")",
            ),
        )
        .unwrap();

        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"a\", \"b\", \"none\"]\nresolver = \"2\"\n",
        )
        .unwrap();
        let member = |name: &str, dependency: Option<&Path>| {
            let dir = root.join(name);
            fs::create_dir_all(dir.join("src")).unwrap();
            let build = dependency
                .map(|d| {
                    format!(
                        "\n[build-dependencies]\nhermet-config = {{ path = {} }}\n",
                        toml_string(&d.to_string_lossy())
                    )
                })
                .unwrap_or_default();
            fs::write(dir.join("Cargo.toml"), format!("[package]\nname = \"site-{name}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n{build}")).unwrap();
            fs::write(dir.join("src/lib.rs"), "").unwrap();
            fs::write(dir.join(CONFIG_RS), TWO_MODES).unwrap();
            dir
        };
        let (a, b, none) = (
            member("a", Some(&original)),
            member("b", Some(&other)),
            member("none", None),
        );
        let main_of = |site: &Path| {
            let out = run(site, Ask::Mode("default")).unwrap();
            Json::parse(&out.stdout)
                .unwrap()
                .get("wrangler")
                .unwrap()
                .get("main")
                .unwrap()
                .str()
                .unwrap()
                .to_string()
        };
        assert_eq!(main_of(&a), "build/index.js");
        assert_eq!(main_of(&b), "build/from-the-other-copy.js");
        // Two hermet-config packages are in the workspace, and neither is this member's
        assert!(run(&none, Ask::Modes)
            .unwrap_err()
            .starts_with("the site's build does not depend on hermet-config."));
        let _ = fs::remove_dir_all(&root);
    }

    /// The hermet-build of a site is the one Cargo resolves for that site (2026-11-30, from review of the first version, which
    /// read Cargo.lock by hand): in a workspace whose lock file holds two, each member gets its own; a path dependency has no
    /// source; the lock file is the workspace's, relative to the member, whatever lies in the member's folder; and a
    /// manifest brought back in step is seen at once, though the lock file on disk still held the other version.
    #[test]
    fn a_site_gets_the_hermet_build_cargo_resolves_for_it() {
        let root = std::env::temp_dir().join(format!("hermet-site-crates-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        // A hermet-build of another version in a git repository on this machine (Cargo gives it a source, as for a tag)
        let other = root.join("other");
        fs::create_dir_all(other.join("src")).unwrap();
        fs::write(
            other.join("Cargo.toml"),
            "[package]\nname = \"hermet-build\"\nversion = \"9.9.9\"\nedition = \"2021\"\n",
        )
        .unwrap();
        fs::write(other.join("src/lib.rs"), "").unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args([
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@example.invalid",
                    "-c",
                    "init.defaultBranch=main",
                ])
                .args(args)
                .current_dir(&other)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "--quiet"]);
        git(&["add", "."]);
        git(&["commit", "--quiet", "-m", "hermet-build 9.9.9"]);
        let from_git = format!(
            "{{ git = {} }}",
            toml_string(&format!(
                "file://{}",
                other.to_string_lossy().replace('\\', "/")
            ))
        );
        let from_path = format!(
            "{{ path = {} }}",
            toml_string(&crates.join("hermet-build").to_string_lossy())
        );

        let work = root.join("work");
        fs::create_dir_all(&work).unwrap();
        fs::write(
            work.join("Cargo.toml"),
            "[workspace]\nmembers = [\"a\", \"b\"]\nresolver = \"2\"\n",
        )
        .unwrap();
        let member = |name: &str, hermet_build: &str| {
            let dir = work.join(name);
            fs::create_dir_all(dir.join("src")).unwrap();
            let config = toml_string(&crates.join("hermet-config").to_string_lossy());
            fs::write(dir.join("Cargo.toml"), format!("[package]\nname = \"site-{name}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[build-dependencies]\nhermet-build = {hermet_build}\nhermet-config = {{ path = {config} }}\n")).unwrap();
            fs::write(dir.join("src/lib.rs"), "").unwrap();
            crate::canonical(&dir).unwrap()
        };
        let (a, b) = (member("a", &from_git), member("b", &from_path));
        // A leftover lock file in a member's folder: Cargo uses the workspace's, so this one is not read
        fs::write(a.join("Cargo.lock"), "version = 4\n\n[[package]]\nname = \"hermet-build\"\nversion = \"1.2.3\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n").unwrap();

        let of_a = site_crates(&a).unwrap();
        assert_eq!(of_a.lock, "../Cargo.lock");
        assert_eq!(of_a.hermet_build.len(), 1, "{of_a:?}");
        assert_eq!(of_a.hermet_build[0].version, "9.9.9");
        assert!(
            of_a.hermet_build[0]
                .source
                .as_deref()
                .is_some_and(|s| s.starts_with("git+file://")),
            "{of_a:?}"
        );
        // The other member, in the same lock file: its own copy, a path, so no source
        let of_b = site_crates(&b).unwrap();
        assert_eq!(
            of_b.hermet_build,
            [HermetBuild {
                version: env!("CARGO_PKG_VERSION").to_string(),
                source: None
            }]
        );
        assert_eq!(of_b.config_dir, of_a.config_dir);
        let lock = fs::read_to_string(work.join("Cargo.lock")).unwrap();
        assert!(
            lock.contains("version = \"9.9.9\"")
                && lock.matches("name = \"hermet-build\"").count() == 2,
            "both are in the workspace's lock file: {lock}"
        );

        // The manifest of a is brought in step: the same call sees it, with the old version still in the lock file when it started
        fs::write(
            a.join("Cargo.toml"),
            fs::read_to_string(a.join("Cargo.toml"))
                .unwrap()
                .replace(&from_git, &from_path),
        )
        .unwrap();
        assert!(fs::read_to_string(work.join("Cargo.lock"))
            .unwrap()
            .contains("version = \"9.9.9\""));
        assert_eq!(site_crates(&a).unwrap().hermet_build, of_b.hermet_build);
        assert!(!fs::read_to_string(work.join("Cargo.lock"))
            .unwrap()
            .contains("version = \"9.9.9\""));

        // A site that is its own workspace root (only [workspace.dependencies], no bare [workspace] line) under a folder with
        // another project's lock file: Cargo names the site's own folder
        let alone = work.join("alone");
        fs::create_dir_all(alone.join("src")).unwrap();
        fs::write(
            alone.join("Cargo.toml"),
            fs::read_to_string(b.join("Cargo.toml"))
                .unwrap()
                .replace("site-b", "site-alone")
                + "\n[workspace.dependencies]\n",
        )
        .unwrap();
        fs::write(alone.join("src/lib.rs"), "").unwrap();
        let of_alone = site_crates(&crate::canonical(&alone).unwrap()).unwrap();
        assert_eq!(
            (of_alone.lock.as_str(), of_alone.hermet_build.as_slice()),
            ("Cargo.lock", of_b.hermet_build.as_slice())
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// What Cargo resolved is kept while the files it was resolved from are unchanged, and not when one of them changes,
    /// appears or goes, or when something else than these files takes part.
    #[test]
    fn a_resolution_holds_until_one_of_its_files_changes() {
        let root = crate::canonical(&std::env::temp_dir())
            .unwrap()
            .join(format!("hermet-resolution-{}", std::process::id()));
        let site = root.join("work").join("site");
        let dep = root.join("dep");
        fs::create_dir_all(&site).unwrap();
        fs::create_dir_all(&dep).unwrap();
        let old = SystemTime::now() - Duration::from_secs(60);
        let put = |path: &Path, text: &str| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
            let file = fs::File::options().write(true).open(path).unwrap();
            file.set_modified(old).unwrap();
        };
        let (manifest, lock) = (site.join("Cargo.toml"), site.join("Cargo.lock"));
        put(&manifest, "[package]\nname = \"site\"\n");
        put(&lock, "version = 4\n");
        put(&dep.join("Cargo.toml"), "[package]\nname = \"dep\"\n");
        let text = |p: &Path| toml_string(&p.to_string_lossy());
        let metadata = Json::parse(&format!(
            r#"{{"workspace_root": {}, "packages": [{{"source": null, "manifest_path": {}}}, {{"source": "git+https://example.com/x#1", "manifest_path": "/nowhere/Cargo.toml"}}]}}"#,
            text(&site),
            text(&dep.join("Cargo.toml")),
        ))
        .unwrap();
        let read = || Resolution::read(&site, &metadata, SystemTime::now());

        let kept = read().unwrap();
        assert!(kept.holds());
        // Written again with the same text: nothing to resolve
        fs::write(&manifest, fs::read(&manifest).unwrap()).unwrap();
        assert!(kept.holds());
        // but not kept when it was written just now: Cargo may have read the text before
        assert_eq!(read(), None);

        // Changed
        for path in [&manifest, &lock, &dep.join("Cargo.toml")] {
            let before = fs::read_to_string(path).unwrap();
            put(path, &format!("{before}# changed\n"));
            assert!(!kept.holds(), "{}", path.display());
            put(path, &before);
            assert!(kept.holds());
        }
        // Gone
        fs::remove_file(&lock).unwrap();
        assert!(!kept.holds());
        put(&lock, "version = 4\n");
        // Appeared: a workspace above the site or above the dependency, a configuration, a toolchain
        for path in [
            root.join("work/Cargo.toml"),
            root.join("Cargo.toml"),
            site.join(".cargo/config.toml"),
            root.join(".cargo/config"),
            site.join("rust-toolchain.toml"),
            root.join("rust-toolchain"),
        ] {
            put(&path, "");
            assert!(!kept.holds(), "{}", path.display());
            fs::remove_file(&path).unwrap();
            assert!(kept.holds());
        }

        // Not kept at all
        for (path, text) in [
            (&manifest, "[workspace]\nmembers = [\"crates/*\"]\n"),
            (&manifest, "[patch.crates-io]\nx = { path = \"../x\" }\n"),
            (&manifest, "[replace]\n"),
            (&manifest, "not TOML"),
            (&site.join(".cargo/config.toml"), "paths = [\"../x\"]\n"),
            (
                &root.join(".cargo/config.toml"),
                "include = \"other.toml\"\n",
            ),
            (&root.join("work/.cargo/config.toml"), "[patch.crates-io]\n"),
        ] {
            let before = fs::read_to_string(path).ok();
            put(path, text);
            assert_eq!(read(), None, "{}: {text}", path.display());
            match before {
                Some(before) => put(path, &before),
                None => fs::remove_file(path).unwrap(),
            }
            assert!(read().is_some());
        }
        // Members named one by one are
        put(
            &manifest,
            "[package]\nname = \"site\"\n[workspace]\nmembers = [\"render\"]\n",
        );
        assert!(read().is_some());
        let _ = fs::remove_dir_all(&root);
    }

    /// One site with two hermet-config copies declared for different targets: the runner uses the one that is active on
    /// this machine (the one the build script is built with), not both and not the other.
    /// (Cargo refuses one dependency name with two sources by target, so the two are declared under two names with
    /// `package = "hermet-config"`.)
    #[test]
    fn a_dependency_declared_for_another_target_does_not_count() {
        let root =
            std::env::temp_dir().join(format!("hermet runner targets {}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let original = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("hermet-config");
        let other = root.join("other-hermet-config");
        fs::create_dir_all(other.join("src")).unwrap();
        fs::write(
            other.join("Cargo.toml"),
            fs::read_to_string(original.join("Cargo.toml"))
                .unwrap()
                .replace(
                    concat!("version = \"", env!("CARGO_PKG_VERSION"), "\""),
                    "version = \"9.9.9\"",
                ),
        )
        .unwrap();
        fs::write(
            other.join("src/lib.rs"),
            fs::read_to_string(original.join("src/lib.rs"))
                .unwrap()
                .replace(
                    "text(\"build/index.js\")",
                    "text(\"build/from-the-other-copy.js\")",
                ),
        )
        .unwrap();
        // `here` is true on this machine, `elsewhere` is not
        let (here, elsewhere) = if cfg!(windows) {
            ("cfg(windows)", "cfg(unix)")
        } else {
            ("cfg(unix)", "cfg(windows)")
        };
        let site = |name: &str, deps: &[(&str, &Path)]| {
            let dir = root.join(name);
            fs::create_dir_all(dir.join("src")).unwrap();
            let tables: String = deps
                .iter()
                .enumerate()
                .map(|(i, (cfg, path))| format!("\n[target.'{cfg}'.build-dependencies]\nconfig_{i} = {{ package = \"hermet-config\", path = {} }}\n", toml_string(&path.to_string_lossy())))
                .collect();
            fs::write(dir.join("Cargo.toml"), format!("[package]\nname = \"site-{name}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n{tables}\n[workspace]\n")).unwrap();
            fs::write(dir.join("src/lib.rs"), "").unwrap();
            fs::write(dir.join(CONFIG_RS), TWO_MODES).unwrap();
            dir
        };
        let main_of = |site: &Path| {
            let out = run(site, Ask::Mode("default")).unwrap();
            Json::parse(&out.stdout)
                .unwrap()
                .get("wrangler")
                .unwrap()
                .get("main")
                .unwrap()
                .str()
                .unwrap()
                .to_string()
        };
        // Both declared, for different targets: the active one is used, whichever of the two it is
        assert_eq!(
            main_of(&site(
                "original-here",
                &[(here, &original), (elsewhere, &other)]
            )),
            "build/index.js"
        );
        assert_eq!(
            main_of(&site(
                "other-here",
                &[(here, &other), (elsewhere, &original)]
            )),
            "build/from-the-other-copy.js"
        );
        // Only declared for another target: this machine's build has none
        let e = run(
            &site("only-elsewhere", &[(elsewhere, &original)]),
            Ask::Modes,
        )
        .unwrap_err();
        assert!(
            e.starts_with("the site's build does not depend on hermet-config."),
            "{e}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// A site that lists only hermet-build (as the samples do) reaches hermet-config through it.
    #[test]
    fn hermet_config_is_found_through_hermet_build() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .to_path_buf();
        let shop = crate::canonical(&crates.join("../examples/shop")).unwrap();
        assert_eq!(
            hermet_config_dir(&shop).unwrap(),
            crate::canonical(&crates.join("hermet-config")).unwrap()
        );
    }

    #[test]
    fn generated_files_escape_paths() {
        assert_eq!(
            toml_string(r#"C:\Users\a "b"\x"#),
            r#""C:\\Users\\a \"b\"\\x""#
        );
        assert_eq!(toml_string("a\tb"), "\"a\\u0009b\"");
        assert!(runner_main(Path::new(r#"/tmp/a "b"/cloudflare.rs"#))
            .contains(r#"#[path = "/tmp/a \"b\"/cloudflare.rs"]"#));
        assert!(runner_manifest(Path::new(r#"/tmp/a "b"/hermet-config"#))
            .contains(r#"hermet-config = { path = "/tmp/a \"b\"/hermet-config" }"#));
    }
}
