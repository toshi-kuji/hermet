//! `hermet new <project>`: generates a minimal Hermet project, in a new folder of that name, or in the current folder
//! with `hermet new .` (Issue #419), which then names the project ([`create`]). No file that exists is written over.
//!
//! With `--markdown` (Issue #348), the project is a site of Markdown pages instead: one folder of Markdown (`content/`)
//! served at `/` with Hermet's standard page, two files in it, and no page, component or template of the site's own
//! ([`markdown_files`]). Its owner writes Markdown to start; the rest of this comment is about the project without the
//! flag.
//!
//! A freshly generated project passes `hermet check` and `hermet check --deploy`.
//! Contents: the Gate and Renderer entrypoints, two pages (one rendered on request, one at build time) and one small
//! part of each kind (the shared layout, a plain component, a Client Island, a Server Island, a part of a page), so
//! that where each goes is in the site from the start and the owner replaces them with their own; the configuration in Rust (`cloudflare.rs`, taken into
//! `build.rs`), and the notes for AI coding agents (`AGENTS.md`, crate::agents). The Gate and Renderer cache settings, `main` and the public directory (once Client
//! Islands or static/ are added) are Hermet's to write. The configuration has the one mode `default`; how to split modes
//! and where to deploy from (CI or by hand) is up to the site.

use std::{fs, path::Path, process::ExitCode};

use crate::Args;

/// The Hermet repository. Used unless `--hermet-path` is given, at the tag of this CLI's own version ([`HERMET_TAG`]):
/// the crates a new site builds with are the ones this `hermet` was released with.
pub(crate) const HERMET_GIT: &str = "https://github.com/toshi-kuji/hermet";
/// The tag of this CLI's version in [`HERMET_GIT`] (`v0.2.0` for the CLI of version 0.2.0).
pub(crate) const HERMET_TAG: &str = concat!("v", env!("CARGO_PKG_VERSION"));
/// The workers-rs used by the site, pinned to the same commit as Hermet (the workspace Cargo.toml).
pub(crate) const WORKER_GIT: &str = "https://github.com/cloudflare/workers-rs";
pub(crate) const WORKER_REV: &str = "123b3a7023db1cea8768c93561eb459d6f273bf0";

/// Where a dependency a new site gets comes from, as it is written in the site's `Cargo.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// `{ git = "…", tag = "…" }`
    Tag { git: &'static str, tag: &'static str },
    /// `{ git = "…", rev = "…" }`
    Rev { git: &'static str, rev: &'static str },
}

impl Source {
    pub(crate) fn git(&self) -> &'static str {
        match self {
            Source::Tag { git, .. } | Source::Rev { git, .. } => git,
        }
    }

    /// The key that holds the version, and its value: what changes from one version of Hermet to the next.
    pub(crate) fn pin(&self) -> (&'static str, &'static str) {
        match self {
            Source::Tag { tag, .. } => ("tag", tag),
            Source::Rev { rev, .. } => ("rev", rev),
        }
    }

    /// The value as `hermet new` writes it.
    pub(crate) fn written(&self) -> String {
        let (key, value) = self.pin();
        format!("{{ git = \"{}\", {key} = \"{value}\" }}", self.git())
    }
}

/// The dependencies on Hermet that `hermet new` writes, and where each comes from. `hermet update` brings a site to
/// exactly this (crate::update): a change of form or of version here is a change of both commands.
pub(crate) fn sources() -> [(&'static [&'static str], Source); 2] {
    [(&["hermet", "hermet-build", "hermet-config"], Source::Tag { git: HERMET_GIT, tag: HERMET_TAG }), (&["worker"], Source::Rev { git: WORKER_GIT, rev: WORKER_REV })]
}

/// The source of one of the dependencies of [`sources`].
fn source(krate: &str) -> Source {
    sources().into_iter().find(|(names, _)| names.contains(&krate)).map(|(_, source)| source).expect("a dependency hermet new writes")
}

/// An inline table of a dependency with `features = […]` as its last key (`hermet new --markdown` turns on a feature of
/// the `hermet` crate). Without features, the table as it is.
fn with_features(table: &str, features: &[&str]) -> String {
    if features.is_empty() {
        return table.to_string();
    }
    let list = features.iter().map(|f| format!("{f:?}")).collect::<Vec<_>>().join(", ");
    format!("{}, features = [{list}] }}", table.trim_end_matches('}').trim_end())
}

/// The `Cargo.toml` of a new site. With `hermet_path`, the three crates of Hermet are taken from that checkout.
pub(crate) fn cargo_toml(name: &str, hermet_path: Option<&str>) -> Result<String, String> {
    cargo_toml_with(name, hermet_path, &[])
}

/// [`cargo_toml`], with `features` of the `hermet` crate turned on.
pub(crate) fn cargo_toml_with(name: &str, hermet_path: Option<&str>, features: &[&str]) -> Result<String, String> {
    let hermet = |krate: &str| match hermet_path {
        // A relative path is taken relative to the current directory, not the generated project, and written as an absolute path
        Some(p) => {
            let base = crate::canonical(Path::new(p)).map_err(|e| format!("cannot read --hermet-path ({p}): {e}"))?;
            let at = base.join("crates").join(krate);
            if !at.join("Cargo.toml").is_file() {
                return Err(format!("no crates/{krate} in {}", base.display()));
            }
            Ok(format!("{{ path = {:?} }}", at.to_string_lossy()))
        }
        None => Ok(source(krate).written()),
    };
    Ok(CARGO_TOML.replace("{name}", name).replace("{hermet}", &with_features(&hermet("hermet")?, features)).replace("{hermet_build}", &hermet("hermet-build")?).replace("{hermet_config}", &hermet("hermet-config")?).replace("{worker}", &source("worker").written()))
}

/// The configuration of a new site. A real Rust file, so that the test can evaluate it; the Worker name in it stands for
/// the project's.
const CLOUDFLARE_RS: &str = include_str!("../templates/cloudflare.rs");
/// The Worker name written in [`CLOUDFLARE_RS`].
const TEMPLATE_NAME: &str = "hermet-new-project";

pub(crate) fn run(args: &[String]) -> Result<ExitCode, String> {
    let here = std::env::current_dir().map_err(|e| format!("cannot read the current folder: {e}"))?;
    for line in create(&here, args)? {
        println!("{line}");
    }
    Ok(ExitCode::SUCCESS)
}

/// `hermet new`, run in the folder `here`: writes the project, and returns what to print.
///
/// The project goes in a new folder named after it (`hermet new my-site`), or in `here` itself (`hermet new .`,
/// Issue #419), which then gives the project its name. Where it goes and which files it has are decided apart: the
/// same files are written either way, by the same steps. Every path is looked at before the first file is written
/// ([`in_the_way`]), and a file is only ever made new: the command overwrites nothing and merges nothing. A new
/// folder is made by the command itself ([`new_folder`]), so it holds nothing that the command did not write.
fn create(here: &Path, args: &[String]) -> Result<Vec<String>, String> {
    let (mut project, mut hermet_path, mut markdown) = (None, None, false);
    let mut args = Args::new(args);
    while let Some(arg) = args.next() {
        match arg {
            "--hermet-path" => hermet_path = Some(args.value("--hermet-path")?.to_string()),
            "--markdown" => markdown = true,
            a if a.starts_with("--") => return Err(format!("new: unknown argument: {a}")),
            a if project.is_none() => project = Some(a),
            a => return Err(format!("new: unexpected argument: {a}")),
        }
    }
    let project = project.ok_or("missing project name")?;
    // `.` (and `./`): the current folder itself. Any other path is a folder to make, as before
    let current = !project.is_empty() && Path::new(project).components().all(|part| part == std::path::Component::CurDir);
    let dir = if current { here.to_path_buf() } else { here.join(project) };
    let name = if current {
        let name = dir.file_name().and_then(|n| n.to_str()).ok_or_else(|| {
            format!("`hermet new .` names the project after the current folder, and {} has no name it can read. Make the project in a new folder instead: hermet new my-site", dir.display())
        })?;
        check_name(name).map_err(|e| format!("{e}. `hermet new .` names the project after the current folder: rename the folder, or make the project in a new one (hermet new my-site)"))?;
        name
    } else {
        let name = Path::new(project).file_name().and_then(|n| n.to_str()).ok_or("cannot read the project name")?;
        check_name(name)?;
        // (a link that leads nowhere is there too)
        if fs::symlink_metadata(&dir).is_ok() {
            return Err(format!("{project} already exists. To make the project in a folder that exists, run `hermet new .` in it"));
        }
        name
    };
    let files = if markdown { markdown_files(name, hermet_path.as_deref())? } else { files(name, hermet_path.as_deref())? };
    let found = in_the_way(&dir, files.iter().map(|(file, _)| *file));
    if !found.is_empty() {
        return Err(format!(
            "hermet new only makes new files, and {} of the paths it writes {} taken in {}:\n  {}\nNothing was written. Move {} away, or make the project in a new folder (hermet new my-site)",
            found.len(),
            if found.len() == 1 { "is" } else { "are" },
            dir.display(),
            found.join("\n  "),
            if found.len() == 1 { "it" } else { "them" },
        ));
    }
    // A new folder is made by this command and by nothing else: one that came to be there since the look above is
    // not written into
    if !current {
        new_folder(&dir).map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => format!("{project} already exists (it was made while hermet new ran). Nothing was written in it"),
            _ => format!("cannot make the folder {project}: {e}"),
        })?;
    }
    for (index, (file, body)) in files.iter().enumerate() {
        let to = dir.join(file);
        let written: Vec<&str> = files[..index].iter().map(|(file, _)| *file).collect();
        write_new(&to, body).map_err(|failed| not_written(&to.display().to_string(), &failed, &written))?;
    }
    let mut printed = vec![if current { format!("Created the project {name} in the current folder ({} files).", files.len()) } else { format!("Created {project} ({} files).", files.len()) }];
    printed.extend(next_steps((!current).then_some(project), markdown));
    Ok(printed)
}

/// What stops the files of a project from being written under `dir` as new files, one line for each path: a file that
/// is there already (it would be overwritten), a file where a folder of the project goes, and a symbolic link at a
/// file's path or above it (the write would go where the link leads). Empty when every file can be made new. What
/// else is in the folder (`.git/`, a README) is not looked at, and is left as it is.
fn in_the_way<'a>(dir: &Path, files: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut tell = |line: String| {
        if !found.contains(&line) {
            found.push(line);
        }
    };
    for file in files {
        let parts: Vec<&str> = file.split('/').collect();
        let mut at = dir.to_path_buf();
        for (depth, part) in parts.iter().enumerate() {
            at.push(part);
            let shown = parts[..=depth].join("/");
            let last = depth + 1 == parts.len();
            match fs::symlink_metadata(&at) {
                // Nothing there: the file, or the folder and what is under it, is made new
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(e) => {
                    tell(format!("{shown}: cannot be read: {e}"));
                    break;
                }
                Ok(meta) if meta.file_type().is_symlink() => {
                    tell(format!("{shown}: a symbolic link{}", if last { "" } else { ", and the files under it would be written where it leads" }));
                    break;
                }
                Ok(meta) if last => tell(format!("{shown}: {}", if meta.is_dir() { "a folder, where the project has a file" } else { "exists, and would be overwritten" })),
                Ok(meta) if !meta.is_dir() => {
                    tell(format!("{shown}: a file, where the project has a folder"));
                    break;
                }
                Ok(_) => {}
            }
        }
    }
    found
}

/// Makes the folder of a new project, with the folders above it. The folder itself is made by this call or not at
/// all: one that is there, also one made since it was looked for, is an error, and nothing is put in it.
fn new_folder(dir: &Path) -> std::io::Result<()> {
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(dir)
}

/// Why a file of the project was not written.
#[derive(Debug)]
enum Failed {
    /// The file was not made: it is there already (made since the paths were looked at), or cannot be made
    Make(std::io::Error),
    /// The file was made, and writing its text stopped (a full disk): it is there, with a part of its text or none
    Write(std::io::Error),
}

/// Writes a file that is not there yet, with the folders above it. A file that is there is an error, never overwritten.
fn write_new(to: &Path, body: &str) -> Result<(), Failed> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(Failed::Make)?;
    }
    let file = fs::OpenOptions::new().write(true).create_new(true).open(to).map_err(Failed::Make)?;
    put(file, body)
}

/// Writes the text of a file that was just made. From here on, a failure leaves the file there.
fn put(mut file: impl std::io::Write, body: &str) -> Result<(), Failed> {
    file.write_all(body.as_bytes()).map_err(Failed::Write)
}

/// The message when a file of the project could not be written, after the paths were found free: what stopped it,
/// and what the command leaves behind, which is the owner's to remove. A file whose writing stopped is there too.
fn not_written(to: &str, failed: &Failed, written: &[&str]) -> String {
    let before = if written.is_empty() { String::new() } else { format!(" Written before it, and still there: {}.", written.join(", ")) };
    match failed {
        Failed::Make(e) => format!("cannot make {to}: {e}.{before}"),
        Failed::Write(e) => format!("cannot write {to}: {e}. The file was made, and is there with a part of its text or none: remove it before you run the command again.{before}"),
    }
}

/// The files of a new site, by their paths in it. `AGENTS.md` holds the notes for AI coding agents (crate::agents),
/// the same text `hermet agents` prints.
pub(crate) fn files(name: &str, hermet_path: Option<&str>) -> Result<Vec<(&'static str, String)>, String> {
    Ok(vec![
        ("Cargo.toml", cargo_toml(name, hermet_path)?),
        ("cloudflare.rs", CLOUDFLARE_RS.replace(TEMPLATE_NAME, name)),
        ("build.rs", BUILD_RS.to_string()),
        (".gitignore", GITIGNORE.to_string()),
        ("AGENTS.md", crate::agents::notes()),
        ("src/lib.rs", LIB_RS.to_string()),
        ("src/bin/render.rs", RENDER_RS.to_string()),
        ("src/manifest.rs", MANIFEST_RS.replace("{name}", name)),
        ("src/components/mod.rs", COMPONENTS_MOD_RS.to_string()),
        ("src/components/layout.html", LAYOUT_HTML.to_string()),
        ("src/components/footer.html", FOOTER_HTML.to_string()),
        ("src/components/counter.html", COUNTER_HTML.to_string()),
        ("src/components/visit.rs", VISIT_RS.to_string()),
        ("src/components/visit.html", VISIT_HTML.to_string()),
        ("src/pages/mod.rs", PAGES_MOD_RS.to_string()),
        ("src/pages/home.rs", HOME_RS.to_string()),
        ("src/pages/home.html", HOME_HTML.replace("{name}", name)),
        ("src/pages/home/step.html", STEP_HTML.to_string()),
        ("src/pages/about.html", ABOUT_HTML.to_string()),
    ])
}

/// The files of a new site of Markdown pages (`hermet new --markdown`), by their paths in it.
///
/// The site has the pages of one folder, `content/`, served at `/` with Hermet's standard page
/// (`hermet::markdown::page`), and no other page: no template, no component and no page function of its own. What
/// stays of the site without the flag is what every site has: the two entrypoints, the render program, the manifest
/// and the configuration. The folder holds Markdown alone, without a `style.css` or a `layout.html`: the look is the
/// standard one until the owner adds a file. `AGENTS.md` has the notes of every site, and after them what is true of
/// this one ([`MARKDOWN_AGENTS`]): outside the two lines of the notes, so that `hermet update` leaves it as it is.
pub(crate) fn markdown_files(name: &str, hermet_path: Option<&str>) -> Result<Vec<(&'static str, String)>, String> {
    Ok(vec![
        ("Cargo.toml", cargo_toml_with(name, hermet_path, &["markdown"])?),
        ("cloudflare.rs", CLOUDFLARE_RS.replace(TEMPLATE_NAME, name)),
        ("build.rs", BUILD_RS.to_string()),
        (".gitignore", GITIGNORE.to_string()),
        ("AGENTS.md", format!("{}{MARKDOWN_AGENTS}", crate::agents::notes())),
        ("src/lib.rs", MARKDOWN_LIB_RS.to_string()),
        ("src/bin/render.rs", MARKDOWN_RENDER_RS.to_string()),
        ("src/manifest.rs", MARKDOWN_MANIFEST_RS.to_string()),
        ("content/index.md", MARKDOWN_INDEX_MD.replace("{name}", name)),
        ("content/about.md", MARKDOWN_ABOUT_MD.to_string()),
    ])
}

/// What to do next, as printed. `hermet dev` builds the one mode `default` and serves it with workerd (the test
/// follows the lines under "Run it locally" as they are and fetches `/`). For a site of Markdown pages, one more line
/// says where the pages are. `dir` is the folder that was made, or `None` when the project is in the current one.
fn next_steps(dir: Option<&str>, markdown: bool) -> Vec<String> {
    let mut steps = next_steps_of(dir);
    if markdown {
        steps.push("The pages are the Markdown files in content/: content/about.md says how to add a page and how to change the look.".to_string());
    }
    steps
}

fn next_steps_of(dir: Option<&str>) -> Vec<String> {
    // In the project's folder already (`hermet new .`), there is nowhere to go first
    let enter = || dir.map(|dir| format!("  cd {dir}"));
    [
        Some("Check it (no Rust compilation, no API calls):".to_string()),
        enter(),
        Some("  hermet check".to_string()),
        Some("Run it locally (the first run takes a few minutes: it installs worker-build, downloads workerd, about 45 MB, to the cache folder, and compiles the site for the Worker and for this machine):".to_string()),
        enter(),
        Some("  hermet dev".to_string()),
        Some("Deploy it (needs CLOUDFLARE_API_TOKEN; the account comes from CLOUDFLARE_ACCOUNT_ID or cloudflare.rs):".to_string()),
        Some("  hermet deploy".to_string()),
        Some("The Worker's name and what it connects to are in cloudflare.rs.".to_string()),
        Some("AGENTS.md has notes for AI coding agents that work on the site (hermet agents prints them again).".to_string()),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Project names are limited to what works both as a Worker name and a Rust package name: lowercase letters, digits, `-`.
/// Length is capped at the workers.dev hostname limit (63 characters).
///
/// The name is also the name of the site's crate, which other Rust code names when it uses the site (a test, a
/// render program in a package of its own). A word Rust keeps for itself cannot be written there, and a crate with the
/// name of one the site uses (`hermet`, `worker`, `std`) is two crates of one name to the compiler: such a site would
/// not build.
fn check_name(name: &str) -> Result<(), String> {
    let ok = !name.is_empty()
        && name.len() <= 63
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && !name.ends_with('-');
    if !ok {
        return Err(format!("the project name ({name}) must start with a lowercase letter, contain only lowercase letters, digits, and -, not end with -, and be at most 63 characters (it becomes the Worker name)"));
    }
    let other = "Choose another name for the project. The Worker can still have this name: it is `Worker::new(…)` in cloudflare.rs, which you can change after the site is made";
    if RUST_KEYWORDS.contains(&name) {
        return Err(format!("the project name ({name}) is a word of the Rust language, and the name is also the name of the site's Rust crate. {other}"));
    }
    if USED_CRATES.contains(&name) {
        return Err(format!("the project name ({name}) is the name of a crate the site uses, and the name is also the name of the site's Rust crate. {other}"));
    }
    Ok(())
}

/// The words of Rust (edition 2021) that cannot name a crate in a path: the keywords, and the words kept for later.
const RUST_KEYWORDS: [&str; 50] = [
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
    "mut", "pub", "ref", "return", "self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while", "abstract", "become", "box", "do", "final",
    "macro", "override", "priv", "try", "typeof", "unsized", "virtual", "yield",
];

/// The crates a new site's code names: a site's crate with one of these names does not compile.
const USED_CRATES: [&str; 3] = ["hermet", "worker", "std"];

const CARGO_TOML: &str = r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2021"
publish = false

# cdylib: the Worker. No rlib beside it: with one, Cargo builds the Worker without LTO (`lto = true` below), and the
# Wasm is larger. The render program below reads src/lib.rs as a module instead of using this library
[lib]
crate-type = ["cdylib"]

# The render program: `hermet build` runs it to write the pages the manifest declares with `.prerender()`
[[bin]]
name = "render"
path = "src/bin/render.rs"
# The program holds the site's code (it reads src/lib.rs): the site's tests run once, in the library
test = false

[package.metadata.hermet.prerender]
native = "{name}"

[dependencies]
hermet = {hermet}
worker = {worker}

[build-dependencies]
hermet-build = {hermet_build}
# cloudflare.rs is compiled into build.rs and uses this
hermet-config = {hermet_config}

[profile.release]
opt-level = "s"
lto = true
codegen-units = 1

# A workspace for this project alone, so that it is not treated as part of a parent workspace when created under one
[workspace]
"#;

const BUILD_RS: &str = "// The site's configuration (cloudflare.rs) is evaluated here, at every build, for the mode in HERMET_MODE (default if unset).\n#[path = \"cloudflare.rs\"]\nmod site;\n\nfn main() {\n    hermet_build::run_site(&site::site());\n}\n";

const GITIGNORE: &str = "target/\nbuild/\n.hermet/\n.dev.vars\n.wrangler/\nnode_modules/\n";

const LIB_RS: &str = r#"//! The two entrypoints of the Worker, and the folders of the site's Rust files.
//!
//! This file is read twice: as the Worker's library (wasm32), and natively as a module of the render program
//! (`src/bin/render.rs`), which writes the pages that are rendered at build time. A module declared here that another
//! file names with `crate::…` is `pub mod`, so that the render program sees it too.

use worker::*;

pub mod components;
pub mod manifest;
pub mod pages;

/// Gate: cache disabled. Runs on every request and calls the Renderer.
#[event(fetch)]
async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
}

/// Renderer: cache enabled. Returns only HTML that can be shared.
#[event(fetch, entrypoint = "Renderer")]
async fn renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
}
"#;

const RENDER_RS: &str = r#"//! The render program. `hermet build` runs it on the build machine: it renders each page that the manifest declares
//! with `.prerender()` and writes the HTML to a file. The last line is the whole program.

// The site, read from src/lib.rs as a module. (The Worker's library has no `rlib` to use here: see Cargo.toml.)
#[cfg(not(target_arch = "wasm32"))]
#[path = "../lib.rs"]
mod site;
// The site's modules at the root of this program too, so that `crate::pages` and `crate::components` in the site's
// files mean the same here as in the Worker
#[cfg(not(target_arch = "wasm32"))]
use site::*;

hermet::render_main!(manifest::app);
"#;

const MANIFEST_RS: &str = r#"//! The manifest: entry points (pages, forms, APIs), and for each page when its HTML is rendered.

use hermet::{App, Page};

use crate::{components::layout, pages::home};

pub fn app() -> App {
    App::new(hermet::generated!())
        // Rendered on request (SSR): the Worker renders the page when it is first asked for, and the HTML is cached.
        // `.until_deploy()` keeps it until the next deploy; `.cache(…)` sets a time instead.
        // `.layout(layout("…"))` puts the page's HTML into the shared layout (src/components/layout.html)
        .page(Page::at("/", home::load).layout(layout("Home | {name}")).until_deploy())
        // Rendered at build time (prerender): `hermet build` writes the HTML to a file, and Cloudflare serves the file.
        // The Worker does not run for this page, so it cannot have a Server Island: nothing is rendered per request.
        // This page is an HTML file alone (src/pages/about.html): it shows no value, so it has no Rust file.
        // A page that shows values has a type and a `load`, as the home page: `Page::at("/about", about::load)`
        .page(Page::at("/about", hermet::html!("pages/about.html")).layout(layout("About | {name}")).prerender())
}
"#;

const COMPONENTS_MOD_RS: &str = r#"//! The components that pages share: the type of each one, bound to its HTML in this folder.
//! A part that only one page shows is with that page instead (`src/pages/home/step.html`, and its type in `home.rs`).

use hermet::{Markup, PageMain, PageMarkup, Template};

/// A Server Island has work of its own (its `render` function), so it has a `.rs` beside its HTML.
pub mod visit;

/// The shared layout: the document (`<head>`, `<body>`) that every page's HTML goes into.
/// `title` is the document `<title>`, `main` is the page's HTML, and `footer` is the footer below, both already rendered.
pub struct Layout {
    title: String,
    main: PageMarkup,
    footer: Markup,
}
hermet::template!(Layout, "components/layout.html");

/// Puts a page's view into the layout with the given `<title>`. The manifest passes `layout("…")` to `.layout(…)`.
pub fn layout<V: Template>(title: impl Into<String>) -> impl Fn(PageMain<V>) -> Layout + 'static {
    let title = title.into();
    move |main: PageMain<V>| Layout { title: title.clone(), main: main.into_markup(), footer: Markup::of(&Footer) }
}

/// A plain component: HTML that is rendered into whatever uses it (here, the layout).
/// It takes no value, so the type has no fields.
pub struct Footer;
hermet::template!(Footer, "components/footer.html");

/// A Client Island: its HTML file has a `<script>`, which runs in the browser.
/// On the server it is rendered like a plain component (`Markup::of(&Counter)` in `home.rs`).
pub struct Counter;
hermet::template!(Counter, "components/counter.html");
"#;

const LAYOUT_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
{hermet:head}
</head>
<body>
<main>
{main}
</main>
{footer}
</body>
</html>
"#;

const FOOTER_HTML: &str = r#"<footer class="footer">
<p><a href="/">Home</a> · <a href="/about">About</a> · Built with Hermet.</p>
</footer>
<style>
/* Scoped to this file: the build renames .footer, so it cannot collide with a class of another file */
.footer { color: #666; }
</style>
"#;

const COUNTER_HTML: &str = r#"<x-counter>
<button type="button">Clicked <span>0</span> times</button>
</x-counter>
<script type="module">
// Runs in the browser. The build serves this script as a file of its own, and the page loads it.
// A custom element: the browser starts it for every <x-counter> in the page.
customElements.define("x-counter", class extends HTMLElement {
  connectedCallback() {
    let count = 0;
    const shown = this.querySelector("span");
    this.querySelector("button").addEventListener("click", () => {
      count += 1;
      shown.textContent = String(count);
    });
  }
});
</script>
"#;

const VISIT_RS: &str = r#"//! A Server Island: rendered by the Worker for each request, and never cached. The page around it is cached and is the
//! same for everyone; what differs per user or per request (who is logged in, a cart) goes in a Server Island.
//! `home.rs` wires `render` to the placeholder `data-island="visit"` in `home.html`.

use hermet::{context, Result};

pub struct VisitView {
    at: String,
}
hermet::template!(VisitView, "components/visit.html");

/// Called for each request of a page that has the placeholder.
/// `ctx` has what a Server Island can read: `ctx.bindings()` is the storage the site connects to, and `ctx.session()`
/// is who is logged in (always `None` here: this site has no login yet). This one only reads the time.
pub async fn render(_ctx: context::ServerIsland) -> Result<VisitView> {
    Ok(VisitView { at: worker::Date::now().to_string() })
}
"#;

const VISIT_HTML: &str = "<p>This line was made for your request, at {at}.</p>\n";

const PAGES_MOD_RS: &str = "pub mod home;\n";

const HOME_RS: &str = r#"//! The home page, rendered on request (SSR): the manifest registers `load` at `/` with `.until_deploy()`.
//! The Worker calls `load` when the page is first asked for, and the HTML is cached until the next deploy.
//! This file has the view (what the HTML shows) and `load`, which makes it.

use hermet::{context, Markup, Result};

use crate::components::{visit, Counter};

/// One field for each `{…}` of `home.html`. `Markup` is HTML that another template has rendered.
pub struct HomeView {
    message: &'static str,
    steps: Markup,
    counter: Markup,
}
// Binds the type to its HTML, and the Server Island to its placeholder (data-island="visit")
hermet::template!(HomeView, "pages/home.html", islands { "visit": visit::render });

/// One item of the list. Only this page shows it, so its HTML is in `pages/home/` and its type is here.
struct Step {
    text: &'static str,
}
hermet::template!(Step, "pages/home/step.html");

/// `context::BundledPage` is for a page that reads only what is deployed with the code: `ctx.params()` gives the parts
/// of the path, and nothing else. To read a database, take `context::Page` (it has `ctx.shared()` too) and choose
/// `.cache(…)` in the manifest.
/// `Ok(None)` would be a 404: for a page whose path has a part (`/posts/{id}`) and nothing by that name.
pub async fn load(_ctx: context::BundledPage) -> Result<Option<HomeView>> {
    let steps = [
        "Change this page: src/pages/home.rs and src/pages/home.html.",
        "Add a page: src/manifest.rs.",
        "Add a component: src/components/.",
    ];
    Ok(Some(HomeView {
        message: "Running on Hermet.",
        // Templates have no loop: Markup::each renders one Step for each item, one after another
        steps: Markup::each(steps.map(|text| Step { text })),
        // Markup::of renders one component
        counter: Markup::of(&Counter),
    }))
}
"#;

const HOME_HTML: &str = r#"<h1>{name}</h1>
<p>{message}</p>
<ol>{steps}</ol>
{counter}
<div data-island="visit" aria-busy="true"><p>Loading…</p></div>
"#;

const STEP_HTML: &str = "<li>{text}</li>\n";

const ABOUT_HTML: &str = "<h1>About</h1>\n<p>This page was rendered when the site was built.</p>\n";

/// `src/lib.rs` of a site of Markdown pages: the two entrypoints and the manifest.
const MARKDOWN_LIB_RS: &str = r#"//! The two entrypoints of the Worker, and the manifest.
//!
//! The pages of this site are the Markdown files in `content/`: they are made when the site is built, and Cloudflare
//! serves them as files. The Worker answers what is not a file. Today it has nothing of its own to answer; a page
//! it renders, a form or an API is added in `src/manifest.rs`.
//!
//! This file is read twice: as the Worker's library (wasm32), and natively as a module of the render program
//! (`src/bin/render.rs`), which writes the pages. A module declared here that another file names with `crate::…` is
//! `pub mod`, so that the render program sees it too.

use worker::*;

pub mod manifest;

/// Gate: cache disabled. Runs on every request and calls the Renderer.
#[event(fetch)]
async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
}

/// Renderer: cache enabled. Returns only HTML that can be shared.
#[event(fetch, entrypoint = "Renderer")]
async fn renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
}
"#;

/// `src/bin/render.rs` of a site of Markdown pages.
const MARKDOWN_RENDER_RS: &str = r#"//! The render program. `hermet build` runs it on the build machine: it reads the folder of Markdown the manifest
//! declares (`content/`), converts each file, checks it, and writes its page. The last line is the whole program.

// The site, read from src/lib.rs as a module. (The Worker's library has no `rlib` to use here: see Cargo.toml.)
#[cfg(not(target_arch = "wasm32"))]
#[path = "../lib.rs"]
mod site;
// The site's modules at the root of this program too, so that `crate::manifest` means the same here as in the Worker
#[cfg(not(target_arch = "wasm32"))]
use site::*;

hermet::render_main!(manifest::app);
"#;

/// `src/manifest.rs` of a site of Markdown pages: the one folder, at `/`, with the standard page.
const MARKDOWN_MANIFEST_RS: &str = r#"//! The manifest: what the site serves. Today that is one folder of Markdown.

use hermet::App;

pub fn app() -> App {
    App::new(hermet::generated!())
        // Each .md file of content/ becomes a page when the site is built: content/index.md is /, and
        // content/about.md is /about/. `hermet::markdown::page` is Hermet's standard page: it puts each file in a
        // standard layout, with a navigation of the pages and a standard CSS. A style.css or a layout.html in
        // content/ changes the look or the HTML (content/about.md says how).
        // A page the Worker renders, a form or an API is added to this chain: `.page(…)`, `.form(…)`, `.api(…)`
        .markdown(hermet::markdown!("content").at("/"), hermet::markdown::page)
}
"#;

/// `content/index.md`: the first page of the site, at `/`.
const MARKDOWN_INDEX_MD: &str = r#"+++
title = "{name}"
description = "A site of Markdown pages, built with Hermet"
order = 1
+++

# {name}

This page is the file `content/index.md`. Change its text and save: `hermet dev` builds the site again and shows
the new page.

Every Markdown file in `content/` is a page of this site. The list of pages on this page, and the link to the next
page below, are made from the files. Nothing lists them by hand.

Next: [how this site is made, and how to change it](about.md).
"#;

/// `content/about.md`: the second page, which says how to add a page and how to change the site. The new site is its
/// own first lesson. What it says is kept true by the test that builds a new site (tests/deploy_rust.rs) for the
/// files it names, and by people for the rest, as the notes for AI coding agents are.
const MARKDOWN_ABOUT_MD: &str = r#"+++
title = "How this site is made"
description = "How to add a page to this site, and how to change its look, its HTML and what a page is made of"
order = 2
+++

# How this site is made

Each page of this site is a Markdown file in the folder `content/`. `hermet build` converts the files to HTML pages,
and Cloudflare serves the pages as files. You write Markdown, and add one more thing only when you want to change
more.

| To change | Add | You write |
| :-- | :-- | :-- |
| The text | `.md` files in `content/` | Markdown |
| The look | `content/style.css` | CSS |
| The HTML around the content | `content/layout.html` | HTML |
| What a page is made of | a page function in `src/` | Rust |

## Add a page

Make a new file in `content/`. Its path is the address of the page:

| File | Address |
| :-- | :-- |
| `content/index.md` | `/` |
| `content/about.md` | `/about/` |
| `content/guide/index.md` | `/guide/` |
| `content/guide/install.md` | `/guide/install/` |

A file can start with a block of information about the page. Every line of it is optional, and so is the block:

```
+++
title = "Install"
description = "How to install the tool"
order = 3
+++

# Install

The text of the page.
```

- `title` is the title of the page and its name in the list of pages. Without it, the first `#` heading is used.
- `description` is for search engines and link previews.
- `order` places the page among the pages of its folder: a smaller number comes first. Pages without it come after, by
  address.
- `draft = true` keeps the file out of the site while you write it.

The list of pages follows the folders. The home page comes first. Then, in each folder, the pages with an `order` come
first, lowest number first, and the others follow by address. A subfolder stands where its own page (its `index.md`)
does, with its pages under it: to move a whole subfolder, set `order` in its `index.md`. A subfolder without an
`index.md` has no `order`, so it comes after the pages that have one, whatever `order` its pages have.

To link to another page, link to its file: `[the first page](index.md)`. The build stops when a link names a file or
a heading that does not exist, so a broken link does not reach the site.

HTML written in a Markdown file stops the build. The HTML of the pages goes in `content/layout.html` (below).

## Change the look

Add the file `content/style.css`. Its rules apply to the pages of this folder, and they win over the standard look,
whatever their selectors:

```css
body { max-width: 50rem; font-family: Georgia, serif; }
.md-nav a { color: teal; }
.md-content h2 { border-bottom: 1px solid; }
```

The classes Hermet writes are `md-nav` (the list of pages), `md-content` (the content of the page) and
`md-pagination` (the links to the pages before and after).

## Change the HTML around the content

Add the file `content/layout.html`: a whole HTML document, with the places where Hermet puts the parts of a page.

```html
<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title}</title>
{hermet:head}
</head>
<body>
<header>{nav}</header>
<main class="md-content">{body}</main>
<footer>{pagination}</footer>
</body>
</html>
```

`{body}` and `{hermet:head}` are required. `{title}`, `{description}`, `{nav}` and `{pagination}` are optional. With
a `layout.html`, the standard look is not applied any more: the look is what you write in `content/style.css`, and
in a `<style>` in `layout.html` for the elements of the layout itself.

To make the pages do something in the browser, add a `<script>` after `</html>` in `layout.html`. Hermet serves its
JavaScript as a file of its own, and the pages load it.

## More than Markdown

This is a Hermet site like any other. `src/manifest.rs` lists what it serves, and today that is this folder. A page
the Worker renders for each request, a form, an API or a login is added there. A page function of your own, written
in Rust, can take the place of the standard page and put each file into a template of your site.

[The guide](https://hermet.build/guide) explains each of these, and `AGENTS.md` in this site has notes for AI
coding agents.
"#;

/// What `AGENTS.md` of a site of Markdown pages says after the notes of every site: what is true of this site. It is
/// after the last line of the notes, so `hermet update` replaces the notes and leaves this.
const MARKDOWN_AGENTS: &str = r#"
## This site

- Its pages are the Markdown files in `content/`, served at `/`: `content/index.md` is `/`, and `content/about.md`
  is `/about/`. `src/manifest.rs` declares the folder with `.markdown(…)` and Hermet's standard page
  (`hermet::markdown::page`).
- It has no template, no component and no page function of its own. To change the look, add `content/style.css`;
  to change the HTML around the content, add `content/layout.html` (a `<script>` in it is the JavaScript of the
  pages). `content/about.md` says how.
"#;

/// The template itself, as the Rust it is (for the test below).
#[cfg(test)]
#[path = "../templates/cloudflare.rs"]
mod template;

#[cfg(test)]
mod tests {
    use super::*;


    /// What a new site deploys: its Worker, built by static generation (the about page is rendered at build time), with the Gate and Renderer cache settings Hermet adds, no
    /// cron, and workers.dev on.
    #[test]
    fn the_template_deploys_one_worker_with_the_gate_and_renderer_settings() {
        use hermet_build::target;
        let evaluated = hermet_config::evaluate(&hermet_config::Ctx::with_env("default", []), &template::site()).unwrap();
        let after = target::Resolved::from_config_json(&evaluated.to_json(), false).unwrap();
        assert_eq!(after.name.as_deref(), Some(TEMPLATE_NAME));
        assert!(target::diagnose_resolved(&after).is_empty(), "{:?}", target::diagnose_resolved(&after));
        let metadata = after.upload_metadata("index.js", None);
        assert!(metadata.contains(r#""cache_options":{"cross_version_cache":true,"enabled":true}"#) && metadata.contains(r#"{"name":"HERMET_WORKER_VERSION","type":"version_metadata"}"#) && metadata.contains(r#""exports":{"Renderer":{"cache":{"enabled":true},"type":"worker"},"default":{"cache":{"enabled":false},"type":"worker"}}"#), "{metadata}");
        assert_eq!(after.schedules_json().unwrap(), "[]");
        assert_eq!(after.subdomain_json(), r#"{"enabled":true,"previews_enabled":true}"#);
        assert_eq!(after.main(), Some("build/index.js"));
        // Build::prerender(): the build is static generation, which builds the Worker and runs the render program
        assert!(matches!(target::build_command(&after.table), Ok(target::Build::Prerender)));
        // Only `default` is defined: the steps printed name default's file
        assert_eq!(template::site().mode_names().unwrap(), ["default"]);
        assert!(next_steps(Some("x"), false).contains(&"  hermet dev".to_string()));
    }

    /// The project's name takes the place of the template's Worker name, and nothing of the template's name is left.
    /// The name is the name of the site's crate too, and the render program names that crate: a word of Rust, or the
    /// name of a crate the site uses, would make a site that does not build (found with `hermet new match` and
    /// `hermet new worker`, whose render programs did not compile). Names that only hold such a word are fine.
    #[test]
    fn a_project_name_that_cannot_name_the_sites_crate_is_refused() {
        for name in ["match", "type", "async", "dyn", "try", "self", "crate"] {
            let e = super::check_name(name).unwrap_err();
            assert!(e.contains(&format!("({name}) is a word of the Rust language")) && e.contains("Choose another name") && e.contains("cloudflare.rs"), "{e}");
        }
        for name in ["hermet", "worker", "std"] {
            let e = super::check_name(name).unwrap_err();
            assert!(e.contains(&format!("({name}) is the name of a crate the site uses")) && e.contains("Choose another name"), "{e}");
        }
        for name in ["my-site", "match-maker", "worker-1", "hermet-site", "types", "render", "core"] {
            assert_eq!(super::check_name(name), Ok(()), "{name}");
        }
    }

    /// `hermet new --markdown`: the site has one folder of Markdown and nothing of the site without the flag but what
    /// every site has. The folder holds Markdown alone. The `hermet` crate has the feature, in both forms of the
    /// dependency, and the notes for agents are the ones of every site, whole, with this site's lines after them.
    #[test]
    fn a_site_of_markdown_pages_has_one_folder_and_no_page_of_its_own() {
        let written = markdown_files("my-docs", None).unwrap();
        let names: Vec<&str> = written.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["Cargo.toml", "cloudflare.rs", "build.rs", ".gitignore", "AGENTS.md", "src/lib.rs", "src/bin/render.rs", "src/manifest.rs", "content/index.md", "content/about.md"]);
        let text = |name: &str| written.iter().find(|(n, _)| *n == name).map(|(_, text)| text.as_str()).unwrap();

        // The feature, after the place the crate comes from; the two other crates of Hermet as without the flag
        let cargo = text("Cargo.toml");
        assert!(cargo.contains(&format!("hermet = {{ git = \"{HERMET_GIT}\", tag = \"{HERMET_TAG}\", features = [\"markdown\"] }}\n")), "{cargo}");
        assert_eq!(cargo.replace(", features = [\"markdown\"]", ""), cargo_toml("my-docs", None).unwrap());
        assert_eq!(with_features("{ path = \"/a b/crates/hermet\" }", &["markdown"]), "{ path = \"/a b/crates/hermet\", features = [\"markdown\"] }");
        assert_eq!(with_features("{ path = \"/a\" }", &[]), "{ path = \"/a\" }");

        // The manifest gives the folder to the standard page at /, and the library has no module but the manifest
        assert!(text("src/manifest.rs").contains(".markdown(hermet::markdown!(\"content\").at(\"/\"), hermet::markdown::page)"));
        assert!(text("src/lib.rs").contains("pub mod manifest;") && !text("src/lib.rs").contains("pub mod pages") && !text("src/lib.rs").contains("pub mod components"));
        assert!(text("cloudflare.rs").contains("Worker::new(\"my-docs\")") && text("cloudflare.rs").contains("Build::prerender()"));
        // The first page has the project's name, and links to the second by its file
        assert!(text("content/index.md").contains("title = \"my-docs\"") && text("content/index.md").contains("# my-docs\n") && text("content/index.md").contains("](about.md)"));
        assert!(!written.iter().any(|(_, text)| text.contains("{name}")));
        // The second page names the two files the folder can have, and the folder has neither
        assert!(text("content/about.md").contains("`content/style.css`") && text("content/about.md").contains("`content/layout.html`"));

        // AGENTS.md: the notes as `hermet agents` prints them (hermet update finds them and their hash holds), and
        // then what is true of this site
        let agents = text("AGENTS.md");
        let notes = crate::agents::notes();
        assert!(agents.starts_with(&notes) && agents[notes.len()..].starts_with("\n## This site\n"), "{agents}");
        assert!(agents[notes.len()..].contains("`content/`") && agents[notes.len()..].contains("served at `/`"));
        assert_eq!(crate::agents::find(agents).len(), 1);
        assert!(next_steps(Some("my-docs"), true).last().unwrap().contains("content/about.md") && next_steps(Some("my-docs"), true)[..10] == next_steps(Some("my-docs"), false)[..]);
    }

    /// Without the flag, `hermet new` writes what it wrote before the flag was there: the same files, no folder of
    /// Markdown, and no feature of the `hermet` crate.
    #[test]
    fn without_the_flag_the_site_is_the_one_of_before() {
        let written = files("my-site", None).unwrap();
        let names: Vec<&str> = written.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            [
                "Cargo.toml", "cloudflare.rs", "build.rs", ".gitignore", "AGENTS.md", "src/lib.rs", "src/bin/render.rs", "src/manifest.rs", "src/components/mod.rs",
                "src/components/layout.html", "src/components/footer.html", "src/components/counter.html", "src/components/visit.rs", "src/components/visit.html", "src/pages/mod.rs",
                "src/pages/home.rs", "src/pages/home.html", "src/pages/home/step.html", "src/pages/about.html",
            ]
        );
        let text = |name: &str| written.iter().find(|(n, _)| *n == name).map(|(_, text)| text.as_str()).unwrap();
        assert!(text("Cargo.toml").contains(&format!("hermet = {{ git = \"{HERMET_GIT}\", tag = \"{HERMET_TAG}\" }}\n")) && !text("Cargo.toml").contains("features"));
        // (The notes for agents say that a site can have a folder of Markdown: that is true of every site)
        assert!(!written.iter().any(|(name, text)| name.starts_with("content/") || (*name != "AGENTS.md" && text.contains("markdown"))));
        assert_eq!(text("AGENTS.md"), crate::agents::notes());
        assert_eq!(next_steps(Some("my-site"), false).len(), 10);
    }

    /// A folder for one test, empty.
    fn temp(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("hermet-new-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn args(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| a.to_string()).collect()
    }

    /// Every file under `dir` with its text, by its path from `dir` with `/`, sorted. Folders are not listed: an empty
    /// one is told by `entries`.
    fn tree(dir: &Path) -> Vec<(String, String)> {
        fn walk(dir: &Path, under: &str, out: &mut Vec<(String, String)>) {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                let name = format!("{under}{}", entry.file_name().to_string_lossy());
                if entry.file_type().unwrap().is_dir() {
                    walk(&entry.path(), &format!("{name}/"), out);
                } else {
                    out.push((name, fs::read_to_string(entry.path()).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, "", &mut out);
        out.sort();
        out
    }

    /// The names at the top of `dir`, sorted.
    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        names.sort();
        names
    }

    /// `hermet new .` (Issue #419): the project is written in the current folder, named after it, and is file for file
    /// the project `hermet new <that name>` writes. What the folder holds already (`.git/`, a file of the owner's)
    /// stays as it is. The steps printed do not send the owner into a folder they are in.
    #[test]
    fn the_current_folder_gets_the_project_a_new_folder_of_its_name_gets() {
        let base = temp("here");
        for (kind, flags) in [("plain", &[][..]), ("markdown", &["--markdown"][..])] {
            // A new folder, as before
            let named = base.join(kind).join("named");
            fs::create_dir_all(&named).unwrap();
            let printed = create(&named, &args(&[&["my-site"], flags].concat())).unwrap();
            assert_eq!(printed[0], format!("Created my-site ({} files).", tree(&named.join("my-site")).len()));
            assert_eq!(printed.iter().filter(|line| *line == "  cd my-site").count(), 2, "{printed:?}");

            // The current folder, which a `git init` and a file of the owner's are in
            let here = base.join(kind).join("here").join("my-site");
            fs::create_dir_all(here.join(".git")).unwrap();
            fs::write(here.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
            fs::write(here.join("NOTES.txt"), "mine\n").unwrap();
            let printed = create(&here, &args(&[&["."], flags].concat())).unwrap();
            let mut written = tree(&here);
            let kept: Vec<(String, String)> = written.iter().filter(|(name, _)| name == ".git/HEAD" || name == "NOTES.txt").cloned().collect();
            assert_eq!(kept, [(".git/HEAD".to_string(), "ref: refs/heads/main\n".to_string()), ("NOTES.txt".to_string(), "mine\n".to_string())]);
            written.retain(|(name, _)| name != ".git/HEAD" && name != "NOTES.txt");
            assert_eq!(written, tree(&named.join("my-site")), "{kind}");
            assert!(written.iter().any(|(name, text)| name == "cloudflare.rs" && text.contains("Worker::new(\"my-site\")")));
            assert_eq!(printed[0], format!("Created the project my-site in the current folder ({} files).", written.len()));
            // The same steps, without the two lines that enter the folder
            let steps = |printed: &[String]| printed[1..].iter().filter(|line| !line.starts_with("  cd ")).cloned().collect::<Vec<_>>();
            assert!(!printed.iter().any(|line| line.contains("cd ")) && steps(&printed) == steps(&create(&base.join(kind), &args(&[&["my-site"], flags].concat())).unwrap()), "{printed:?}");
            assert!(printed.contains(&"  hermet check".to_string()) && printed.contains(&"  hermet dev".to_string()));
        }
        // `./` is the current folder too
        let slash = base.join("slash").join("my-site");
        fs::create_dir_all(&slash).unwrap();
        create(&slash, &args(&["./"])).unwrap();
        assert_eq!(tree(&slash), tree(&base.join("plain/named/my-site")));
        // A folder that exists is not written into by its name: the message names the form that does
        let e = create(&base.join("plain/named"), &args(&["my-site"])).unwrap_err();
        assert_eq!(e, "my-site already exists. To make the project in a folder that exists, run `hermet new .` in it");
        fs::remove_dir_all(&base).unwrap();
    }

    /// The current folder's name is the project's name, and is checked as a name given by hand is: a folder whose name
    /// cannot be one is told with what to do, and nothing is written in it.
    #[test]
    fn a_current_folder_whose_name_cannot_name_the_project_is_refused() {
        let base = temp("here-name");
        for (folder, why) in [("My Site", "the project name (My Site) must start with a lowercase letter"), ("match", "the project name (match) is a word of the Rust language"), ("worker", "the project name (worker) is the name of a crate the site uses")] {
            let here = base.join(folder);
            fs::create_dir_all(&here).unwrap();
            let e = create(&here, &args(&["."])).unwrap_err();
            assert!(e.starts_with(why) && e.ends_with("`hermet new .` names the project after the current folder: rename the folder, or make the project in a new one (hermet new my-site)"), "{e}");
            assert!(entries(&here).is_empty(), "{:?}", entries(&here));
        }
        // A folder without a name (the root of the file system)
        let root = base.ancestors().last().unwrap();
        let e = create(root, &args(&["."])).unwrap_err();
        assert!(e.starts_with("`hermet new .` names the project after the current folder, and ") && e.ends_with("hermet new my-site"), "{e}");
        fs::remove_dir_all(&base).unwrap();
    }

    /// Every path is looked at before the first file is written: a file of the project that is there already, also the
    /// last one of the list, stops the command with nothing written, and so does a file where a folder goes and a
    /// folder where a file goes. A second `hermet new .` in the same folder changes nothing.
    #[test]
    fn a_path_that_is_taken_stops_the_command_before_it_writes() {
        let base = temp("taken");
        let last = files("x", None).unwrap().last().unwrap().0;
        assert_eq!(last, "src/pages/about.html");

        // The last file of the list
        let here = base.join("late");
        fs::create_dir_all(here.join("src/pages")).unwrap();
        fs::create_dir_all(here.join(".git")).unwrap();
        fs::write(here.join(last), "mine\n").unwrap();
        let e = create(&here, &args(&["."])).unwrap_err();
        assert_eq!(
            e,
            format!(
                "hermet new only makes new files, and 1 of the paths it writes is taken in {}:\n  src/pages/about.html: exists, and would be overwritten\nNothing was written. Move it away, or make the project in a new folder (hermet new my-site)",
                here.display()
            )
        );
        assert_eq!(tree(&here), [("src/pages/about.html".to_string(), "mine\n".to_string())]);
        assert_eq!(entries(&here), [".git", "src"]);
        assert_eq!(entries(&here.join("src")), ["pages"]);

        // A file where the project has a folder (told once, not for each file under it), and a folder where it has a file
        let here = base.join("kinds");
        fs::create_dir_all(here.join("Cargo.toml")).unwrap();
        fs::write(here.join("src"), "mine\n").unwrap();
        fs::write(here.join(".gitignore"), "/mine\n").unwrap();
        let e = create(&here, &args(&["."])).unwrap_err();
        assert!(e.starts_with("hermet new only makes new files, and 3 of the paths it writes are taken in "), "{e}");
        assert!(e.contains(":\n  Cargo.toml: a folder, where the project has a file\n  .gitignore: exists, and would be overwritten\n  src: a file, where the project has a folder\nNothing was written. Move them away, "), "{e}");
        assert_eq!(entries(&here), [".gitignore", "Cargo.toml", "src"]);
        assert_eq!(fs::read_to_string(here.join(".gitignore")).unwrap(), "/mine\n");

        // The command a second time: every file is there, with what its owner wrote since
        let here = base.join("twice");
        fs::create_dir_all(&here).unwrap();
        create(&here, &args(&["."])).unwrap();
        fs::write(here.join("src/pages/home.html"), "<h1>Mine</h1>\n").unwrap();
        let before = tree(&here);
        let e = create(&here, &args(&["."])).unwrap_err();
        assert!(e.starts_with(&format!("hermet new only makes new files, and {} of the paths it writes are taken in ", before.len())), "{e}");
        assert!(e.contains("\n  src/pages/home.html: exists, and would be overwritten\n"), "{e}");
        assert_eq!(tree(&here), before);
        // With another set of files (--markdown), the files of both that are there are named, and nothing is added
        let e = create(&here, &args(&[".", "--markdown"])).unwrap_err();
        assert!(e.contains("\n  src/manifest.rs: exists, and would be overwritten\n") && !e.contains("content/"), "{e}");
        assert_eq!(tree(&here), before);
        fs::remove_dir_all(&base).unwrap();
    }

    /// A file is only ever made new: one that came to be there after the paths were looked at is an error, and keeps
    /// what it holds.
    #[test]
    fn a_file_is_made_new_or_not_at_all() {
        let base = temp("create-new");
        let file = base.join("a/b/file.txt");
        write_new(&file, "first\n").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "first\n");
        let failed = write_new(&file, "second\n").unwrap_err();
        assert!(matches!(&failed, Failed::Make(e) if e.kind() == std::io::ErrorKind::AlreadyExists), "{failed:?}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "first\n");
        fs::remove_dir_all(&base).unwrap();
    }

    /// When a file cannot be written after the paths were found free, the message says what is left behind: the files
    /// written before it, and the file itself when its writing stopped part of the way (a full disk).
    #[test]
    fn a_file_that_is_not_written_is_told_with_what_is_left_behind() {
        let full = || std::io::Error::new(std::io::ErrorKind::StorageFull, "no space left on device");
        assert_eq!(
            not_written("my-site/src/lib.rs", &Failed::Write(full()), &["Cargo.toml", "build.rs"]),
            "cannot write my-site/src/lib.rs: no space left on device. The file was made, and is there with a part of its text or none: remove it before you run the command again. Written before it, and still there: Cargo.toml, build.rs."
        );
        assert_eq!(not_written("my-site/Cargo.toml", &Failed::Write(full()), &[]), "cannot write my-site/Cargo.toml: no space left on device. The file was made, and is there with a part of its text or none: remove it before you run the command again.");
        // Writing that stops is told as such: the file was made before it
        struct Full;
        impl std::io::Write for Full {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(std::io::ErrorKind::StorageFull, "no space left on device"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        assert!(matches!(put(Full, "text"), Err(Failed::Write(_))));
        assert!(put(Vec::new(), "text").is_ok());
        // A file that was not made is not said to be there
        let taken = || std::io::Error::new(std::io::ErrorKind::AlreadyExists, "File exists");
        assert_eq!(not_written("src/lib.rs", &Failed::Make(taken()), &["Cargo.toml"]), "cannot make src/lib.rs: File exists. Written before it, and still there: Cargo.toml.");
        assert_eq!(not_written("Cargo.toml", &Failed::Make(taken()), &[]), "cannot make Cargo.toml: File exists.");
    }

    /// The folder of a new project is made by the command or not at all: one that is there when it is made (it came
    /// to be there after it was looked for) is an error, and nothing is put in it. The folders above it are made.
    #[test]
    fn the_folder_of_a_new_project_is_made_by_the_command_alone() {
        let base = temp("new-folder");
        let dir = base.join("a/b/my-site");
        new_folder(&dir).unwrap();
        assert!(dir.is_dir());
        fs::write(dir.join("theirs.txt"), "theirs\n").unwrap();
        assert_eq!(new_folder(&dir).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(tree(&dir), [("theirs.txt".to_string(), "theirs\n".to_string())]);
        // In a folder that is not there yet, as `hermet new a/b/my-site` names it
        let printed = create(&base, &args(&["c/d/my-site"])).unwrap();
        assert!(printed[0].starts_with("Created c/d/my-site (") && base.join("c/d/my-site/Cargo.toml").is_file());
        fs::remove_dir_all(&base).unwrap();
    }

    /// A symbolic link at a path the project writes, or above one, stops the command: a file would be written where
    /// the link leads, outside the folder. Nothing is written there or in the folder.
    #[cfg(unix)]
    #[test]
    fn a_symbolic_link_in_the_way_stops_the_command() {
        let base = temp("links");
        let (here, outside) = (base.join("site"), base.join("outside"));
        fs::create_dir_all(&here).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("file"), "theirs\n").unwrap();
        // A folder of the project that leads elsewhere, a file that leads to a file, and a file that leads nowhere
        std::os::unix::fs::symlink(&outside, here.join("src")).unwrap();
        std::os::unix::fs::symlink(outside.join("file"), here.join("build.rs")).unwrap();
        std::os::unix::fs::symlink(outside.join("none"), here.join("AGENTS.md")).unwrap();
        let e = create(&here, &args(&["."])).unwrap_err();
        assert!(e.starts_with("hermet new only makes new files, and 3 of the paths it writes are taken in "), "{e}");
        assert!(e.contains(":\n  build.rs: a symbolic link\n  AGENTS.md: a symbolic link\n  src: a symbolic link, and the files under it would be written where it leads\nNothing was written."), "{e}");
        assert_eq!(entries(&here), ["AGENTS.md", "build.rs", "src"]);
        assert_eq!(tree(&outside), [("file".to_string(), "theirs\n".to_string())]);
        // A name that is a link is taken, for a new folder too: also one that leads nowhere
        std::os::unix::fs::symlink(base.join("none"), base.join("dangling")).unwrap();
        assert!(create(&base, &args(&["dangling"])).unwrap_err().starts_with("dangling already exists"));
        assert!(!base.join("none").exists());
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn the_project_name_becomes_the_worker_name() {
        let text = CLOUDFLARE_RS.replace(TEMPLATE_NAME, "my-site");
        assert!(text.contains("Worker::new(\"my-site\")") && !text.contains(TEMPLATE_NAME), "{text}");
        assert_eq!(CLOUDFLARE_RS.matches(TEMPLATE_NAME).count(), 1);
    }

    #[test]
    fn scaffold_layout_uses_distinct_per_page_titles() {
        let generated = files("demo", None).unwrap();
        let file = |path: &str| generated.iter().find(|(p, _)| *p == path).map(|(_, body)| body.as_str()).unwrap();

        let components_mod = file("src/components/mod.rs");
        assert!(components_mod.contains("title: String,"), "{components_mod}");
        assert!(components_mod.contains("pub fn layout<V: Template>(title: impl Into<String>) -> impl Fn(PageMain<V>) -> Layout + 'static"), "{components_mod}");

        let layout_html = file("src/components/layout.html");
        assert!(layout_html.contains("<title>{title}</title>"), "{layout_html}");
        assert!(!layout_html.contains("{name}") && !layout_html.contains("<title>demo</title>"), "{layout_html}");

        let manifest = file("src/manifest.rs");
        assert!(manifest.contains(r#".page(Page::at("/", home::load).layout(layout("Home | demo")).until_deploy())"#), "{manifest}");
        assert!(manifest.contains(r#".page(Page::at("/about", hermet::html!("pages/about.html")).layout(layout("About | demo")).prerender())"#), "{manifest}");
        assert!(!manifest.contains("{name}"), "{manifest}");

        // The page's Load and the Server Island take a context, as a new site's code is the first a site's owner reads
        let home = file("src/pages/home.rs");
        assert!(home.contains("use hermet::{context, Markup, Result};") && home.contains("pub async fn load(_ctx: context::BundledPage) -> Result<Option<HomeView>>"), "{home}");
        let visit = file("src/components/visit.rs");
        assert!(visit.contains("use hermet::{context, Result};") && visit.contains("pub async fn render(_ctx: context::ServerIsland) -> Result<VisitView>"), "{visit}");
        for (name, text) in [("home.rs", &home), ("visit.rs", &visit)] {
            assert!(!["RouteParams", "GetDeps", "Session", "Shared"].iter().any(|old| text.contains(old)), "{name}: {text}");
        }
    }
}
