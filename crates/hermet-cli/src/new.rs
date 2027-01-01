//! `hermet new <project>`: generates a Hermet project, in a new folder of that name, or in the current folder with
//! `hermet new .` (Issue #419), which then names the project ([`create`]). No file that exists is written over.
//!
//! Without `--template`, the project is the smallest site that runs: one page at `/` that says "Hello, Hermet!", with
//! what an owner (or an AI coding agent) starts a site from, and nothing to take out first ([`files`]). It has the Gate
//! and Shared Renderer entrypoints, the manifest, the page (a Rust file and its HTML), the shared layout, the CSS of the whole
//! site, the render program, the configuration in Rust (`cloudflare.rs`, taken into `build.rs`), and the notes for AI
//! coding agents (`AGENTS.md`, crate::agents). It has no second page, no Client or Server Island, no folder of Markdown
//! and no language: what shows those is a template.
//!
//! `--template <name>` (Issue #415) starts from one of [`TEMPLATES`] instead: other files, written once. The project
//! keeps nothing of the choice, and is a Hermet project like any other afterwards.
//!
//! A freshly generated project passes `hermet check` and `hermet check --deploy`. The Gate and Shared Renderer cache settings,
//! `main` and the public directory are Hermet's to write. The configuration has the one mode `default`; how to split
//! modes and where to deploy from (CI or by hand) is up to the site.

use std::{io, path::Path, process::ExitCode};

use cap_fs_ext::DirExt;
use cap_std::{
    ambient_authority,
    fs::{Dir, OpenOptions},
};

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
    Tag {
        git: &'static str,
        tag: &'static str,
    },
    /// `{ git = "…", rev = "…" }`
    Rev {
        git: &'static str,
        rev: &'static str,
    },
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
    [
        (
            &["hermet", "hermet-build", "hermet-config"],
            Source::Tag {
                git: HERMET_GIT,
                tag: HERMET_TAG,
            },
        ),
        (
            &["worker"],
            Source::Rev {
                git: WORKER_GIT,
                rev: WORKER_REV,
            },
        ),
    ]
}

/// The source of one of the dependencies of [`sources`].
fn source(krate: &str) -> Source {
    sources()
        .into_iter()
        .find(|(names, _)| names.contains(&krate))
        .map(|(_, source)| source)
        .expect("a dependency hermet new writes")
}

/// An inline table of a dependency with `features = […]` as its last key (`hermet new --template docs` turns on a
/// feature of the `hermet` crate). Without features, the table as it is.
fn with_features(table: &str, features: &[&str]) -> String {
    if features.is_empty() {
        return table.to_string();
    }
    let list = features
        .iter()
        .map(|f| format!("{f:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{}, features = [{list}] }}",
        table.trim_end_matches('}').trim_end()
    )
}

/// The `Cargo.toml` of a new site. With `hermet_path`, the three crates of Hermet are taken from that checkout.
pub(crate) fn cargo_toml(name: &str, hermet_path: Option<&str>) -> Result<String, String> {
    cargo_toml_with(name, hermet_path, &[])
}

/// [`cargo_toml`], with `features` of the `hermet` crate turned on.
pub(crate) fn cargo_toml_with(
    name: &str,
    hermet_path: Option<&str>,
    features: &[&str],
) -> Result<String, String> {
    let hermet = |krate: &str| match hermet_path {
        // A relative path is taken relative to the current directory, not the generated project, and written as an absolute path
        Some(p) => {
            let base = crate::canonical(Path::new(p))
                .map_err(|e| format!("cannot read --hermet-path ({p}): {e}"))?;
            let at = base.join("crates").join(krate);
            if !at.join("Cargo.toml").is_file() {
                return Err(format!("no crates/{krate} in {}", base.display()));
            }
            Ok(format!("{{ path = {:?} }}", at.to_string_lossy()))
        }
        None => Ok(source(krate).written()),
    };
    Ok(CARGO_TOML
        .replace("{name}", name)
        .replace("{hermet}", &with_features(&hermet("hermet")?, features))
        .replace("{hermet_build}", &hermet("hermet-build")?)
        .replace("{hermet_config}", &hermet("hermet-config")?)
        .replace("{worker}", &source("worker").written()))
}

/// The configuration of a new site. A real Rust file, so that the test can evaluate it; the Worker name in it stands for
/// the project's.
const CLOUDFLARE_RS: &str = include_str!("../templates/cloudflare.rs");
/// The Worker name written in [`CLOUDFLARE_RS`].
const TEMPLATE_NAME: &str = "hermet-new-project";

pub(crate) fn run(args: &[String]) -> Result<ExitCode, String> {
    for line in create(Path::new("."), args)? {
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
    let (mut project, mut hermet_path, mut template) = (None, None, None);
    let mut args = Args::new(args);
    while let Some(arg) = args.next() {
        match arg {
            "--hermet-path" => hermet_path = Some(args.value("--hermet-path")?.to_string()),
            "--template" if template.is_some() => {
                return Err(
                    "new: --template is given twice: a project starts from one template"
                        .to_string(),
                )
            }
            "--template" => {
                template = Some(
                    args.value("--template")
                        .map_err(|e| format!("{e}. {}", templates_listed()))?,
                )
            }
            a if a.starts_with("--") => return Err(format!("new: unknown argument: {a}")),
            a if project.is_none() => project = Some(a),
            a => return Err(format!("new: unexpected argument: {a}")),
        }
    }
    // A name that is no template stops here, before a path is looked at
    let template = match template {
        Some(name) => Some(
            TEMPLATES
                .iter()
                .find(|template| template.name == name)
                .ok_or_else(|| {
                    format!(
                        "new: there is no template named {name}. {}",
                        templates_listed()
                    )
                })?,
        ),
        None => None,
    };
    let project = project.ok_or("missing project name")?;
    // `.` (and `./`): the current folder itself. Any other path is a folder to make, as before
    let current = !project.is_empty()
        && Path::new(project)
            .components()
            .all(|part| part == std::path::Component::CurDir);
    // Use the current folder's path for its name and messages only. Open "." itself for the work.
    let dir = if current && here == Path::new(".") {
        std::env::current_dir().map_err(|e| format!("cannot read the current folder: {e}"))?
    } else if current {
        here.to_path_buf()
    } else {
        here.join(project)
    };
    let name = if current {
        let name = dir.file_name().and_then(|n| n.to_str()).ok_or_else(|| {
            format!("`hermet new .` names the project after the current folder, and {} has no name it can read. Make the project in a new folder instead: hermet new my-site", dir.display())
        })?;
        check_name(name).map_err(|e| format!("{e}. `hermet new .` names the project after the current folder: rename the folder, or make the project in a new one (hermet new my-site)"))?;
        name
    } else {
        let name = Path::new(project)
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("cannot read the project name")?;
        check_name(name)?;
        name
    };
    let files = match template {
        Some(template) => (template.files)(name, hermet_path.as_deref())?,
        None => files(name, hermet_path.as_deref())?,
    };
    let root = if current {
        Dir::open_ambient_dir(here, ambient_authority())
            .map_err(|e| format!("cannot open {}: {e}", dir.display()))?
    } else {
        new_folder(&dir).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => format!("{project} already exists. To make the project in a folder that exists, run `hermet new .` in it"),
            _ => format!("cannot make the folder {project}: {e}"),
        })?
    };
    let found = in_the_way(&root, files.iter().map(|(file, _)| *file));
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
    for (index, (file, body)) in files.iter().enumerate() {
        let to = dir.join(file);
        let written: Vec<&str> = files[..index].iter().map(|(file, _)| *file).collect();
        write_new(&root, file, body)
            .map_err(|failed| not_written(&to.display().to_string(), &failed, &written))?;
    }
    let mut printed = vec![if current {
        format!(
            "Created the project {name} in the current folder ({} files).",
            files.len()
        )
    } else {
        format!("Created {project} ({} files).", files.len())
    }];
    printed.extend(next_steps((!current).then_some(project), template));
    Ok(printed)
}

/// A starting point `hermet new --template <name>` writes in place of the smallest site.
pub(crate) struct Template {
    pub(crate) name: &'static str,
    /// The files, by their paths in the project, for a project of that name
    files: fn(&str, Option<&str>) -> Result<Vec<(&'static str, String)>, String>,
    /// One more line after the steps `hermet new` prints: where to start in this project
    first: &'static str,
}

/// The templates, in the order `hermet new --help` lists them (`crate::help` says what each one is).
pub(crate) const TEMPLATES: [Template; 4] = [
    Template {
        name: "blog",
        files: blog_files,
        first: "The posts are the Markdown files in content/blog/, and src/pages/post.rs puts each one into src/pages/post.html: add a post, or change the words of the links there.",
    },
    Template {
        name: "docs",
        files: docs_files,
        first: "The pages are the Markdown files in content/: content/about.md says how to add a page and how to change the look.",
    },
    Template {
        name: "i18n",
        files: i18n_files,
        first: "The pages are the Markdown files in content/en/ and content/ja/, and the words around them are in src/lang.rs: change a Japanese word there, or translate content/en/translate.md.",
    },
    Template {
        name: "todo",
        files: todo_files,
        first: "The list is the Client Island src/components/todo.html, with its HTML, CSS and JavaScript: change how a task that is done looks, or what adding a task does.",
    },
];

/// The names of the templates, for a message about a name that is not one.
fn templates_listed() -> String {
    format!(
        "The templates: {} (hermet new --help says what each one is)",
        TEMPLATES
            .iter()
            .map(|template| template.name)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// What stops the files of a project from being written under `dir` as new files, one line for each path: a file that
/// is there already (it would be overwritten), a file where a folder of the project goes, and a symbolic link at a
/// file's path or above it (the write would go where the link leads). Empty when every file can be made new. What
/// else is in the folder (`.git/`, a README) is not looked at, and is left as it is.
fn in_the_way<'a>(dir: &Dir, files: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut tell = |line: String| {
        if !found.contains(&line) {
            found.push(line);
        }
    };
    for file in files {
        let parts: Vec<&str> = file.split('/').collect();
        let mut at = std::path::PathBuf::new();
        for (depth, part) in parts.iter().enumerate() {
            at.push(part);
            let shown = parts[..=depth].join("/");
            let last = depth + 1 == parts.len();
            match dir.symlink_metadata(&at) {
                // Nothing there: the file, or the folder and what is under it, is made new
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(e) => {
                    tell(format!("{shown}: cannot be read: {e}"));
                    break;
                }
                Ok(meta) if meta.file_type().is_symlink() => {
                    tell(format!(
                        "{shown}: a symbolic link{}",
                        if last {
                            ""
                        } else {
                            ", and the files under it would be written where it leads"
                        }
                    ));
                    break;
                }
                Ok(meta) if last => tell(format!(
                    "{shown}: {}",
                    if meta.is_dir() {
                        "a folder, where the project has a file"
                    } else {
                        "exists, and would be overwritten"
                    }
                )),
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
fn new_folder(dir: &Path) -> io::Result<Dir> {
    let name = dir.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let mut parent = dir.parent().ok_or(io::ErrorKind::InvalidInput)?;
    // The user chooses the existing parent. From that point on, work one name at a time from an open folder.
    let mut missing = vec![name];
    let mut at = loop {
        match Dir::open_ambient_dir(parent, ambient_authority()) {
            Ok(at) => break at,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                missing.push(parent.file_name().ok_or(e)?);
                parent = parent.parent().ok_or(io::ErrorKind::InvalidInput)?;
            }
            Err(e) => return Err(e),
        }
    };
    for part in missing.into_iter().rev() {
        at.create_dir(part)?;
        at = at.open_dir_nofollow(part)?;
    }
    Ok(at)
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
fn write_new(root: &Dir, path: &str, body: &str) -> Result<(), Failed> {
    // The earlier check is for the list of conflicts. It cannot tell us what is here at the time of the write.
    let mut parts = Path::new(path).components();
    let Some(std::path::Component::Normal(file)) = parts.next_back() else {
        return Err(Failed::Make(io::ErrorKind::InvalidInput.into()));
    };
    let mut parent = root;
    let mut opened;
    for part in parts {
        let std::path::Component::Normal(name) = part else {
            return Err(Failed::Make(io::ErrorKind::InvalidInput.into()));
        };
        opened = match parent.open_dir_nofollow(name) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                parent.create_dir(name).map_err(Failed::Make)?;
                parent.open_dir_nofollow(name)
            }
            result => result,
        }
        .map_err(Failed::Make)?;
        parent = &opened;
    }
    let file = parent
        .open_with(file, OpenOptions::new().write(true).create_new(true))
        .map_err(Failed::Make)?;
    put(file, body)
}

/// Writes the text of a file that was just made. From here on, a failure leaves the file there.
fn put(mut file: impl std::io::Write, body: &str) -> Result<(), Failed> {
    file.write_all(body.as_bytes()).map_err(Failed::Write)
}

/// The message when a file of the project could not be written, after the paths were found free: what stopped it,
/// and what the command leaves behind, which is the owner's to remove. A file whose writing stopped is there too.
fn not_written(to: &str, failed: &Failed, written: &[&str]) -> String {
    let before = if written.is_empty() {
        String::new()
    } else {
        format!(
            " Written before it, and still there: {}.",
            written.join(", ")
        )
    };
    match failed {
        Failed::Make(e) => format!("cannot make {to}: {e}.{before}"),
        Failed::Write(e) => format!("cannot write {to}: {e}. The file was made, and is there with a part of its text or none: remove it before you run the command again.{before}"),
    }
}

/// The files of a new site, by their paths in it: the smallest site that runs. `AGENTS.md` holds the notes for AI
/// coding agents (crate::agents), the same text `hermet agents` prints.
pub(crate) fn files(
    name: &str,
    hermet_path: Option<&str>,
) -> Result<Vec<(&'static str, String)>, String> {
    Ok(vec![
        ("Cargo.toml", cargo_toml(name, hermet_path)?),
        ("cloudflare.rs", CLOUDFLARE_RS.replace(TEMPLATE_NAME, name)),
        ("build.rs", BUILD_RS.to_string()),
        (".gitignore", GITIGNORE.to_string()),
        ("AGENTS.md", crate::agents::notes()),
        ("src/lib.rs", LIB_RS.to_string()),
        ("src/bin/render.rs", RENDER_RS.to_string()),
        ("src/manifest.rs", manifest(MANIFEST_RS, name)),
        ("src/global.css", GLOBAL_CSS.to_string()),
        ("src/components/mod.rs", COMPONENTS_MOD_RS.to_string()),
        ("src/components/layout.html", LAYOUT_HTML.to_string()),
        ("src/pages/mod.rs", PAGES_MOD_RS.to_string()),
        ("src/pages/home.rs", HOME_RS.to_string()),
        ("src/pages/home.html", HOME_HTML.to_string()),
    ])
}

/// `src/manifest.rs` with the line of the home page, laid out as `cargo fmt` does for a name of this length: a chain of
/// calls over 60 characters has each call on a line of its own.
fn manifest(text: &str, name: &str) -> String {
    let page = format!(r#"Page::at("/", home::load).layout(layout("{name}")).prerender()"#);
    let line = if page.len() <= 60 {
        format!(".page({page})")
    } else {
        format!(
            r#".page(
            Page::at("/", home::load)
                .layout(layout("{name}"))
                .prerender(),
        )"#
        )
    };
    text.replace("{home_page}", &line)
}

/// The files of the template `blog` (Issue #415), by their paths in it.
///
/// The site without a template, and a blog beside its home page: the folder `content/blog/` (an index and two posts),
/// served at `/blog/` with a page function of the site's own (`src/pages/post.rs`, with its HTML), which adds the
/// links to the pages before and after. The home page links to the blog. Every other file is the one the site
/// without a template has, so what is said of that site holds here too.
pub(crate) fn blog_files(
    name: &str,
    hermet_path: Option<&str>,
) -> Result<Vec<(&'static str, String)>, String> {
    let mut files = files(name, hermet_path)?;
    for (path, text) in [
        (
            "Cargo.toml",
            cargo_toml_with(name, hermet_path, &["markdown"])?,
        ),
        ("src/manifest.rs", manifest(BLOG_MANIFEST_RS, name)),
        ("src/pages/mod.rs", BLOG_PAGES_MOD_RS.to_string()),
        ("src/pages/home.html", BLOG_HOME_HTML.to_string()),
    ] {
        files
            .iter_mut()
            .find(|(file, _)| *file == path)
            .expect("a file of the site without a template")
            .1 = text;
    }
    files.extend([
        ("src/pages/post.rs", BLOG_POST_RS.to_string()),
        ("src/pages/post.html", BLOG_POST_HTML.to_string()),
        ("src/pages/post_link.html", BLOG_POST_LINK_HTML.to_string()),
        ("content/blog/index.md", BLOG_INDEX_MD.to_string()),
        ("content/blog/first-post.md", BLOG_FIRST_POST_MD.to_string()),
        (
            "content/blog/second-post.md",
            BLOG_SECOND_POST_MD.to_string(),
        ),
    ]);
    Ok(files)
}

/// The files of the template `docs` (Issues #348 and #415), by their paths in it.
///
/// The site has the pages of one folder, `content/`, served at `/` with Hermet's standard page
/// (`hermet::markdown::page`), and no other page: no template, no component and no page function of its own. What
/// stays of the site without a template is what every site has: the two entrypoints, the render program, the manifest
/// and the configuration. The folder holds Markdown alone, without a `style.css` or a `layout.html`: the look is the
/// standard one until the owner adds a file. `AGENTS.md` has the notes of every site, and after them what is true of
/// this one ([`MARKDOWN_AGENTS`]): outside the two lines of the notes, so that `hermet update` leaves it as it is.
pub(crate) fn docs_files(
    name: &str,
    hermet_path: Option<&str>,
) -> Result<Vec<(&'static str, String)>, String> {
    Ok(vec![
        (
            "Cargo.toml",
            cargo_toml_with(name, hermet_path, &["markdown"])?,
        ),
        ("cloudflare.rs", CLOUDFLARE_RS.replace(TEMPLATE_NAME, name)),
        ("build.rs", BUILD_RS.to_string()),
        (".gitignore", GITIGNORE.to_string()),
        (
            "AGENTS.md",
            format!("{}{MARKDOWN_AGENTS}", crate::agents::notes()),
        ),
        ("src/lib.rs", MARKDOWN_LIB_RS.to_string()),
        ("src/bin/render.rs", MARKDOWN_RENDER_RS.to_string()),
        ("src/manifest.rs", MARKDOWN_MANIFEST_RS.to_string()),
        (
            "content/index.md",
            MARKDOWN_INDEX_MD.replace("{name}", name),
        ),
        ("content/about.md", MARKDOWN_ABOUT_MD.to_string()),
    ])
}

/// The files of the template `i18n` (Issue #415), by their paths in it.
///
/// A site in English and Japanese, small enough to read in one sitting. The languages are declared in `src/lang.rs`
/// (English is the default and has no prefix, Japanese is at `/ja/…`), with the words of the site's own HTML in each.
/// The pages are one folder of Markdown, `content/`, with a folder for each language: two pages are in both, and one
/// article is in English only, so that the site shows what a missing translation does. A page function of the site's
/// own (`src/pages/article.rs`, with its HTML) writes the list of pages, the links to the pages before and after and
/// the link to the same page in the other language, each in the page's language. The site has the CSS of the site
/// without a template, and no page that is not from the folder.
pub(crate) fn i18n_files(
    name: &str,
    hermet_path: Option<&str>,
) -> Result<Vec<(&'static str, String)>, String> {
    Ok(vec![
        (
            "Cargo.toml",
            cargo_toml_with(name, hermet_path, &["markdown", "locales"])?,
        ),
        ("cloudflare.rs", CLOUDFLARE_RS.replace(TEMPLATE_NAME, name)),
        ("build.rs", BUILD_RS.to_string()),
        (".gitignore", GITIGNORE.to_string()),
        ("AGENTS.md", crate::agents::notes()),
        ("src/lib.rs", I18N_LIB_RS.to_string()),
        ("src/bin/render.rs", I18N_RENDER_RS.to_string()),
        ("src/manifest.rs", I18N_MANIFEST_RS.to_string()),
        ("src/lang.rs", I18N_LANG_RS.to_string()),
        ("src/global.css", GLOBAL_CSS.to_string()),
        ("src/pages/mod.rs", I18N_PAGES_MOD_RS.to_string()),
        ("src/pages/article.rs", I18N_ARTICLE_RS.to_string()),
        ("src/pages/article.html", I18N_ARTICLE_HTML.to_string()),
        (
            "src/pages/article_link.html",
            I18N_ARTICLE_LINK_HTML.to_string(),
        ),
        (
            "src/pages/article_current.html",
            I18N_ARTICLE_CURRENT_HTML.to_string(),
        ),
        (
            "src/pages/article_language.html",
            I18N_ARTICLE_LANGUAGE_HTML.to_string(),
        ),
        ("content/en/index.md", I18N_EN_INDEX_MD.to_string()),
        (
            "content/en/two-languages.md",
            I18N_EN_TWO_LANGUAGES_MD.to_string(),
        ),
        ("content/en/translate.md", I18N_EN_TRANSLATE_MD.to_string()),
        ("content/ja/index.md", I18N_JA_INDEX_MD.to_string()),
        (
            "content/ja/two-languages.md",
            I18N_JA_TWO_LANGUAGES_MD.to_string(),
        ),
    ])
}

/// The files of the template `todo` (Issue #415), by their paths in it.
///
/// The site without a template, with a list of tasks on its page: a Client Island (`src/components/todo.html`) to add
/// a task and to mark it done. The list is kept in the page's memory, and the page says that a reload clears it:
/// nothing is sent to the Worker, and the site has no database. Every other file is the one the site without a
/// template has.
pub(crate) fn todo_files(
    name: &str,
    hermet_path: Option<&str>,
) -> Result<Vec<(&'static str, String)>, String> {
    let mut files = files(name, hermet_path)?;
    for (path, text) in [
        ("src/components/mod.rs", TODO_COMPONENTS_MOD_RS),
        ("src/pages/home.rs", TODO_HOME_RS),
        ("src/pages/home.html", TODO_HOME_HTML),
    ] {
        files
            .iter_mut()
            .find(|(file, _)| *file == path)
            .expect("a file of the site without a template")
            .1 = text.to_string();
    }
    files.push(("src/components/todo.html", TODO_HTML.to_string()));
    Ok(files)
}

/// What to do next, as printed. `hermet dev` builds the one mode `default` and serves it with workerd (the test
/// follows the lines under "Run it locally" as they are and fetches `/`). The last line says where to start: the
/// page to change, or what the template says of itself. `dir` is the folder that was made, or `None` when the project
/// is in the current one.
fn next_steps(dir: Option<&str>, template: Option<&Template>) -> Vec<String> {
    let mut steps = next_steps_of(dir);
    steps.push(
        template
            .map_or(FIRST, |template| template.first)
            .to_string(),
    );
    steps
}

/// Where to start in the site without a template.
const FIRST: &str = "The page is src/pages/home.html, with its values in src/pages/home.rs: change it and save, and hermet dev shows the new page.";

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
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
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
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use",
    "where", "while", "abstract", "become", "box", "do", "final", "macro", "override", "priv",
    "try", "typeof", "unsized", "virtual", "yield",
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

/// Gate: cache disabled. Runs on every request handled by the Worker.
#[event(fetch)]
async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
}

/// Shared Renderer: cache enabled. Returns only HTML that can be shared.
#[event(fetch, entrypoint = "SharedRenderer")]
async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::shared_renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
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

const MANIFEST_RS: &str = r#"//! The manifest: what the site serves (pages, forms, APIs), and for each page when its HTML is made.

use hermet::{App, Page};

use crate::{components::layout, pages::home};

pub fn app() -> App {
    App::new(hermet::generated!())
        // The home page. `home::load` (src/pages/home.rs) makes what src/pages/home.html shows, and `.layout(…)` puts
        // the page into the shared layout (src/components/layout.html) with its <title>.
        // `.prerender()`: `hermet build` writes the HTML to a file, and Cloudflare serves the file.
        // For a page the Worker renders when it is asked for, write `.until_deploy()` (kept until the next deploy) or
        // `.cache(…)` (kept for a time) in its place.
        // The next page, a form or an API is one more line of this chain: `.page(…)`, `.form(…)`, `.api(…)`
        {home_page}
}
"#;

/// `src/global.css`: the look of the first page, and the place of the site's own rules.
const GLOBAL_CSS: &str = r#"/* The CSS of the whole site: rules for elements, colors, and classes that two or more files use.
   The CSS of one page or one component goes in a <style> in its HTML file, and applies to that file alone. */
body {
  margin: 0;
  font: 1rem/1.6 system-ui, sans-serif;
  color: #1f2328;
  background: #fbfbfa;
}
main {
  max-width: 36rem;
  margin: 0 auto;
  padding: 5rem 1.5rem;
}
h1 {
  margin: 0 0 1rem;
  font-size: 2.5rem;
  line-height: 1.15;
}
a {
  color: #0b57d0;
}
code {
  padding: 0.1em 0.35em;
  border-radius: 0.25rem;
  background: #ecedef;
  font-size: 0.9em;
}
@media (prefers-color-scheme: dark) {
  body {
    color: #e6e8eb;
    background: #15171a;
  }
  a {
    color: #8ab4f8;
  }
  code {
    background: #2a2d31;
  }
}
"#;

const COMPONENTS_MOD_RS: &str = r#"//! What pages share: the type of each component, bound to its HTML in this folder. Today that is the layout.

use hermet::{PageMain, PageMarkup, Template};

/// The shared layout: the document (`<head>`, `<body>`) that every page's HTML goes into.
/// `title` is the document's `<title>`, and `main` is the page's HTML, already rendered.
pub struct Layout {
    title: String,
    main: PageMarkup,
}
hermet::template!(Layout, "components/layout.html");

/// Puts a page into the layout with the given `<title>`. The manifest passes `layout("…")` to `.layout(…)`.
pub fn layout<V: Template>(title: impl Into<String>) -> impl Fn(PageMain<V>) -> Layout + 'static {
    let title = title.into();
    move |main: PageMain<V>| Layout {
        title: title.clone(),
        main: main.into_markup(),
    }
}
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
</body>
</html>
"#;

const PAGES_MOD_RS: &str = "//! The pages' Rust files, one line for each.\n\npub mod home;\n";

const HOME_RS: &str = r#"//! The home page: what `home.html` shows (the view), and `load`, which makes it.
//! The manifest (src/manifest.rs) registers `load` at `/`.

use hermet::{context, Result};

/// One field for each `{…}` of `home.html`.
pub struct HomeView {
    name: &'static str,
}
// Binds the type to its HTML: a `{…}` without a field, or a field without a `{…}`, stops the build
hermet::template!(HomeView, "pages/home.html");

/// Makes the page. `context::BundledPage` is for a page that reads only what is deployed with the code: `ctx.params()`
/// gives the parts of the path, and nothing else. To read a database, take `context::Page` (it has `ctx.shared()`
/// too), and choose `.cache(…)` for the page in the manifest.
/// `Ok(None)` would be a 404: for a page whose path has a part (`/posts/{id}`) and nothing by that name.
pub async fn load(_ctx: context::BundledPage) -> Result<Option<HomeView>> {
    Ok(Some(HomeView { name: "Hermet" }))
}
"#;

const HOME_HTML: &str = r#"<h1>Hello, {name}!</h1>
<p>Edit <code>src/pages/home.html</code> to get started. The name in the heading comes from <code>src/pages/home.rs</code>.</p>
<p><a href="https://hermet.build/guide">Read the guide</a></p>
"#;

/// `src/manifest.rs` of the template `blog`: the home page, and the folder of the blog with the site's own page.
const BLOG_MANIFEST_RS: &str = r#"//! The manifest: what the site serves (pages, forms, APIs), and for each page when its HTML is made.

use hermet::{App, Page};

use crate::{
    components::layout,
    pages::{home, post},
};

pub fn app() -> App {
    App::new(hermet::generated!())
        // The home page. `home::load` (src/pages/home.rs) makes what src/pages/home.html shows, and `.layout(…)` puts
        // the page into the shared layout (src/components/layout.html) with its <title>.
        // `.prerender()`: `hermet build` writes the HTML to a file, and Cloudflare serves the file
        {home_page}
        // The blog. Each .md file of content/blog/ becomes a page when the site is built: content/blog/index.md is
        // /blog/, and content/blog/first-post.md is /blog/first-post/. `post::page` (src/pages/post.rs) puts each
        // file into src/pages/post.html.
        // The next page, a form or an API is one more line of this chain: `.page(…)`, `.form(…)`, `.api(…)`
        .markdown(hermet::markdown!("content/blog").at("/blog/"), post::page)
}
"#;

const BLOG_PAGES_MOD_RS: &str =
    "//! The pages' Rust files, one line for each.\n\npub mod home;\npub mod post;\n";

const BLOG_HOME_HTML: &str = r#"<h1>Hello, {name}!</h1>
<p>Edit <code>src/pages/home.html</code> to change this page. The blog is the folder of Markdown files <code>content/blog/</code>.</p>
<p><a href="/blog/">Read the blog</a> · <a href="https://hermet.build/guide">Read the guide</a></p>
"#;

/// `src/pages/post.rs`: the page function of the blog.
const BLOG_POST_RS: &str = r#"//! A page of the blog: what `post.html` shows, and `page`, which makes it from a Markdown file of `content/blog/`.
//! The manifest (src/manifest.rs) gives `page` to `.markdown(…)`, and `hermet build` calls it once for each file.

use hermet::{MarkdownEntry, MarkdownPage, Markup, TrustedHtml, Url};

/// One field for each `{…}` of `post.html`.
pub struct Post {
    title: String,
    /// The Markdown of the file, converted to HTML
    body: TrustedHtml,
    /// The links to the pages before and after
    turn: Markup,
}
hermet::template!(Post, "pages/post.html");

/// One of those links (`post_link.html`).
pub struct PostLink {
    label: &'static str,
    href: Url,
    title: String,
}
hermet::template!(PostLink, "pages/post_link.html");

pub fn page(page: &MarkdownPage) -> Post {
    // The pages of the folder are in the order of `order` at the top of each file: index.md, then the posts.
    // The words of the links are here: change "Next" to "Next article", and every page follows
    let link = |label, to: &MarkdownEntry| PostLink {
        label,
        href: Url::local(to.url()).expect("a page's URL is a path of the site"),
        title: to.title().to_string(),
    };
    let turn = [
        page.previous().map(|to| link("Previous", to)),
        page.next().map(|to| link("Next", to)),
    ];
    Post {
        title: page.title().to_string(),
        body: page.body(),
        turn: Markup::each(turn.into_iter().flatten()),
    }
}
"#;

/// `src/pages/post.html`: a whole document, as the shared layout is. The CSS of the site (`src/global.css`) applies.
const BLOG_POST_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
{hermet:head}
</head>
<body>
<a class="skip-link" href="#main-content">Skip to main content</a>
<header class="top">
<nav aria-label="Site"><a href="/">Home</a> · <a href="/blog/">Blog</a></nav>
</header>
<main class="main" id="main-content" tabindex="-1">
<article>
{body}
</article>
<nav class="turn" aria-label="Previous and next">{turn}</nav>
</main>
</body>
</html>
<style>
  .skip-link { position: fixed; top: 0; left: 0; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
  .skip-link:focus, .skip-link:focus-visible { top: 1rem; left: 1rem; z-index: 1000; width: auto; height: auto; padding: 0.5rem 1rem; overflow: visible; clip-path: none; border-radius: 0.25rem; background: #0b57d0; color: #ffffff; text-decoration: none; outline: 2px solid #1f2328; outline-offset: 2px; }
  .top { max-width: 36rem; margin: 0 auto; padding: 5rem 1.5rem 0; }
  .main { padding-top: 2rem; }
  .main:focus:not(:focus-visible) { outline: none; }
  .turn { display: flex; justify-content: space-between; gap: 1rem; margin-top: 3rem; }
  @media (prefers-color-scheme: dark) {
    .skip-link:focus, .skip-link:focus-visible { background: #8ab4f8; color: #15171a; outline-color: #e6e8eb; }
  }
</style>
"##;

const BLOG_POST_LINK_HTML: &str = "<a href=\"{href}\">{label}: {title}</a>\n";

const BLOG_INDEX_MD: &str = r#"+++
title = "Blog"
order = 0
+++

# Blog

- [A first post](first-post.md)
- [A second post](second-post.md)

Each post is a Markdown file in `content/blog/`. To add one, make a new file there and add it to this list.
"#;

const BLOG_FIRST_POST_MD: &str = r#"+++
title = "A first post"
order = 1
+++

# A first post

This post is the file `content/blog/first-post.md`. Change its text and save: `hermet dev` builds the site again and
shows the new page.
"#;

const BLOG_SECOND_POST_MD: &str = r#"+++
title = "A second post"
order = 2
+++

# A second post

`order` at the top of each file places the posts. The links to the posts before and after are made from the files,
by `src/pages/post.rs`.
"#;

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

/// Gate: cache disabled. Runs on every request handled by the Worker.
#[event(fetch)]
async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
}

/// Shared Renderer: cache enabled. Returns only HTML that can be shared.
#[event(fetch, entrypoint = "SharedRenderer")]
async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::shared_renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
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
const MARKDOWN_ABOUT_MD: &str = r##"+++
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

The classes Hermet writes are `md-skip-link` (the link to skip to the content), `md-nav` (the list of pages),
`md-content` (the content of the page) and `md-pagination` (the links to the pages before and after).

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
<a class="md-skip-link" href="#md-content">Skip to main content</a>
<header>{nav}</header>
<main id="md-content" class="md-content" tabindex="-1">{body}</main>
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
"##;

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

/// `src/lib.rs` of the template `i18n`: the two entrypoints, and the modules of the languages, the manifest and the page.
const I18N_LIB_RS: &str = r#"//! The two entrypoints of the Worker, and the site's Rust files.
//!
//! The pages of this site are the Markdown files in `content/`, each in the folder of its language: they are made when
//! the site is built, and Cloudflare serves them as files. The Worker answers what is not a file. Today it has nothing
//! of its own to answer; a page it renders, a form or an API is added in `src/manifest.rs`.
//!
//! This file is read twice: as the Worker's library (wasm32), and natively as a module of the render program
//! (`src/bin/render.rs`), which writes the pages. A module declared here that another file names with `crate::…` is
//! `pub mod`, so that the render program sees it too.

use worker::*;

pub mod lang;
pub mod manifest;
pub mod pages;

/// Gate: cache disabled. Runs on every request handled by the Worker.
#[event(fetch)]
async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
}

/// Shared Renderer: cache enabled. Returns only HTML that can be shared.
#[event(fetch, entrypoint = "SharedRenderer")]
async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::shared_renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
}
"#;

/// `src/bin/render.rs` of the template `i18n`.
const I18N_RENDER_RS: &str = r#"//! The render program. `hermet build` runs it on the build machine: it reads the folder of Markdown the manifest
//! declares (`content/`), converts each file of each language, checks it, and writes its page. The last line is the
//! whole program.

// The site, read from src/lib.rs as a module. (The Worker's library has no `rlib` to use here: see Cargo.toml.)
#[cfg(not(target_arch = "wasm32"))]
#[path = "../lib.rs"]
mod site;
// The site's modules at the root of this program too, so that `crate::lang` and `crate::pages` in the site's files
// mean the same here as in the Worker
#[cfg(not(target_arch = "wasm32"))]
use site::*;

hermet::render_main!(manifest::app);
"#;

/// `src/lang.rs`: the languages of the site, and the words of its own HTML in each. English is the default language
/// and has no prefix; Japanese is at `/ja/…`.
const I18N_LANG_RS: &str = r#"//! The site's languages, and the words of the site's own HTML in each of them.
//!
//! The default language has no prefix: English is at `/…`, and Japanese at `/ja/…`. To serve other languages, change
//! the variants here (`Fr` is French, at `/fr/…`), give each `match` below its words, and name the folders of
//! `content/` after the languages' tags (`content/fr/`).

#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
pub enum Lang {
    #[locale(default)]
    En,
    Ja,
}

/// The words. Each `match` names every language and has no `_ =>` arm: a language added to `Lang` does not compile
/// until its words are written here. Hermet does not translate: the text of the pages is the Markdown of `content/`.
impl Lang {
    /// The language's own name: the text of the link to a page in it.
    pub fn name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Ja => "日本語",
        }
    }

    /// The text of the skip link to the main content.
    pub fn skip_to_content(self) -> &'static str {
        match self {
            Lang::En => "Skip to main content",
            Lang::Ja => "本文へスキップ",
        }
    }

    /// The name of the list of pages, for a screen reader (`aria-label`).
    pub fn pages(self) -> &'static str {
        match self {
            Lang::En => "Pages",
            Lang::Ja => "ページ一覧",
        }
    }

    /// The name of the links to the articles before and after, for a screen reader.
    pub fn turn(self) -> &'static str {
        match self {
            Lang::En => "Previous and next article",
            Lang::Ja => "前後の記事",
        }
    }

    /// The link to the article before this one.
    pub fn previous_article(self, title: &str) -> String {
        match self {
            Lang::En => format!("Previous article: {title}"),
            Lang::Ja => format!("前の記事：{title}"),
        }
    }

    /// The link to the article after this one.
    pub fn next_article(self, title: &str) -> String {
        match self {
            Lang::En => format!("Next article: {title}"),
            Lang::Ja => format!("次の記事：{title}"),
        }
    }
}
"#;

/// `src/manifest.rs` of the template `i18n`: the languages, and the one folder, with the site's own page.
const I18N_MANIFEST_RS: &str = r#"//! The manifest: the site's languages, and what the site serves. Today that is one folder of Markdown.

use hermet::App;

use crate::{lang::Lang, pages::article};

pub fn app() -> App<Lang> {
    App::new(hermet::generated!())
        // The languages of `Lang` (src/lang.rs): English at /…, Japanese at /ja/…
        .locales()
        // Each .md file of content/ becomes a page when the site is built, in the language of its folder:
        // content/en/index.md is /, and content/ja/index.md is /ja/. The file at the same path in the other folder
        // is its translation. `article::page` (src/pages/article.rs) puts each file into src/pages/article.html.
        // A page the Worker renders, a form or an API is added to this chain: `.page(…)`, `.form(…)`, `.api(…)`
        .markdown(hermet::markdown!("content").at("/"), article::page)
}
"#;

const I18N_PAGES_MOD_RS: &str =
    "//! The pages' Rust files, one line for each.\n\npub mod article;\n";

/// `src/pages/article.rs`: the page function of the template `i18n`. It reads the page's language, and takes the words
/// from `src/lang.rs`.
const I18N_ARTICLE_RS: &str = r#"//! A page of the site: what `article.html` shows, and `page`, which makes it from a Markdown file of `content/`.
//! The manifest (src/manifest.rs) gives `page` to `.markdown(…)`, and `hermet build` calls it once for each file of
//! each language. The links are made here, at build time: the Worker keeps nothing of them.

use hermet::{MarkdownEntry, MarkdownPage, Markup, TrustedHtml, Url};

use crate::lang::Lang;

/// One field for each `{…}` of `article.html`.
pub struct Article {
    title: String,
    /// The skip link to the main content
    skip_label: &'static str,
    /// The pages of this page's language, under their name for a screen reader
    pages_label: &'static str,
    pages: Markup,
    /// The same page in the other languages
    languages: Markup,
    /// The Markdown of the file, converted to HTML
    body: TrustedHtml,
    /// The articles before and after, under their name for a screen reader
    turn_label: &'static str,
    turn: Markup,
}
hermet::template!(Article, "pages/article.html");

/// A link to a page of the same language (`article_link.html`).
pub struct Link {
    href: Url,
    text: String,
}
hermet::template!(Link, "pages/article_link.html");

/// The link to the current page in the list of pages (`article_current.html`).
pub struct CurrentLink {
    href: Url,
    text: String,
}
hermet::template!(CurrentLink, "pages/article_current.html");

/// A link to the same page in another language (`article_language.html`).
pub struct LanguageLink {
    href: Url,
    /// The language's tag (`ja`), for `lang` and `hreflang`
    tag: &'static str,
    name: &'static str,
}
hermet::template!(LanguageLink, "pages/article_language.html");

pub fn page(page: &MarkdownPage<Lang>) -> Article {
    // The language of the file's folder: `Lang::Ja` for content/ja/index.md. The words come from it (src/lang.rs)
    let lang = page.locale();
    let url = |url: &str| Url::local(url).expect("a page's URL is a path of the site");
    let link = |to: &MarkdownEntry, text: String| Link {
        href: url(to.url()),
        text,
    };
    // The pages of this language, in the order of `order` at the top of each file
    let pages = page.pages().iter().map(|to| {
        if to.url() == page.url() {
            Markup::of(&CurrentLink {
                href: url(to.url()),
                text: to.title().to_string(),
            })
        } else {
            Markup::of(&link(to, to.title().to_string()))
        }
    });
    // The other languages that have this page: `url_in` is `None` where the file is missing, and no link is written
    let languages = Lang::ALL
        .iter()
        .filter(|other| **other != lang)
        .filter_map(|other| {
            page.url_in(*other).map(|to| LanguageLink {
                href: url(to),
                tag: other.tag(),
                name: other.name(),
            })
        });
    // The pages before and after, in this language: each is a page, or `None` at an end
    let turn = [
        page.previous()
            .map(|to| link(to, lang.previous_article(to.title()))),
        page.next()
            .map(|to| link(to, lang.next_article(to.title()))),
    ];
    Article {
        title: page.title().to_string(),
        skip_label: lang.skip_to_content(),
        pages_label: lang.pages(),
        pages: Markup::each(pages),
        languages: Markup::each(languages),
        body: page.body(),
        turn_label: lang.turn(),
        turn: Markup::each(turn.into_iter().flatten()),
    }
}
"#;

/// `src/pages/article.html`: a whole document, in the language of the page (`{hermet:lang}`, `{hermet:dir}`). The CSS
/// of the site (`src/global.css`) applies.
const I18N_ARTICLE_HTML: &str = r##"<!doctype html>
<html lang="{hermet:lang}" dir="{hermet:dir}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
{hermet:head}
</head>
<body>
<a class="skip-link" href="#main-content">{skip_label}</a>
<header class="top">
<nav class="pages" aria-label="{pages_label}">{pages}</nav>
<div class="languages">{languages}</div>
</header>
<main class="main" id="main-content" tabindex="-1">
<article>
{body}
</article>
<nav class="turn" aria-label="{turn_label}">{turn}</nav>
</main>
</body>
</html>
<style>
  .skip-link { position: fixed; top: 0; left: 0; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
  .skip-link:focus, .skip-link:focus-visible { top: 1rem; left: 1rem; z-index: 1000; width: auto; height: auto; padding: 0.5rem 1rem; overflow: visible; clip-path: none; border-radius: 0.25rem; background: #0b57d0; color: #ffffff; text-decoration: none; outline: 2px solid #1f2328; outline-offset: 2px; }
  .top { display: flex; justify-content: space-between; gap: 1rem; max-width: 36rem; margin: 0 auto 1rem; padding: 5rem 1.5rem 0; }
  .pages { display: flex; flex-wrap: wrap; gap: 0 1rem; }
  .pages a[aria-current="page"] { font-weight: 700; color: inherit; }
  .languages { margin: 0; white-space: nowrap; }
  .main { padding-top: 2rem; }
  .main:focus:not(:focus-visible) { outline: none; }
  .turn { display: flex; justify-content: space-between; gap: 1rem; margin-top: 3rem; }
  @media (prefers-color-scheme: dark) {
    .skip-link:focus, .skip-link:focus-visible { background: #8ab4f8; color: #15171a; outline-color: #e6e8eb; }
  }
</style>
"##;

const I18N_ARTICLE_LINK_HTML: &str = "<a href=\"{href}\">{text}</a>\n";

const I18N_ARTICLE_CURRENT_HTML: &str = "<a href=\"{href}\" aria-current=\"page\">{text}</a>\n";

/// The link to the same page in another language: `lang` says which language its text is in, and `hreflang` which
/// language it leads to.
const I18N_ARTICLE_LANGUAGE_HTML: &str =
    "<a href=\"{href}\" lang=\"{tag}\" hreflang=\"{tag}\">{name}</a>\n";

/// `content/en/index.md`: the first page in English, at `/`.
const I18N_EN_INDEX_MD: &str = r#"+++
title = "Home"
order = 0
+++

# Hello, Hermet!

This site is in English and Japanese. This page is the file `content/en/index.md`, and its Japanese translation is
`content/ja/index.md`, at [/ja/](/ja/).

- [How this site is in two languages](two-languages.md)
- [Translate an article](translate.md)
"#;

/// `content/en/two-languages.md`: where the text, the words and the languages are.
const I18N_EN_TWO_LANGUAGES_MD: &str = r#"+++
title = "How this site is in two languages"
order = 1
+++

# How this site is in two languages

Each page is a Markdown file in the folder of its language: `content/en/` for English, `content/ja/` for Japanese.
The file at the same path in the other folder is its translation, and the link to the other language at the top of
the page is made from it.

The words around the text are not in the Markdown: "Next article" and the names of the lists are in `src/lang.rs`,
one for each language. Change a word there, and every page of that language follows.

The languages themselves are declared in `src/lang.rs` too. English is the default language, so its pages have no
prefix (`/two-languages/`), and the Japanese pages are under `/ja/`.
"#;

/// `content/en/translate.md`: an article in English only. It says what a page missing in a language does, and how to
/// translate it. The build warns about it, as the article says.
const I18N_EN_TRANSLATE_MD: &str = r#"+++
title = "Translate an article"
order = 2
+++

# Translate an article

This article is in English only: there is no `content/ja/translate.md`. So this page has no link to Japanese, the
Japanese pages do not list it, and `/ja/translate/` is a 404. `hermet build` says so in a warning, which names this
file and the language it is missing in.

To translate it, copy this file to `content/ja/translate.md` and write it in Japanese. At the next build the warning
is gone, `/ja/translate/` is a page, and the two pages link to each other.
"#;

/// `content/ja/index.md`: the first page in Japanese, at `/ja/`. It links to the one article Japanese has.
const I18N_JA_INDEX_MD: &str = r#"+++
title = "ホーム"
order = 0
+++

# こんにちは、Hermet！

このサイトには英語と日本語のページがあります。このページは `content/ja/index.md` というファイルです。英語のページは
`content/en/index.md` で、[/](/) で開けます。

- [このサイトを2つの言語で作るしくみ](two-languages.md)
"#;

/// `content/ja/two-languages.md`: the translation of `content/en/two-languages.md`.
const I18N_JA_TWO_LANGUAGES_MD: &str = r#"+++
title = "このサイトを2つの言語で作るしくみ"
order = 1
+++

# このサイトを2つの言語で作るしくみ

ページは、言語ごとのフォルダに置いた Markdown ファイルです。英語は `content/en/`、日本語は `content/ja/` に置きます。
もう一方のフォルダの同じパスにあるファイルが、そのページの翻訳です。ページの上にある、もう一方の言語へのリンクは、
このファイルの対応から作られます。

本文のまわりの言葉は Markdown には書きません。「次の記事」やリストの名前は `src/lang.rs` に、言語ごとに書いてあります。
そこで言葉を変えると、その言語のすべてのページに反映されます。

サイトの言語そのものも `src/lang.rs` で宣言しています。英語が既定の言語なので、英語のページの URL には接頭辞が付かず
（`/two-languages/`）、日本語のページは `/ja/` の下に置かれます。
"#;

/// `src/components/mod.rs` of the template `todo`: the layout, and the type of the list of tasks.
const TODO_COMPONENTS_MOD_RS: &str = r#"//! What pages share: the type of each component, bound to its HTML in this folder. Today that is the layout and the list of tasks.

use hermet::{PageMain, PageMarkup, Template};

/// The shared layout: the document (`<head>`, `<body>`) that every page's HTML goes into.
/// `title` is the document's `<title>`, and `main` is the page's HTML, already rendered.
pub struct Layout {
    title: String,
    main: PageMarkup,
}
hermet::template!(Layout, "components/layout.html");

/// Puts a page into the layout with the given `<title>`. The manifest passes `layout("…")` to `.layout(…)`.
pub fn layout<V: Template>(title: impl Into<String>) -> impl Fn(PageMain<V>) -> Layout + 'static {
    let title = title.into();
    move |main: PageMain<V>| Layout {
        title: title.clone(),
        main: main.into_markup(),
    }
}

/// The list of tasks (`todo.html`): a Client Island. Its work is the `<script>` of its HTML file, which runs in the
/// browser, so the type has no field and no `.rs` of its own. A page puts it in with `Markup::of(&TodoList {})`.
pub struct TodoList {}
hermet::template!(TodoList, "components/todo.html");
"#;

/// `src/components/todo.html`: the list of tasks, a Client Island. Its HTML, its CSS and its JavaScript are this one
/// file. Adding a task copies the `<template>`; a task is marked done by its checkbox, and the CSS strikes it through.
const TODO_HTML: &str = r#"<x-todo class="todo">
  <form>
    <label>New task <input name="task" required maxlength="80" autocomplete="off" disabled></label>
    <button disabled>Add</button>
  </form>
  <p class="sr-only" role="status" aria-live="polite" aria-atomic="true"></p>
  <ul aria-label="Tasks"></ul>
  <template>
    <li><label><input type="checkbox"> <span class="task"></span></label></li>
  </template>
</x-todo>
<style>
  .todo { display: block; --todo-muted: #59636e; }
  .todo form { display: flex; align-items: end; gap: 0.5rem; }
  .todo ul { padding: 0; list-style: none; }
  .todo .sr-only { position: fixed; top: 0; left: 0; width: 1px; height: 1px; margin: 0; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
  /* A task that is done: its checkbox is checked */
  .todo :checked + .task { text-decoration: line-through; color: var(--todo-muted); }
  /* A long task without a space is wrapped, not wider than the page */
  .todo .task { overflow-wrap: anywhere; }
  @media (prefers-color-scheme: dark) {
    .todo { --todo-muted: #9198a1; }
  }
</style>
<script type="module">
// The list is kept in the page and nowhere else: a reload starts again from the HTML above, with no task.
customElements.define("x-todo", class extends HTMLElement {
  connectedCallback() {
    if (this.dataset.ready) return;
    this.dataset.ready = "true";
    const form = this.querySelector("form"), list = this.querySelector("ul"), template = this.querySelector("template"), status = this.querySelector('[role="status"]');
    // Add a task: a copy of the <template>, with what was typed. textContent writes it as text, never as HTML
    form.addEventListener("submit", (event) => {
      event.preventDefault();
      const text = form.elements.task.value.trim();
      if (!text) return;
      const item = template.content.firstElementChild.cloneNode(true);
      item.querySelector("span").textContent = text;
      list.append(item);
      const count = list.children.length;
      status.textContent = `Added ${text}. ${count} ${count === 1 ? "task" : "tasks"}.`;
      form.reset();
    });
    // The field and the button are disabled in the HTML: a form that this script does not listen to yet would send the
    // task to the Worker, in the URL. Now that it listens, enable them
    for (const control of form.elements) control.disabled = false;
    // Mark a task done: the checkbox does it, and the CSS above strikes the task through. No JavaScript is needed
  }
});
</script>
"#;

/// `src/pages/home.rs` of the template `todo`: the page puts the list in as `Markup`.
const TODO_HOME_RS: &str = r#"//! The home page: what `home.html` shows (the view), and `load`, which makes it.
//! The manifest (src/manifest.rs) registers `load` at `/`.

use hermet::{context, Markup, Result};

use crate::components::TodoList;

/// One field for each `{…}` of `home.html`.
pub struct HomeView {
    /// The list of tasks: the Client Island `src/components/todo.html`, rendered into the page
    todo: Markup,
}
// Binds the type to its HTML: a `{…}` without a field, or a field without a `{…}`, stops the build
hermet::template!(HomeView, "pages/home.html");

/// Makes the page. The list starts empty for every visitor: the tasks are added in the browser, and are not sent to
/// the Worker.
pub async fn load(_ctx: context::BundledPage) -> Result<Option<HomeView>> {
    Ok(Some(HomeView {
        todo: Markup::of(&TodoList {}),
    }))
}
"#;

/// `src/pages/home.html` of the template `todo`: it says where the list is kept, and names the file to change.
const TODO_HOME_HTML: &str = r#"<h1>Tasks</h1>
<p>Add a task, and tick it when it is done. The list is kept in memory, in this page: reloading the page clears it.</p>
{todo}
<p>The list is a Client Island: its HTML, CSS and JavaScript are the file <code>src/components/todo.html</code>. <a href="https://hermet.build/guide/client">Read the guide</a></p>
"#;

/// The template itself, as the Rust it is (for the test below).
#[cfg(test)]
#[path = "../templates/cloudflare.rs"]
mod template;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// The text without its spaces and line breaks, which depend on the length of the project's name.
    fn unspaced(text: &str) -> String {
        text.split_whitespace().collect()
    }

    /// The Rust files of a new site are as `cargo fmt` writes them, with every template: a site's first `cargo fmt`
    /// changes nothing. For names of up to 34 characters: with a longer one a line of `cloudflare.rs` passes 100.
    #[test]
    fn the_rust_files_of_a_new_site_are_formatted() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let makers = TEMPLATES.iter().map(|t| (t.name, t.files));
        let mut seen = std::collections::BTreeSet::new();
        for (template, make) in std::iter::once(("no template", files as _)).chain(makers) {
            for length in 1..=34 {
                for (path, text) in make(&"a".repeat(length), None).unwrap() {
                    if !path.ends_with(".rs") || !seen.insert(text.clone()) {
                        continue;
                    }
                    let mut rustfmt = Command::new("rustfmt")
                        .args(["--check", "--edition", "2021"])
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .spawn()
                        .expect("rustfmt runs (rustup component add rustfmt)");
                    let mut stdin = rustfmt.stdin.take().unwrap();
                    stdin.write_all(text.as_bytes()).unwrap();
                    drop(stdin);
                    let out = rustfmt.wait_with_output().unwrap();
                    // For code on stdin the exit code is 0 with a difference too: the difference is what it prints
                    assert!(
                        out.status.success() && out.stdout.is_empty(),
                        "{template}, a name of {length} characters, {path}:\n{}",
                        String::from_utf8_lossy(&out.stdout)
                    );
                }
            }
        }
    }

    /// What a new site deploys: its Worker, built by static generation (the home page is rendered at build time), with the Gate and Shared Renderer cache settings Hermet adds, no
    /// cron, and workers.dev on.
    #[test]
    fn the_template_deploys_one_worker_with_the_gate_and_shared_renderer_settings() {
        use hermet_build::target;
        let evaluated = hermet_config::evaluate(
            &hermet_config::Ctx::with_env("default", []),
            &template::site(),
        )
        .unwrap();
        let after = target::Resolved::from_config_json(&evaluated.to_json(), false).unwrap();
        assert_eq!(after.name.as_deref(), Some(TEMPLATE_NAME));
        assert!(
            target::diagnose_resolved(&after).is_empty(),
            "{:?}",
            target::diagnose_resolved(&after)
        );
        let metadata = after.upload_metadata("index.js", None);
        assert!(metadata.contains(r#""cache_options":{"cross_version_cache":true,"enabled":true}"#) && metadata.contains(r#"{"name":"HERMET_WORKER_VERSION","type":"version_metadata"}"#) && metadata.contains(r#""exports":{"SharedRenderer":{"cache":{"enabled":true},"type":"worker"},"default":{"cache":{"enabled":false},"type":"worker"}}"#), "{metadata}");
        assert_eq!(after.schedules_json().unwrap(), "[]");
        assert_eq!(
            after.addresses(None).json(),
            r#"{"enabled":true,"previews_enabled":true}"#
        );
        assert_eq!(after.main(), Some("build/index.js"));
        // Build::prerender(): the build is static generation, which builds the Worker and runs the render program
        assert!(matches!(
            target::build_command(&after.table),
            Ok(target::Build::Prerender)
        ));
        // Only `default` is defined: the steps printed name default's file
        assert_eq!(template::site().mode_names().unwrap(), ["default"]);
        assert!(next_steps(Some("x"), None).contains(&"  hermet dev".to_string()));
    }

    /// The project's name takes the place of the template's Worker name, and nothing of the template's name is left.
    /// The name is the name of the site's crate too, and the render program names that crate: a word of Rust, or the
    /// name of a crate the site uses, would make a site that does not build (found with `hermet new match` and
    /// `hermet new worker`, whose render programs did not compile). Names that only hold such a word are fine.
    #[test]
    fn a_project_name_that_cannot_name_the_sites_crate_is_refused() {
        for name in ["match", "type", "async", "dyn", "try", "self", "crate"] {
            let e = super::check_name(name).unwrap_err();
            assert!(
                e.contains(&format!("({name}) is a word of the Rust language"))
                    && e.contains("Choose another name")
                    && e.contains("cloudflare.rs"),
                "{e}"
            );
        }
        for name in ["hermet", "worker", "std"] {
            let e = super::check_name(name).unwrap_err();
            assert!(
                e.contains(&format!("({name}) is the name of a crate the site uses"))
                    && e.contains("Choose another name"),
                "{e}"
            );
        }
        for name in [
            "my-site",
            "match-maker",
            "worker-1",
            "hermet-site",
            "types",
            "render",
            "core",
        ] {
            assert_eq!(super::check_name(name), Ok(()), "{name}");
        }
    }

    fn template(name: &str) -> &'static Template {
        TEMPLATES
            .iter()
            .find(|template| template.name == name)
            .unwrap()
    }

    /// `hermet new --template blog`: the site without a template, with a blog beside its home page. The files the two
    /// have in common are the same but for four: the feature in `Cargo.toml`, the folder in the manifest, the module of
    /// the blog's page, and a home page that links to the blog. The blog has an index and two posts, and a page function
    /// of the site's own with the words of the links to the pages before and after.
    #[test]
    fn the_blog_template_is_the_site_without_a_template_with_a_blog_beside_its_home_page() {
        let written = (template("blog").files)("my-blog", None).unwrap();
        let plain = files("my-blog", None).unwrap();
        let names: Vec<&str> = written.iter().map(|(name, _)| *name).collect();
        let added = [
            "src/pages/post.rs",
            "src/pages/post.html",
            "src/pages/post_link.html",
            "content/blog/index.md",
            "content/blog/first-post.md",
            "content/blog/second-post.md",
        ];
        assert_eq!(
            names,
            plain
                .iter()
                .map(|(name, _)| *name)
                .chain(added)
                .collect::<Vec<_>>()
        );
        let text = |name: &str| {
            written
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, text)| text.as_str())
                .unwrap()
        };
        let changed: Vec<&str> = plain
            .iter()
            .filter(|(name, plain)| text(name) != plain)
            .map(|(name, _)| *name)
            .collect();
        assert_eq!(
            changed,
            [
                "Cargo.toml",
                "src/manifest.rs",
                "src/pages/mod.rs",
                "src/pages/home.html"
            ]
        );

        assert_eq!(
            text("Cargo.toml"),
            cargo_toml_with("my-blog", None, &["markdown"]).unwrap()
        );
        // The home page as without a template, and after it the folder at /blog/ with the site's own page
        let manifest = text("src/manifest.rs");
        assert!(
            unspaced(manifest).contains(
                r#".page(Page::at("/",home::load).layout(layout("my-blog")).prerender()"#
            ) && manifest.contains(
                ".markdown(hermet::markdown!(\"content/blog\").at(\"/blog/\"), post::page)"
            ),
            "{manifest}"
        );
        assert!(
            text("src/pages/mod.rs").contains("pub mod home;")
                && text("src/pages/mod.rs").contains("pub mod post;")
        );
        // The home page: the greeting with the field of home.rs, the file to change, the blog and the guide
        let home = text("src/pages/home.html");
        assert!(
            home.contains("<h1>Hello, {name}!</h1>")
                && home.contains("<code>src/pages/home.html</code>")
                && home.contains("<a href=\"/blog/\">")
                && home.contains("<a href=\"https://hermet.build/guide\">"),
            "{home}"
        );
        // The page of the blog: a whole document with the body and the links, and the words of the links in the Rust
        let (post, html) = (text("src/pages/post.rs"), text("src/pages/post.html"));
        assert!(
            post.contains("pub fn page(page: &MarkdownPage) -> Post")
                && post.contains("link(\"Previous\", to)")
                && post.contains("link(\"Next\", to)")
                && post.contains("change \"Next\" to \"Next article\""),
            "{post}"
        );
        assert!(
            html.starts_with("<!doctype html>")
                && html.contains("{hermet:head}")
                && html.contains("<title>{title}</title>")
                && html.contains("{body}")
                && html.contains("{turn}")
                && html.contains("<a href=\"/blog/\">"),
            "{html}"
        );
        assert!(html.contains("<body>\n<a class=\"skip-link\" href=\"#main-content\">Skip to main content</a>\n<header class=\"top\">\n<nav aria-label=\"Site\"><a href=\"/\">Home</a> · <a href=\"/blog/\">Blog</a></nav>\n</header>\n<main class=\"main\" id=\"main-content\" tabindex=\"-1\">\n"), "{html}");
        assert!(
            html.contains(".skip-link")
                && html.contains(".top {")
                && html.contains(".main:focus:not(:focus-visible)"),
            "{html}"
        );
        let css = text("src/global.css");
        assert!(
            !css.contains(".skip-link")
                && !css.contains("body > header")
                && !css.contains("aria-current"),
            "{css}"
        );
        assert_eq!(
            text("src/pages/post_link.html"),
            "<a href=\"{href}\">{label}: {title}</a>\n"
        );
        // The index comes first and links to each post by its file; the posts follow in their order
        let index = text("content/blog/index.md");
        assert!(
            index.contains("order = 0")
                && index.contains("](first-post.md)")
                && index.contains("](second-post.md)"),
            "{index}"
        );
        assert!(
            text("content/blog/first-post.md").contains("order = 1")
                && text("content/blog/second-post.md").contains("order = 2")
        );
        // Every file of the site a file names is a file of the site
        for (name, body) in &written {
            for path in body
                .split(|c: char| !(c.is_alphanumeric() || "/._-".contains(c)))
                .filter(|word| {
                    (word.starts_with("src/") || word.starts_with("content/")) && word.contains('.')
                })
            {
                let path = path.trim_end_matches('.');
                assert!(
                    names.contains(&path),
                    "{name} names {path}, which the template does not write"
                );
            }
        }
        // The notes for agents are the ones of every site
        assert_eq!(text("AGENTS.md"), crate::agents::notes());
        assert!(next_steps(Some("my-blog"), Some(template("blog")))
            .last()
            .unwrap()
            .contains("content/blog/"));
    }

    /// `hermet new --template i18n`: a site in English and Japanese. The languages and the words of the site's own HTML
    /// are one file, with a `match` for each word that names both languages and has no `_` arm. The folder has a folder
    /// for each language: two pages are in both, and one article is in English only. The page function takes the
    /// page in the site's languages, and writes a link to another language only where the page is in it.
    #[test]
    fn the_i18n_template_is_a_folder_of_markdown_in_two_languages_with_its_words_in_each() {
        let written = (template("i18n").files)("my-guide", None).unwrap();
        let names: Vec<&str> = written.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            [
                "Cargo.toml",
                "cloudflare.rs",
                "build.rs",
                ".gitignore",
                "AGENTS.md",
                "src/lib.rs",
                "src/bin/render.rs",
                "src/manifest.rs",
                "src/lang.rs",
                "src/global.css",
                "src/pages/mod.rs",
                "src/pages/article.rs",
                "src/pages/article.html",
                "src/pages/article_link.html",
                "src/pages/article_current.html",
                "src/pages/article_language.html",
                "content/en/index.md",
                "content/en/two-languages.md",
                "content/en/translate.md",
                "content/ja/index.md",
                "content/ja/two-languages.md",
            ]
        );
        let text = |name: &str| {
            written
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, text)| text.as_str())
                .unwrap()
        };

        // Both features, and the rest of Cargo.toml as without a template
        assert_eq!(
            text("Cargo.toml").replace(", features = [\"markdown\", \"locales\"]", ""),
            cargo_toml("my-guide", None).unwrap()
        );
        assert!(
            text("cloudflare.rs").contains("Worker::new(\"my-guide\")")
                && text("cloudflare.rs").contains("Build::prerender()")
        );
        for module in ["pub mod lang;", "pub mod manifest;", "pub mod pages;"] {
            assert!(text("src/lib.rs").contains(module), "{module}");
        }
        // The languages: English is the default and no language has a prefix written for it, so English is at /… and
        // Japanese at /ja/…
        let lang = text("src/lang.rs");
        assert!(lang.contains("#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]\npub enum Lang {\n    #[locale(default)]\n    En,\n    Ja,\n}") && !lang.contains("prefix ="), "{lang}");
        // The words: every match names both languages, and none has an arm for the rest
        assert_eq!(lang.matches("match self {").count(), 6, "{lang}");
        assert!(
            lang.matches("Lang::En => ").count() == 6
                && lang.matches("Lang::Ja => ").count() == 6
                && !lang.contains("_ =>\n")
                && !lang.contains("\n            _ =>"),
            "{lang}"
        );
        for words in [
            "\"English\"",
            "\"日本語\"",
            "\"Skip to main content\"",
            "\"本文へスキップ\"",
            "\"Pages\"",
            "format!(\"Next article: {title}\")",
            "format!(\"次の記事：{title}\")",
            "format!(\"Previous article: {title}\")",
            "format!(\"前の記事：{title}\")",
        ] {
            assert!(lang.contains(words), "{words}");
        }
        // The manifest: the languages of the type, and the folder at / with the site's own page
        let manifest = text("src/manifest.rs");
        assert!(
            manifest.contains("pub fn app() -> App<Lang> {")
                && manifest.contains("        .locales()\n")
                && manifest
                    .contains(".markdown(hermet::markdown!(\"content\").at(\"/\"), article::page)"),
            "{manifest}"
        );
        // The page function: the page's language, the pages of that language, and the other languages that have the page
        let article = text("src/pages/article.rs");
        assert!(
            article.contains("pub fn page(page: &MarkdownPage<Lang>) -> Article {")
                && article.contains("let lang = page.locale();")
                && article.contains("page.url_in(*other)")
                && article.contains("page.pages()")
                && article.contains("page.previous()")
                && article.contains("page.next()"),
            "{article}"
        );
        assert!(
            article.contains("lang.next_article(to.title())")
                && article.contains("lang.previous_article(to.title())")
                && article.contains("skip_label: lang.skip_to_content()")
                && article.contains("pages_label: lang.pages()")
                && article.contains("turn_label: lang.turn()")
                && article.contains("to.url() == page.url()"),
            "{article}"
        );
        // The document says its language with Hermet's values, and names its lists in the page's language
        let html = text("src/pages/article.html");
        assert!(
            html.starts_with(
                "<!doctype html>\n<html lang=\"{hermet:lang}\" dir=\"{hermet:dir}\">\n"
            ) && html.contains("{hermet:head}")
                && html.contains("<title>{title}</title>"),
            "{html}"
        );
        assert!(html.contains("<body>\n<a class=\"skip-link\" href=\"#main-content\">{skip_label}</a>\n<header class=\"top\">\n") && html.contains("</header>\n<main class=\"main\" id=\"main-content\" tabindex=\"-1\">\n"), "{html}");
        assert!(
            html.contains(".skip-link")
                && html.contains(".pages a[aria-current=\"page\"]")
                && html.contains(".main:focus:not(:focus-visible)"),
            "{html}"
        );
        assert!(
            html.contains("aria-label=\"{pages_label}\">{pages}</nav>")
                && html.contains("{languages}")
                && html.contains("{body}")
                && html.contains("aria-label=\"{turn_label}\">{turn}</nav>"),
            "{html}"
        );
        assert_eq!(
            text("src/pages/article_link.html"),
            "<a href=\"{href}\">{text}</a>\n"
        );
        assert_eq!(
            text("src/pages/article_current.html"),
            "<a href=\"{href}\" aria-current=\"page\">{text}</a>\n"
        );
        assert_eq!(
            text("src/pages/article_language.html"),
            "<a href=\"{href}\" lang=\"{tag}\" hreflang=\"{tag}\">{name}</a>\n"
        );
        // The content: a file at the same path in both folders is one page in two languages. Each first page links to
        // the pages of its own language, by their files
        let both: Vec<&str> = names
            .iter()
            .filter_map(|name| name.strip_prefix("content/en/"))
            .filter(|file| names.contains(&format!("content/ja/{file}").as_str()))
            .collect();
        assert_eq!(both, ["index.md", "two-languages.md"]);
        assert!(!names.contains(&"content/ja/translate.md"));
        let (en, ja) = (text("content/en/index.md"), text("content/ja/index.md"));
        assert!(
            en.contains("# Hello, Hermet!")
                && en.contains("](two-languages.md)")
                && en.contains("](translate.md)")
                && en.contains("](/ja/)"),
            "{en}"
        );
        assert!(
            ja.contains("# こんにちは、Hermet！")
                && ja.contains("](two-languages.md)")
                && !ja.contains("translate.md")
                && ja.contains("](/)"),
            "{ja}"
        );
        for (file, order) in [("index.md", "order = 0"), ("two-languages.md", "order = 1")] {
            assert!(
                text(&format!("content/en/{file}")).contains(order)
                    && text(&format!("content/ja/{file}")).contains(order),
                "{file}"
            );
        }
        // The article in one language says which file is missing, and it is
        assert!(
            text("content/en/translate.md").contains("order = 2")
                && text("content/en/translate.md")
                    .contains("there is no `content/ja/translate.md`")
        );
        // Every file of the site a file names is a file of the site, but the one that is missing by design
        for (name, body) in written.iter().filter(|(name, _)| *name != "AGENTS.md") {
            for path in body
                .split(|c: char| !(c.is_ascii_alphanumeric() || "/._-".contains(c)))
                .filter(|word| {
                    (word.starts_with("src/") || word.starts_with("content/")) && word.contains('.')
                })
            {
                let path = path.trim_end_matches('.');
                assert!(
                    names.contains(&path) || path == "content/ja/translate.md",
                    "{name} names {path}, which the template does not write"
                );
            }
        }
        assert!(!written
            .iter()
            .any(|(_, text)| text.contains("{name}") && !text.contains("{name}</a>")));
        // The notes for agents are the ones of every site
        assert_eq!(text("AGENTS.md"), crate::agents::notes());
        let first = next_steps(Some("my-guide"), Some(template("i18n")))
            .last()
            .unwrap()
            .clone();
        assert!(
            first.contains("src/lang.rs")
                && first.contains("content/en/translate.md")
                && names.contains(&"src/lang.rs"),
            "{first}"
        );
    }

    /// `hermet new --template todo`: the site without a template, with a list of tasks on its page. The files the two
    /// have in common are the same but for three: the type of the component, and the page's two files. The list is one
    /// file, a Client Island with its HTML, its CSS and one script, and the page says that the list is kept in memory.
    #[test]
    fn the_todo_template_is_the_site_without_a_template_with_a_client_island_on_its_page() {
        let written = (template("todo").files)("my-list", None).unwrap();
        let plain = files("my-list", None).unwrap();
        let names: Vec<&str> = written.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            plain
                .iter()
                .map(|(name, _)| *name)
                .chain(["src/components/todo.html"])
                .collect::<Vec<_>>()
        );
        let text = |name: &str| {
            written
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, text)| text.as_str())
                .unwrap()
        };
        let changed: Vec<&str> = plain
            .iter()
            .filter(|(name, plain)| text(name) != plain)
            .map(|(name, _)| *name)
            .collect();
        assert_eq!(
            changed,
            [
                "src/components/mod.rs",
                "src/pages/home.rs",
                "src/pages/home.html"
            ]
        );

        // The component: its element, a form to add a task, a polite status region, the list, and the <template> a task is copied from
        let todo = text("src/components/todo.html");
        assert!(todo.starts_with("<x-todo class=\"todo\">\n") && todo.contains("<input name=\"task\" required maxlength=\"80\" autocomplete=\"off\" disabled>") && todo.contains("<button disabled>Add</button>") && todo.contains("<p class=\"sr-only\" role=\"status\" aria-live=\"polite\" aria-atomic=\"true\"></p>") && todo.contains("<ul aria-label=\"Tasks\"></ul>"), "{todo}");
        assert!(todo.contains("<template>\n    <li><label><input type=\"checkbox\"> <span class=\"task\"></span></label></li>\n  </template>"), "{todo}");
        // One script, which defines the element, copies the <template>, writes the task as text, and updates the status region
        assert_eq!(todo.matches("<script").count(), 1, "{todo}");
        assert!(
            todo.contains("<script type=\"module\">")
                && todo.contains("customElements.define(\"x-todo\"")
                && todo.contains("template.content.firstElementChild.cloneNode(true)")
                && todo.contains(".textContent = text")
                && todo.contains("this.querySelector('[role=\"status\"]')")
                && todo.contains("status.textContent =")
                && !todo.contains("innerHTML"),
            "{todo}"
        );
        // A task that is done uses explicit light/dark muted color tokens (no opacity dimming) in the CSS of the component
        assert!(!todo.contains("opacity: 0.6"), "{todo}");
        assert!(
            todo.contains("--todo-muted: #59636e;")
                && todo.contains("@media (prefers-color-scheme: dark)")
                && todo.contains("--todo-muted: #9198a1;"),
            "{todo}"
        );
        assert!(todo.contains(".todo :checked + .task { text-decoration: line-through; color: var(--todo-muted); }"), "{todo}");
        assert!(todo.contains(".todo .sr-only { position: fixed; top: 0; left: 0; width: 1px; height: 1px; margin: 0; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }"), "{todo}");
        assert!(
            todo.contains(".todo .task { overflow-wrap: anywhere; }"),
            "{todo}"
        );
        // Nothing is sent before the script listens: the form's controls are disabled in the HTML, and the script
        // enables them after it has added its listener
        let (listens, enables) = (
            todo.find("form.addEventListener(\"submit\"").unwrap(),
            todo.find("for (const control of form.elements) control.disabled = false;")
                .unwrap(),
        );
        assert!(listens < enables, "{todo}");
        // Nothing is stored or sent
        for absent in [
            "localStorage",
            "sessionStorage",
            "fetch(",
            "method=\"post\"",
            "action=",
        ] {
            assert!(!todo.contains(absent), "{absent}");
        }
        // The type has no field, and the page puts the component in as Markup
        let components = text("src/components/mod.rs");
        assert!(
            components.contains(
                "pub struct TodoList {}\nhermet::template!(TodoList, \"components/todo.html\");"
            ) && components.contains("hermet::template!(Layout, \"components/layout.html\");"),
            "{components}"
        );
        assert!(unspaced(text("src/pages/home.rs"))
            .contains("Ok(Some(HomeView{todo:Markup::of(&TodoList{})"));
        let home = text("src/pages/home.html");
        assert!(
            home.starts_with("<h1>Tasks</h1>\n")
                && home.contains("\n{todo}\n")
                && home.contains(
                    "The list is kept in memory, in this page: reloading the page clears it."
                )
                && home.contains("<code>src/components/todo.html</code>")
                && home.contains("<a href=\"https://hermet.build/guide/client\">"),
            "{home}"
        );
        // No feature, no database, no second page
        assert_eq!(text("Cargo.toml"), cargo_toml("my-list", None).unwrap());
        assert_eq!(
            text("src/manifest.rs"),
            super::manifest(MANIFEST_RS, "my-list")
        );
        assert_eq!(
            text("cloudflare.rs"),
            CLOUDFLARE_RS.replace(TEMPLATE_NAME, "my-list")
        );
        // Every file of the site a file names is a file of the site
        for (name, body) in written.iter().filter(|(name, _)| *name != "AGENTS.md") {
            for path in body
                .split(|c: char| !(c.is_ascii_alphanumeric() || "/._-".contains(c)))
                .filter(|word| word.starts_with("src/") && word.contains('.'))
            {
                assert!(
                    names.contains(&path.trim_end_matches('.')),
                    "{name} names {path}, which the template does not write"
                );
            }
        }
        assert_eq!(text("AGENTS.md"), crate::agents::notes());
        assert!(next_steps(Some("my-list"), Some(template("todo")))
            .last()
            .unwrap()
            .contains("src/components/todo.html"));
    }

    /// `hermet new --template docs`: the site has one folder of Markdown and nothing of the site without a template
    /// but what every site has. The folder holds Markdown alone. The `hermet` crate has the feature, in both forms of
    /// the dependency, and the notes for agents are the ones of every site, whole, with this site's lines after them.
    #[test]
    fn the_docs_template_has_one_folder_of_markdown_and_no_page_of_its_own() {
        let written = (template("docs").files)("my-docs", None).unwrap();
        let names: Vec<&str> = written.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            [
                "Cargo.toml",
                "cloudflare.rs",
                "build.rs",
                ".gitignore",
                "AGENTS.md",
                "src/lib.rs",
                "src/bin/render.rs",
                "src/manifest.rs",
                "content/index.md",
                "content/about.md"
            ]
        );
        let text = |name: &str| {
            written
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, text)| text.as_str())
                .unwrap()
        };

        // The feature, after the place the crate comes from; the two other crates of Hermet as without a template
        let cargo = text("Cargo.toml");
        assert!(cargo.contains(&format!("hermet = {{ git = \"{HERMET_GIT}\", tag = \"{HERMET_TAG}\", features = [\"markdown\"] }}\n")), "{cargo}");
        assert_eq!(
            cargo.replace(", features = [\"markdown\"]", ""),
            cargo_toml("my-docs", None).unwrap()
        );
        assert_eq!(
            with_features("{ path = \"/a b/crates/hermet\" }", &["markdown"]),
            "{ path = \"/a b/crates/hermet\", features = [\"markdown\"] }"
        );
        assert_eq!(with_features("{ path = \"/a\" }", &[]), "{ path = \"/a\" }");

        // The manifest gives the folder to the standard page at /, and the library has no module but the manifest
        assert!(text("src/manifest.rs").contains(
            ".markdown(hermet::markdown!(\"content\").at(\"/\"), hermet::markdown::page)"
        ));
        assert!(
            text("src/lib.rs").contains("pub mod manifest;")
                && !text("src/lib.rs").contains("pub mod pages")
                && !text("src/lib.rs").contains("pub mod components")
        );
        assert!(
            text("cloudflare.rs").contains("Worker::new(\"my-docs\")")
                && text("cloudflare.rs").contains("Build::prerender()")
        );
        // The first page has the project's name, and links to the second by its file
        assert!(
            text("content/index.md").contains("title = \"my-docs\"")
                && text("content/index.md").contains("# my-docs\n")
                && text("content/index.md").contains("](about.md)")
        );
        assert!(!written.iter().any(|(_, text)| text.contains("{name}")));
        // The second page names the two files the folder can have, and the folder has neither
        assert!(
            text("content/about.md").contains("`content/style.css`")
                && text("content/about.md").contains("`content/layout.html`")
        );

        // AGENTS.md: the notes as `hermet agents` prints them (hermet update finds them and their hash holds), and
        // then what is true of this site
        let agents = text("AGENTS.md");
        let notes = crate::agents::notes();
        assert!(
            agents.starts_with(&notes) && agents[notes.len()..].starts_with("\n## This site\n"),
            "{agents}"
        );
        assert!(
            agents[notes.len()..].contains("`content/`")
                && agents[notes.len()..].contains("served at `/`")
        );
        assert_eq!(crate::agents::find(agents).len(), 1);
        // The steps of every site, and then where to start in this one: a file the template wrote
        let (steps, plain) = (
            next_steps(Some("my-docs"), Some(template("docs"))),
            next_steps(Some("my-docs"), None),
        );
        assert!(
            steps.len() == 11 && steps[..10] == plain[..10] && steps[10] != plain[10],
            "{steps:?}"
        );
        assert!(steps[10].contains("content/about.md") && names.contains(&"content/about.md"));
    }

    /// Without a template (Issue #415), the site is the smallest one to start from: one page at `/` in a layout, the
    /// site's CSS, and what every site has. The page greets, names the file to change (a file of the project) and
    /// links to the guide. The site has no second page, no component but the layout, no island, no script, no Markdown
    /// and no feature of the `hermet` crate: those are shown by the templates and the examples.
    #[test]
    fn without_a_template_the_site_is_one_page_and_what_every_site_has() {
        let written = files("my-site", None).unwrap();
        let names: Vec<&str> = written.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            [
                "Cargo.toml",
                "cloudflare.rs",
                "build.rs",
                ".gitignore",
                "AGENTS.md",
                "src/lib.rs",
                "src/bin/render.rs",
                "src/manifest.rs",
                "src/global.css",
                "src/components/mod.rs",
                "src/components/layout.html",
                "src/pages/mod.rs",
                "src/pages/home.rs",
                "src/pages/home.html",
            ]
        );
        let text = |name: &str| {
            written
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, text)| text.as_str())
                .unwrap()
        };

        // The page: the greeting (its name comes from home.rs), the file to change, and the guide
        let home = text("src/pages/home.html");
        assert!(
            home.starts_with("<h1>Hello, {name}!</h1>\n")
                && text("src/pages/home.rs").contains("Ok(Some(HomeView { name: \"Hermet\" }))"),
            "{home}"
        );
        assert!(
            home.contains("Edit <code>src/pages/home.html</code> to get started.")
                && home.contains("<code>src/pages/home.rs</code>"),
            "{home}"
        );
        assert!(
            home.contains("<a href=\"https://hermet.build/guide\">Read the guide</a>"),
            "{home}"
        );
        // Every file a text of the project names is a file of the project
        for (name, body) in written.iter().filter(|(name, _)| *name != "AGENTS.md") {
            for path in body
                .split(|c: char| !(c.is_ascii_alphanumeric() || "/._-".contains(c)))
                .filter(|word| word.starts_with("src/") && word.contains('.'))
            {
                assert!(
                    names.contains(&path.trim_end_matches('.')),
                    "{name} names {path}, which the project does not have"
                );
            }
        }

        // One page, at /, and one line of the manifest for it
        let manifest = text("src/manifest.rs");
        assert_eq!(manifest.matches("\n        .").count(), 1, "{manifest}");
        assert!(
            unspaced(manifest).contains(
                r#".page(Page::at("/",home::load).layout(layout("my-site")).prerender()"#
            ),
            "{manifest}"
        );
        assert_eq!(text("src/pages/mod.rs").matches("mod ").count(), 1);
        assert_eq!(
            text("src/components/mod.rs")
                .matches("hermet::template!(")
                .count(),
            1
        );
        // Nothing of the features a template or an example shows: no island, no script, no form, no Markdown
        for (name, body) in written.iter().filter(|(name, _)| *name != "AGENTS.md") {
            for absent in [
                "<script",
                "hermet:client",
                "hermet:island",
                "<hermet-island",
                "island!",
                "<form",
                "markdown",
                "Locale",
                "/about",
                "counter",
            ] {
                assert!(!body.contains(absent), "{name} has {absent}");
            }
        }
        assert!(
            text("Cargo.toml").contains(&format!(
                "hermet = {{ git = \"{HERMET_GIT}\", tag = \"{HERMET_TAG}\" }}\n"
            )) && !text("Cargo.toml").contains("features")
        );
        assert!(!names.iter().any(|name| name.starts_with("content/")
            || name.starts_with("assets/")
            || name.starts_with("static/")
            || name.ends_with(".js")));
        // What every site has stays: the render program, in use (the page is rendered at build time), and the notes
        assert!(
            text("cloudflare.rs").contains("Build::prerender()")
                && text("src/bin/render.rs").contains("hermet::render_main!(manifest::app);")
        );
        assert_eq!(text("AGENTS.md"), crate::agents::notes());
        // The steps end with where to start
        let steps = next_steps(Some("my-site"), None);
        assert!(
            steps.len() == 11
                && steps[10] == FIRST
                && FIRST.contains("src/pages/home.html")
                && FIRST.contains("src/pages/home.rs"),
            "{steps:?}"
        );
    }

    /// `--template`: a name that is no template, a name left out, and the option given twice are told with the names
    /// there are, and nothing is written. The name is looked at before the folder is.
    #[test]
    fn a_template_that_does_not_exist_is_refused_before_a_file_is_written() {
        let base = temp("template");
        let names = TEMPLATES
            .iter()
            .map(|template| template.name)
            .collect::<Vec<_>>()
            .join(", ");
        let listed = format!("The templates: {names} (hermet new --help says what each one is)");
        assert_eq!(
            create(&base, &args(&["my-site", "--template", "shop"])).unwrap_err(),
            format!("new: there is no template named shop. {listed}")
        );
        assert_eq!(
            create(&base, &args(&[".", "--template", "Docs"])).unwrap_err(),
            format!("new: there is no template named Docs. {listed}")
        );
        assert_eq!(
            create(&base, &args(&["my-site", "--template"])).unwrap_err(),
            format!("missing value for --template. {listed}")
        );
        assert_eq!(
            create(
                &base,
                &args(&["my-site", "--template", "docs", "--template", "docs"])
            )
            .unwrap_err(),
            "new: --template is given twice: a project starts from one template"
        );
        // Also where the folder is taken: the name of the template is what is wrong first
        fs::create_dir_all(base.join("taken")).unwrap();
        assert!(create(&base, &args(&["taken", "--template", "shop"]))
            .unwrap_err()
            .starts_with("new: there is no template named shop."));
        assert_eq!(entries(&base), ["taken"]);
        assert!(entries(&base.join("taken")).is_empty());
        // Each template is written by its name, before or after the project's
        for template in &TEMPLATES {
            let dir = base.join(template.name);
            fs::create_dir_all(&dir).unwrap();
            let printed = create(&dir, &args(&["--template", template.name, "a"])).unwrap();
            assert_eq!(
                create(&dir, &args(&["b", "--template", template.name])).unwrap()[1..]
                    .join("\n")
                    .replace("cd b", "cd a"),
                printed[1..].join("\n")
            );
            let expected: Vec<(String, String)> = {
                let mut files: Vec<(String, String)> = (template.files)("a", None)
                    .unwrap()
                    .into_iter()
                    .map(|(name, text)| (name.to_string(), text))
                    .collect();
                files.sort();
                files
            };
            assert_eq!(tree(&dir.join("a")), expected);
            assert_eq!(printed.last().unwrap(), template.first);
        }
        fs::remove_dir_all(&base).unwrap();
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
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    }

    /// `hermet new .` (Issue #419): the project is written in the current folder, named after it, and is file for file
    /// the project `hermet new <that name>` writes. What the folder holds already (`.git/`, a file of the owner's)
    /// stays as it is. The steps printed do not send the owner into a folder they are in.
    #[test]
    fn the_current_folder_gets_the_project_a_new_folder_of_its_name_gets() {
        let base = temp("here");
        for (kind, flags) in [("plain", &[][..]), ("docs", &["--template", "docs"][..])] {
            // A new folder, as before
            let named = base.join(kind).join("named");
            fs::create_dir_all(&named).unwrap();
            let printed = create(&named, &args(&[&["my-site"], flags].concat())).unwrap();
            assert_eq!(
                printed[0],
                format!(
                    "Created my-site ({} files).",
                    tree(&named.join("my-site")).len()
                )
            );
            assert_eq!(
                printed
                    .iter()
                    .filter(|line| *line == "  cd my-site")
                    .count(),
                2,
                "{printed:?}"
            );

            // The current folder, which a `git init` and a file of the owner's are in
            let here = base.join(kind).join("here").join("my-site");
            fs::create_dir_all(here.join(".git")).unwrap();
            fs::write(here.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
            fs::write(here.join("NOTES.txt"), "mine\n").unwrap();
            let printed = create(&here, &args(&[&["."], flags].concat())).unwrap();
            let mut written = tree(&here);
            let kept: Vec<(String, String)> = written
                .iter()
                .filter(|(name, _)| name == ".git/HEAD" || name == "NOTES.txt")
                .cloned()
                .collect();
            assert_eq!(
                kept,
                [
                    (
                        ".git/HEAD".to_string(),
                        "ref: refs/heads/main\n".to_string()
                    ),
                    ("NOTES.txt".to_string(), "mine\n".to_string())
                ]
            );
            written.retain(|(name, _)| name != ".git/HEAD" && name != "NOTES.txt");
            assert_eq!(written, tree(&named.join("my-site")), "{kind}");
            assert!(written
                .iter()
                .any(|(name, text)| name == "cloudflare.rs"
                    && text.contains("Worker::new(\"my-site\")")));
            assert_eq!(
                printed[0],
                format!(
                    "Created the project my-site in the current folder ({} files).",
                    written.len()
                )
            );
            // The same steps, without the two lines that enter the folder
            let steps = |printed: &[String]| {
                printed[1..]
                    .iter()
                    .filter(|line| !line.starts_with("  cd "))
                    .cloned()
                    .collect::<Vec<_>>()
            };
            assert!(
                !printed.iter().any(|line| line.contains("cd "))
                    && steps(&printed)
                        == steps(
                            &create(&base.join(kind), &args(&[&["my-site"], flags].concat()))
                                .unwrap()
                        ),
                "{printed:?}"
            );
            assert!(
                printed.contains(&"  hermet check".to_string())
                    && printed.contains(&"  hermet dev".to_string())
            );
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
        for (folder, why) in [
            (
                "My Site",
                "the project name (My Site) must start with a lowercase letter",
            ),
            (
                "match",
                "the project name (match) is a word of the Rust language",
            ),
            (
                "worker",
                "the project name (worker) is the name of a crate the site uses",
            ),
        ] {
            let here = base.join(folder);
            fs::create_dir_all(&here).unwrap();
            let e = create(&here, &args(&["."])).unwrap_err();
            assert!(e.starts_with(why) && e.ends_with("`hermet new .` names the project after the current folder: rename the folder, or make the project in a new one (hermet new my-site)"), "{e}");
            assert!(entries(&here).is_empty(), "{:?}", entries(&here));
        }
        // A folder without a name (the root of the file system)
        let root = base.ancestors().last().unwrap();
        let e = create(root, &args(&["."])).unwrap_err();
        assert!(
            e.starts_with("`hermet new .` names the project after the current folder, and ")
                && e.ends_with("hermet new my-site"),
            "{e}"
        );
        fs::remove_dir_all(&base).unwrap();
    }

    /// Every path is looked at before the first file is written: a file of the project that is there already, also the
    /// last one of the list, stops the command with nothing written, and so does a file where a folder goes and a
    /// folder where a file goes. A second `hermet new .` in the same folder changes nothing.
    #[test]
    fn a_path_that_is_taken_stops_the_command_before_it_writes() {
        let base = temp("taken");
        let last = files("x", None).unwrap().last().unwrap().0;
        assert_eq!(last, "src/pages/home.html");

        // The last file of the list
        let here = base.join("late");
        fs::create_dir_all(here.join("src/pages")).unwrap();
        fs::create_dir_all(here.join(".git")).unwrap();
        fs::write(here.join(last), "mine\n").unwrap();
        let e = create(&here, &args(&["."])).unwrap_err();
        assert_eq!(
            e,
            format!(
                "hermet new only makes new files, and 1 of the paths it writes is taken in {}:\n  src/pages/home.html: exists, and would be overwritten\nNothing was written. Move it away, or make the project in a new folder (hermet new my-site)",
                here.display()
            )
        );
        assert_eq!(
            tree(&here),
            [("src/pages/home.html".to_string(), "mine\n".to_string())]
        );
        assert_eq!(entries(&here), [".git", "src"]);
        assert_eq!(entries(&here.join("src")), ["pages"]);

        // A file where the project has a folder (told once, not for each file under it), and a folder where it has a file
        let here = base.join("kinds");
        fs::create_dir_all(here.join("Cargo.toml")).unwrap();
        fs::write(here.join("src"), "mine\n").unwrap();
        fs::write(here.join(".gitignore"), "/mine\n").unwrap();
        let e = create(&here, &args(&["."])).unwrap_err();
        assert!(
            e.starts_with(
                "hermet new only makes new files, and 3 of the paths it writes are taken in "
            ),
            "{e}"
        );
        assert!(e.contains(":\n  Cargo.toml: a folder, where the project has a file\n  .gitignore: exists, and would be overwritten\n  src: a file, where the project has a folder\nNothing was written. Move them away, "), "{e}");
        assert_eq!(entries(&here), [".gitignore", "Cargo.toml", "src"]);
        assert_eq!(
            fs::read_to_string(here.join(".gitignore")).unwrap(),
            "/mine\n"
        );

        // The command a second time: every file is there, with what its owner wrote since
        let here = base.join("twice");
        fs::create_dir_all(&here).unwrap();
        create(&here, &args(&["."])).unwrap();
        fs::write(here.join("src/pages/home.html"), "<h1>Mine</h1>\n").unwrap();
        let before = tree(&here);
        let e = create(&here, &args(&["."])).unwrap_err();
        assert!(
            e.starts_with(&format!(
                "hermet new only makes new files, and {} of the paths it writes are taken in ",
                before.len()
            )),
            "{e}"
        );
        assert!(
            e.contains("\n  src/pages/home.html: exists, and would be overwritten\n"),
            "{e}"
        );
        assert_eq!(tree(&here), before);
        // With another set of files (a template), the files of both that are there are named, and nothing is added
        let e = create(&here, &args(&[".", "--template", "docs"])).unwrap_err();
        assert!(
            e.contains("\n  src/manifest.rs: exists, and would be overwritten\n")
                && !e.contains("content/"),
            "{e}"
        );
        assert_eq!(tree(&here), before);
        fs::remove_dir_all(&base).unwrap();
    }

    /// A file is only ever made new: one that came to be there after the paths were looked at is an error, and keeps
    /// what it holds.
    #[test]
    fn a_file_is_made_new_or_not_at_all() {
        let base = temp("create-new");
        let file = base.join("a/b/file.txt");
        let root = Dir::open_ambient_dir(&base, ambient_authority()).unwrap();
        write_new(&root, "a/b/file.txt", "first\n").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "first\n");
        let failed = write_new(&root, "a/b/file.txt", "second\n").unwrap_err();
        assert!(
            matches!(&failed, Failed::Make(e) if e.kind() == std::io::ErrorKind::AlreadyExists),
            "{failed:?}"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "first\n");
        drop(root);
        fs::remove_dir_all(&base).unwrap();
    }

    /// Change a folder after the check, without depending on the timing of another process. Even a link to
    /// another folder of this project is still a conflict.
    #[cfg(unix)]
    #[test]
    fn a_link_after_the_check_is_not_used_to_make_a_folder_or_a_file() {
        let base = temp("late-link");
        let site = base.join("site");
        let root = new_folder(&site).unwrap();
        let pages = site.join("src/pages");
        fs::create_dir_all(&pages).unwrap();
        // A relative link to a sibling stays inside even the open src folder.
        for link in [base.join("outside"), "inside".into()] {
            let target = site.join("src").join(&link);
            fs::create_dir(&target).unwrap();
            assert!(in_the_way(
                &root,
                ["src/pages/home.rs", "src/pages/more/home.rs"].into_iter()
            )
            .is_empty());
            fs::remove_dir(&pages).unwrap();
            std::os::unix::fs::symlink(&link, &pages).unwrap();
            for file in ["src/pages/home.rs", "src/pages/more/home.rs"] {
                assert!(matches!(
                    write_new(&root, file, "new"),
                    Err(Failed::Make(_))
                ));
            }
            assert!(entries(&target).is_empty());
            fs::remove_file(&pages).unwrap();
            fs::create_dir(&pages).unwrap();
        }
        fs::remove_dir_all(&base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn writing_keeps_the_folder_opened_for_the_project() {
        let base = temp("open-project");
        let site = base.join("site");
        let root = new_folder(&site).unwrap();
        let moved = base.join("moved");
        let other = base.join("other");
        fs::create_dir(&other).unwrap();
        fs::rename(&site, &moved).unwrap();
        std::os::unix::fs::symlink(&other, &site).unwrap();
        write_new(&root, "src/home.rs", "new").unwrap();
        assert_eq!(
            fs::read_to_string(moved.join("src/home.rs")).unwrap(),
            "new"
        );
        assert!(entries(&other).is_empty());
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn project_files_must_have_paths_relative_to_the_project() {
        let base = temp("relative");
        let root = new_folder(&base.join("site")).unwrap();
        for path in ["../other", "src/../../other", "/other"] {
            assert!(matches!(
                write_new(&root, path, "new"),
                Err(Failed::Make(_))
            ));
        }
        assert!(!base.join("other").exists());
        drop(root);
        fs::remove_dir_all(&base).unwrap();
    }

    /// When a file cannot be written after the paths were found free, the message says what is left behind: the files
    /// written before it, and the file itself when its writing stopped part of the way (a full disk).
    #[test]
    fn a_file_that_is_not_written_is_told_with_what_is_left_behind() {
        let full =
            || std::io::Error::new(std::io::ErrorKind::StorageFull, "no space left on device");
        assert_eq!(
            not_written("my-site/src/lib.rs", &Failed::Write(full()), &["Cargo.toml", "build.rs"]),
            "cannot write my-site/src/lib.rs: no space left on device. The file was made, and is there with a part of its text or none: remove it before you run the command again. Written before it, and still there: Cargo.toml, build.rs."
        );
        assert_eq!(not_written("my-site/Cargo.toml", &Failed::Write(full()), &[]), "cannot write my-site/Cargo.toml: no space left on device. The file was made, and is there with a part of its text or none: remove it before you run the command again.");
        // Writing that stops is told as such: the file was made before it
        struct Full;
        impl std::io::Write for Full {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::StorageFull,
                    "no space left on device",
                ))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        assert!(matches!(put(Full, "text"), Err(Failed::Write(_))));
        assert!(put(Vec::new(), "text").is_ok());
        // A file that was not made is not said to be there
        let taken = || std::io::Error::new(std::io::ErrorKind::AlreadyExists, "File exists");
        assert_eq!(
            not_written("src/lib.rs", &Failed::Make(taken()), &["Cargo.toml"]),
            "cannot make src/lib.rs: File exists. Written before it, and still there: Cargo.toml."
        );
        assert_eq!(
            not_written("Cargo.toml", &Failed::Make(taken()), &[]),
            "cannot make Cargo.toml: File exists."
        );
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
        assert_eq!(
            new_folder(&dir).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(
            tree(&dir),
            [("theirs.txt".to_string(), "theirs\n".to_string())]
        );
        // In a folder that is not there yet, as `hermet new a/b/my-site` names it
        let printed = create(&base, &args(&["c/d/my-site"])).unwrap();
        assert!(
            printed[0].starts_with("Created c/d/my-site (")
                && base.join("c/d/my-site/Cargo.toml").is_file()
        );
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
        assert!(
            e.starts_with(
                "hermet new only makes new files, and 3 of the paths it writes are taken in "
            ),
            "{e}"
        );
        assert!(e.contains(":\n  build.rs: a symbolic link\n  AGENTS.md: a symbolic link\n  src: a symbolic link, and the files under it would be written where it leads\nNothing was written."), "{e}");
        assert_eq!(entries(&here), ["AGENTS.md", "build.rs", "src"]);
        assert_eq!(
            tree(&outside),
            [("file".to_string(), "theirs\n".to_string())]
        );
        // A name that is a link is taken, for a new folder too: also one that leads nowhere
        std::os::unix::fs::symlink(base.join("none"), base.join("dangling")).unwrap();
        assert!(create(&base, &args(&["dangling"]))
            .unwrap_err()
            .starts_with("dangling already exists"));
        assert!(!base.join("none").exists());
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn the_project_name_becomes_the_worker_name() {
        let text = CLOUDFLARE_RS.replace(TEMPLATE_NAME, "my-site");
        assert!(
            text.contains("Worker::new(\"my-site\")") && !text.contains(TEMPLATE_NAME),
            "{text}"
        );
        assert_eq!(CLOUDFLARE_RS.matches(TEMPLATE_NAME).count(), 1);
    }

    /// The layout takes the `<title>` from the manifest, so that each page a site adds has its own. The page's Load
    /// takes a context: a new site's code is the first a site's owner reads.
    #[test]
    fn the_layout_takes_its_title_from_the_manifest() {
        let generated = files("demo", None).unwrap();
        let file = |path: &str| {
            generated
                .iter()
                .find(|(p, _)| *p == path)
                .map(|(_, body)| body.as_str())
                .unwrap()
        };

        let components_mod = file("src/components/mod.rs");
        assert!(
            components_mod.contains("title: String,"),
            "{components_mod}"
        );
        assert!(components_mod.contains("pub fn layout<V: Template>(title: impl Into<String>) -> impl Fn(PageMain<V>) -> Layout + 'static"), "{components_mod}");

        let layout_html = file("src/components/layout.html");
        assert!(
            layout_html.contains("<title>{title}</title>")
                && layout_html.contains("{hermet:head}")
                && layout_html.contains("<main>\n{main}\n</main>"),
            "{layout_html}"
        );
        assert!(
            !layout_html.contains("{name}") && !layout_html.contains("<title>demo</title>"),
            "{layout_html}"
        );

        let manifest = file("src/manifest.rs");
        assert!(
            manifest
                .contains(r#".page(Page::at("/", home::load).layout(layout("demo")).prerender())"#),
            "{manifest}"
        );
        assert!(!manifest.contains("{name}"), "{manifest}");

        let home = file("src/pages/home.rs");
        assert!(
            home.contains("use hermet::{context, Result};")
                && home.contains(
                    "pub async fn load(_ctx: context::BundledPage) -> Result<Option<HomeView>>"
                ),
            "{home}"
        );
        assert!(
            !["RouteParams", "GetDeps", "Session", "Shared"]
                .iter()
                .any(|old| home.contains(old)),
            "{home}"
        );
    }
}
