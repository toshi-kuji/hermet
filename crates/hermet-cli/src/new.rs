//! `hermet new <project>`: generates a minimal Hermet project.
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
    let dir = Path::new(project);
    let name = dir.file_name().and_then(|n| n.to_str()).ok_or("cannot read the project name")?;
    check_name(name)?;
    if dir.exists() {
        return Err(format!("{} already exists", dir.display()));
    }
    let files = if markdown { markdown_files(name, hermet_path.as_deref())? } else { files(name, hermet_path.as_deref())? };
    for (file, body) in &files {
        let to = dir.join(file);
        fs::create_dir_all(to.parent().unwrap()).and_then(|_| fs::write(&to, body)).map_err(|e| format!("cannot write {}: {e}", to.display()))?;
    }
    println!("Created {} ({} files).", dir.display(), files.len());
    for line in next_steps(&dir.display().to_string(), markdown) {
        println!("{line}");
    }
    Ok(ExitCode::SUCCESS)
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
/// says where the pages are.
fn next_steps(dir: &str, markdown: bool) -> Vec<String> {
    let mut steps = next_steps_of(dir);
    if markdown {
        steps.push("The pages are the Markdown files in content/: content/about.md says how to add a page and how to change the look.".to_string());
    }
    steps
}

fn next_steps_of(dir: &str) -> Vec<String> {
    vec![
        "Check it (no Rust compilation, no API calls):".to_string(),
        format!("  cd {dir}"),
        "  hermet check".to_string(),
        "Run it locally (the first run takes a few minutes: it installs worker-build, downloads workerd, about 45 MB, to the cache folder, and compiles the site for the Worker and for this machine):".to_string(),
        format!("  cd {dir}"),
        "  hermet dev".to_string(),
        "Deploy it (needs CLOUDFLARE_API_TOKEN; the account comes from CLOUDFLARE_ACCOUNT_ID or cloudflare.rs):".to_string(),
        "  hermet deploy".to_string(),
        "The Worker's name and what it connects to are in cloudflare.rs.".to_string(),
        "AGENTS.md has notes for AI coding agents that work on the site (hermet agents prints them again).".to_string(),
    ]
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
        assert!(next_steps("x", false).contains(&"  hermet dev".to_string()));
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
        assert!(next_steps("my-docs", true).last().unwrap().contains("content/about.md") && next_steps("my-docs", true)[..10] == next_steps("my-docs", false)[..]);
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
        assert_eq!(next_steps("my-site", false).len(), 10);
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
