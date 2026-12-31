//! `hermet update`: moves a site to the version of this `hermet` (2026-12-06, #120).
//!
//! A site names Hermet in its `Cargo.toml`: `hermet`, `hermet-build` and `hermet-config` at a tag of the Hermet
//! repository, and `worker` at a commit of workers-rs. Moving to a newer version by hand means changing each of those
//! lines, in every manifest of the site; one left behind gives a site that builds with two versions of Hermet. This
//! command changes them all, or none.
//!
//! - **The target is what `hermet new` of this command writes** ([`crate::new::sources`]): the repository and the tag for
//!   the crates of Hermet, the repository and the commit for `worker`. This file holds no version or address of its own.
//!   When `hermet new` writes another form one day (a released workers-rs in place of a commit), the form written until
//!   then becomes one this command recognises and rewrites; today there has only ever been one form.
//! - **A line the owner changed is not rewritten.** A dependency on Hermet that is a path (`hermet new --hermet-path`), a
//!   branch, a commit or another repository is not what `hermet new` wrote. The command names the line and what it
//!   expected, and writes nothing in the site.
//! - **All or nothing.** Every manifest is read and every line decided before any file is written. If a file cannot be
//!   written, the ones written before it are put back. A manifest can be written in more ways than the lines are read
//!   in here, so what was found is compared with what Cargo reads: a dependency on Hermet that Cargo reports for a
//!   manifest and that was not found in it stops the command (2026-12-06, review: dotted keys were passed over, and
//!   the rest of the site was moved without them).
//! - **Every manifest of the site**: the packages of the workspace the site is in, and the workspace's root (for
//!   `[workspace.dependencies]`). Cargo names them (`cargo metadata --no-deps`, which resolves nothing and needs no
//!   network).
//! - **No network, no build.** The lines are known from this command alone. `Cargo.lock` is left as it is: the next
//!   build (or `hermet check`) has Cargo bring it in step and download the new crates.
//! - **Not to an older version.** A site at a newer tag than this command is not moved back: the newer `hermet` is to be
//!   installed. Going back on purpose is an edit by hand.
//! - **The site's code is not touched, but for one name** (Issue #318). The entry point of the Shared Renderer was
//!   `Renderer` until 0.13.0. A `src/lib.rs` that is still, to the byte, what a released `hermet new` wrote ([`GENERATED`])
//!   gets the new name, in the same step as the manifests. In any other file with the old name the lines to change are
//!   named, and the file is kept: the update goes on, and the site does not build until they are changed
//!   (`hermet_build::entry_point`). What else a version asks of the code is in its release notes.
//! - **The notes for AI coding agents follow** (2026-12-06, #102). `hermet new` writes them to `AGENTS.md`, and
//!   `hermet agents` prints them into any file the owner chooses; they say how a site of their version is written.
//!   The notes found under the site folder ([`crate::agents::search`]) are replaced with the ones of this command, in
//!   the same step as the manifests: written together, or not at all. Notes whose text was changed are the owner's:
//!   they are named with their place and kept, and the update goes on (unlike a dependency, an edited note leaves
//!   nothing half moved). The notes are looked at before "nothing to change" is said, so that a site whose
//!   dependencies are current does not keep old notes behind a message of success.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{ExitCode, Stdio},
};

use hermet_build::{credentials, entry_point, json::Json};
use hermet_syntax::display_text;

use crate::{
    agents::{self, State},
    new::{sources, Source},
    Args,
};

/// Where the release notes are: each release's page lists what a site changes in its code, when there is something.
const RELEASES: &str = "https://github.com/toshi-kuji/hermet/releases";

/// The SHA-256 of each `src/lib.rs` that a released `hermet new` wrote with the old entry point `Renderer` (line endings
/// as `\n`; no line of the file depends on the site's name). The list is complete: a later `hermet new` writes
/// `SharedRenderer`.
const GENERATED: [&str; 6] = [
    "46b8a5d9b8bcb2ed7ac81363173e3ca3134f38d7f900efc8f664d01deed32157", // 0.1.0 to 0.8.0
    "ac4591252478b9be877bd4db6af8efa246d0400071b9bb50834d1b4509a00d3e", // 0.9.0
    "8bd925991b61ad8040f86ce7eb7c29850a32228347f60e55861acd6924ecefd7", // 0.10.0
    "7ea6f6814b14aa57f86081e173e2e8ee107e804ca940c57d78f706a33964f85c", // 0.11.0 to 0.13.0
    "b531ee4210be1ba0378ac542c4e1a1fac540e835eef0cce17f1eb514fb906200", // 0.13.0, --template docs
    "7b73912487040e83d3ba3f0e172780b3b75bdb3d3c66b87b6b95698ea755a59f", // 0.13.0, --template i18n
];

/// A Rust file of the site that has the old entry point.
struct OldEntry {
    path: PathBuf,
    shown: String,
    text: String,
    edits: Vec<entry_point::Edit>,
    /// The file with the new name, when it is as `hermet new` wrote it. `None`: the owner's, named and kept
    moved: Option<String>,
}

/// The files of the site's packages that have the old entry point ([`entry_point::old_files`]).
fn old_entries(site: &Path, files: &[File]) -> Result<Vec<OldEntry>, String> {
    let mut old = Vec::new();
    for package in files.iter().filter_map(|f| f.path.parent()) {
        for (path, text, edits) in
            entry_point::old_files(package).map_err(|e| display_text(&e).into_owned())?
        {
            let moved = (path == package.join("src").join("lib.rs"))
                .then(|| moved_entry(&text, &edits))
                .flatten();
            old.push(OldEntry {
                shown: shown(site, &path),
                path,
                text,
                edits,
                moved,
            });
        }
    }
    Ok(old)
}

/// A `src/lib.rs` as `hermet new` wrote it, with the new name in the code, and the two comments as `hermet new` writes them
/// now. `None` for a file with any other text. Line endings stay as they are (Git may have changed them to `\r\n`).
fn moved_entry(text: &str, edits: &[entry_point::Edit]) -> Option<String> {
    let hash = hermet_syntax::sha256(text.replace("\r\n", "\n").as_bytes());
    if !GENERATED.contains(
        &hash
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            .as_str(),
    ) {
        return None;
    }
    let mut out = text.to_string();
    for edit in edits.iter().rev() {
        out.replace_range(edit.span.clone(), edit.to);
    }
    Some(
        out.replace(
            "Runs on every request and calls the Renderer.",
            "Runs on every request handled by the Worker.",
        )
        .replace("/// Renderer: ", "/// Shared Renderer: "),
    )
}

pub(crate) fn run(args: &[String]) -> Result<ExitCode, String> {
    let (mut plan_only, mut dir) = (false, PathBuf::from("."));
    let mut args = Args::new(args);
    while let Some(arg) = args.next() {
        match arg {
            "--plan" | "--dry-run" => plan_only = true,
            "--dir" => dir = PathBuf::from(args.value("--dir")?),
            a => return Err(format!("update: unknown argument: {a}")),
        }
    }
    // Past the arguments, a problem is the site's or the disk's, not a wrong use of the command: it is said and the
    // exit code is 1, without the usage (an `Err` from here would be exit code 2, which is for arguments)
    match update(&dir, plan_only) {
        Ok(code) => Ok(code),
        Err(problem) => {
            eprintln!("hermet update: {problem}");
            Ok(ExitCode::from(1))
        }
    }
}

fn update(dir: &Path, plan_only: bool) -> Result<ExitCode, String> {
    let site = crate::canonical(dir).map_err(|e| {
        format!(
            "cannot read the site folder {}: {e}",
            display_text(&dir.to_string_lossy())
        )
    })?;
    if !site.join("Cargo.toml").is_file() {
        return Err(format!(
            "no Cargo.toml in {}: run it in the site folder, or give it with --dir.",
            display_text(&site.to_string_lossy())
        ));
    }
    let manifests = manifests(&site)?;
    let own = env!("CARGO_PKG_VERSION");
    let mut files = Vec::new();
    for (path, cargo_reads) in manifests {
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", display_text(&path.to_string_lossy())))?;
        let shown = shown(&site, &path);
        let found = entries(&text);
        files.push(File {
            path,
            shown,
            text,
            found,
            cargo_reads,
        });
    }
    let decided = decide(&files);

    if !decided.refused.is_empty() {
        eprintln!(
            "hermet update: nothing was changed. {} not as hermet new writes {}:",
            if decided.refused.len() == 1 {
                "A dependency on Hermet is"
            } else {
                "Some dependencies on Hermet are"
            },
            if decided.refused.len() == 1 {
                "it"
            } else {
                "them"
            }
        );
        for refusal in &decided.refused {
            eprintln!("  {}", display_text(refusal));
        }
        eprintln!("hermet update changes only the lines hermet new wrote. Change these by hand, or bring them back to that form and run it again.");
        return Ok(ExitCode::from(1));
    }
    if decided.seen == 0 {
        eprintln!(
            "hermet update: no dependency on Hermet in {}: this does not look like a Hermet site.",
            files
                .iter()
                .map(|f| f.shown.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
        return Ok(ExitCode::from(1));
    }
    // The notes for AI coding agents under the site folder (crate::agents). They are looked at before "nothing to
    // change" is said: a site whose dependencies are at this version can still carry the notes of an older one
    let notes = agents::search(&site);
    let old_notes: Vec<(usize, &agents::Found)> = notes
        .iter()
        .enumerate()
        .flat_map(|(file, (_, _, found))| {
            found
                .iter()
                .filter(|f| matches!(f.state, State::Old(_)))
                .map(move |f| (file, f))
        })
        .collect();
    let kept_notes = || {
        let kept: Vec<String> = notes
            .iter()
            .flat_map(|(path, _, found)| {
                found.iter().filter_map(|f| match &f.state {
                    State::Kept(why) => {
                        Some(format!("  {}:{}  {why}", shown(&site, path), f.line + 1))
                    }
                    _ => None,
                })
            })
            .collect();
        if !kept.is_empty() {
            println!(
                "Notes for AI coding agents kept as they are ({}):",
                count(kept.len(), "place", "places")
            );
            for line in &kept {
                println!("{}", display_text(line));
            }
            println!("  Text of your own goes outside the two lines around the notes; hermet agents prints the notes of this version.");
        }
    };
    // The old name of the Shared Renderer's entry point is looked for in every case too: a site moved by hand can have it
    let old_entries = old_entries(&site, &files)?;
    let moved: Vec<(&OldEntry, &String)> = old_entries
        .iter()
        .filter_map(|e| Some((e, e.moved.as_ref()?)))
        .collect();
    let kept_entries = || {
        for entry in old_entries.iter().filter(|e| e.moved.is_none()) {
            println!("{} still has the old name of the Shared Renderer's entry point, and it is not as hermet new wrote it, so it is kept as it is. The site does not build until these lines are changed:", entry.shown);
            for edit in &entry.edits {
                println!(
                    "  {}:{}  {}",
                    entry.shown,
                    edit.line,
                    display_text(&edit.text())
                );
            }
        }
    };
    // What the site has to change by hand before a later version: static/ becomes assets/
    let deprecated =
        || crate::print_text(hermet_build::assets::static_deprecated(&site).as_slice());
    if decided.changes.is_empty() && old_notes.is_empty() && moved.is_empty() {
        let nothing = if old_entries.is_empty() {
            " Nothing to change."
        } else {
            ""
        };
        println!(
            "The site is already at Hermet {own} ({} in {}).{nothing}",
            count(decided.seen, "dependency", "dependencies"),
            count(decided.files_seen, "file", "files")
        );
        kept_notes();
        kept_entries();
        deprecated();
        return Ok(ExitCode::SUCCESS);
    }

    println!(
        "{} to Hermet {own}:",
        if plan_only {
            "hermet update --plan: this would move the site"
        } else {
            "hermet update: moving the site"
        }
    );
    let width = decided
        .changes
        .iter()
        .map(|c| c.name.len())
        .max()
        .unwrap_or(0);
    for change in &decided.changes {
        println!(
            "  {}:{}  {:width$}  {} -> {}",
            files[change.file].shown,
            change.line + 1,
            display_text(&change.name),
            display_text(short(&change.old)),
            short(&change.new)
        );
    }
    for (file, found) in &old_notes {
        if let State::Old(from) = &found.state {
            println!(
                "  {}:{}  the notes for AI coding agents  {from} -> {own}",
                shown(&site, &notes[*file].0),
                found.line + 1
            );
        }
    }
    for (entry, _) in &moved {
        println!(
            "  {}:{}  the entry point of the Shared Renderer  Renderer -> SharedRenderer",
            entry.shown, entry.edits[0].line
        );
    }
    kept_notes();
    kept_entries();
    if plan_only {
        println!("Nothing was written (--plan).");
        deprecated();
        return Ok(ExitCode::SUCCESS);
    }
    // Every file to write, with its text before and after: the manifests, then the files with notes
    let mut writes: Vec<Write> = Vec::new();
    for (index, file) in files.iter().enumerate() {
        let mine: Vec<&Change> = decided.changes.iter().filter(|c| c.file == index).collect();
        if !mine.is_empty() {
            writes.push(Write {
                path: &file.path,
                shown: file.shown.clone(),
                old: &file.text,
                new: rewritten(&file.text, &mine),
            });
        }
    }
    let manifests_written = writes.len();
    for (path, text, found) in &notes {
        if found.iter().any(|f| matches!(f.state, State::Old(_))) {
            writes.push(Write {
                path,
                shown: shown(&site, path),
                old: text,
                new: agents::replaced(text, found),
            });
        }
    }
    let notes_written = writes.len() - manifests_written;
    for (entry, new) in &moved {
        writes.push(Write {
            path: &entry.path,
            shown: entry.shown.clone(),
            old: &entry.text,
            new: (*new).clone(),
        });
    }
    write_all(&writes)?;
    let mut done = Vec::new();
    if !decided.changes.is_empty() {
        done.push(format!(
            "{} in {}",
            count(decided.changes.len(), "line", "lines"),
            count(manifests_written, "file", "files")
        ));
    }
    if !old_notes.is_empty() {
        done.push(format!(
            "the notes for AI coding agents in {}",
            count(notes_written, "file", "files")
        ));
    }
    if !moved.is_empty() {
        done.push(format!(
            "the entry point of the Shared Renderer in {}",
            count(moved.len(), "file", "files")
        ));
    }
    println!("Changed {}.", done.join(", and "));
    if decided.changes.is_empty() {
        // The dependencies were at this version already: there is no new version to read about or to build
        deprecated();
        return Ok(ExitCode::SUCCESS);
    }
    println!("Next:");
    match &decided.from {
        Some(from) => println!("  1. Read the release notes of each version after {from}, up to {own}, for what a site changes in its code:"),
        None => println!("  1. Read the release notes of {own} for what a site changes in its code:"),
    }
    println!("     {RELEASES}");
    // The commands are named with where to run them: after `hermet update --dir sites/blog` the current folder is another one
    println!("  2. In the updated site's folder: hermet check --full   (it compiles the site's code with the new version; Cargo downloads the new crates the first time)");
    println!("     Then, in the same folder: hermet build");
    deprecated();
    Ok(ExitCode::SUCCESS)
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// A tag is shown as it is; a commit by its first 7 characters.
fn short(value: &str) -> &str {
    if value.len() == 40 && value.bytes().all(|b| b.is_ascii_hexdigit()) {
        &value[..7]
    } else {
        value
    }
}

/// A manifest's path as printed: relative to the site folder where it is inside it, with `/` on every system.
fn shown(site: &Path, path: &Path) -> String {
    let name = match path.strip_prefix(site) {
        Ok(inside) => inside.to_string_lossy().replace('\\', "/"),
        Err(_) => path.to_string_lossy().into_owned(),
    };
    display_text(&name).into_owned()
}

/// The manifests of the site: the root of the workspace it is in, and each package of that workspace. The site's own
/// comes first, then the others in the order of their paths. With each, the dependencies on Hermet that Cargo reads in
/// it (their package names): what [`entries`] must find in the file ([`decide`]).
fn manifests(site: &Path) -> Result<Vec<(PathBuf, Vec<String>)>, String> {
    let output = credentials::command("cargo")
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(site)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            hermet_build::cargo_start_problem("list the site's manifests (cargo metadata)", &e)
        })?;
    if !output.status.success() {
        return Err(format!(
            "cargo could not read the site's manifests:\n{}",
            String::from_utf8_lossy(&output.stderr).trim_end()
        ));
    }
    let unreadable = || "cannot read what cargo metadata printed".to_string();
    let json = String::from_utf8(output.stdout)
        .ok()
        .and_then(|text| Json::parse(&text))
        .ok_or_else(unreadable)?;
    let root = json
        .get("workspace_root")
        .and_then(Json::str)
        .ok_or_else(unreadable)?;
    let mut found = vec![(Path::new(root).join("Cargo.toml"), Vec::new())];
    for package in json.get("packages").ok_or_else(unreadable)?.list() {
        let path = PathBuf::from(
            package
                .get("manifest_path")
                .and_then(Json::str)
                .ok_or_else(unreadable)?,
        );
        let dependencies = package.get("dependencies").ok_or_else(unreadable)?.list();
        let mut read: Vec<String> = dependencies
            .iter()
            .filter_map(|dependency| {
                let name = dependency.get("name").and_then(Json::str)?;
                is_hermets(name, dependency.get("source").and_then(Json::str))
                    .then(|| name.to_string())
            })
            .collect();
        read.sort();
        read.dedup();
        found.push((path, read));
    }
    // Cargo prints the paths its own way; they are compared as the system resolves them
    let mut found: Vec<(PathBuf, Vec<String>)> = found
        .into_iter()
        .map(|(path, read)| (crate::canonical(&path).unwrap_or(path), read))
        .collect();
    let own = site.join("Cargo.toml");
    // A workspace's root that is also a package comes twice: the one with what Cargo reads in it is kept
    found.sort_by(|a, b| {
        (a.0 != own, &a.0, a.1.is_empty()).cmp(&(b.0 != own, &b.0, b.1.is_empty()))
    });
    found.dedup_by(|later, first| later.0 == first.0);
    Ok(found)
}

/// Whether a dependency as Cargo reports it (its package name, and its source: `git+https://…?tag=v0.1.0`, or none for a
/// path) is one of Hermet's: a name `hermet new` writes, or a repository it writes.
fn is_hermets(name: &str, source: Option<&str>) -> bool {
    let repository = source
        .and_then(|s| s.strip_prefix("git+"))
        .map(|s| s.split(['?', '#']).next().unwrap_or(s));
    sources().iter().any(|(names, target)| {
        names.contains(&name) || repository.is_some_and(|r| same_repository(target.git(), r))
    })
}

/// One manifest of the site.
struct File {
    path: PathBuf,
    shown: String,
    text: String,
    found: Vec<Entry>,
    /// The dependencies on Hermet that Cargo reads in this manifest (package names). Each must be among `found`: a
    /// manifest can be written in ways this file does not read, and a dependency passed over would stay at the old version
    cargo_reads: Vec<String>,
}

/// One dependency of a manifest, as far as this command reads it: its keys that are strings, and where each value is.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    /// The package (the key, or `package = "…"` where the key is another name)
    name: String,
    /// The line of the entry (0-based): the line itself for `name = { … }`, the `[….name]` header for a table
    line: usize,
    /// `workspace = true`: the entry is written at the workspace's root, not here
    inherited: bool,
    /// `name = "1.2"`: a version from a registry
    version_only: bool,
    keys: Vec<Key>,
}

/// A key of a dependency whose value is a string: `git = "…"`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Key {
    name: String,
    value: String,
    /// The line of the value (0-based), and its bytes in the file, without the quotes
    line: usize,
    span: (usize, usize),
}

impl Entry {
    fn get(&self, key: &str) -> Option<&Key> {
        self.keys.iter().find(|k| k.name == key)
    }
}

/// The dependencies of a manifest, where Cargo reads dependencies ([`dependency_table`]): as a line (`name = { … }`,
/// `name = "1"`), as dotted keys (`name.git = "…"`, `name.workspace = true`) or as a table of its own
/// (`[dependencies.name]`).
///
/// The file is not parsed into a document and written again: it is read in place, and each value's bytes are
/// remembered, so that only those bytes are replaced and comments, order and spacing stay. What is read follows TOML
/// far enough not to mistake one thing for another: a value is followed to its end over as many lines as it takes (an
/// inline table or an array written over several lines, a multi-line string), so that what is inside it is never read
/// as a key or a header of the file.
fn entries(text: &str) -> Vec<Entry> {
    enum In {
        Other,
        /// A table of dependencies
        Dependencies,
        /// The table of one dependency: its index in `found`
        One(usize),
    }
    let mut found: Vec<Entry> = Vec::new();
    let mut at = In::Other;
    // The dependencies of the current table that are written with dotted keys: the name, and its entry in `found`
    let mut dotted: Vec<(String, usize)> = Vec::new();
    let mut pos = 0;
    while pos < text.len() {
        let line_end = text[pos..].find('\n').map_or(text.len(), |n| pos + n);
        let line = &text[pos..line_end];
        let trimmed = line.trim_start();
        let start = pos + (line.len() - trimmed.len());
        if trimmed.starts_with('[') {
            at = match header(trimmed).as_deref().and_then(dependency_table) {
                Some(None) => In::Dependencies,
                Some(Some(name)) => {
                    found.push(Entry {
                        name: name.to_string(),
                        line: line_of(text, start),
                        inherited: false,
                        version_only: false,
                        keys: Vec::new(),
                    });
                    In::One(found.len() - 1)
                }
                None => In::Other,
            };
            dotted.clear();
            pos = line_end + 1;
            continue;
        }
        let Some((key, value_at)) = key_of(trimmed).map(|(key, value)| (key, start + value)) else {
            pos = line_end + 1;
            continue;
        };
        // The value, to its end: the next thing read is the line after it
        let mut end = value_end(text, value_at);
        let number = line_of(text, start);
        match at {
            In::Other => {}
            In::Dependencies => {
                // A dotted key: `hermet.git = "…"` and `hermet.tag = "…"` are one dependency, written key by key
                // (`hermet.workspace = true` is the same form). The lines of one name in this table are one entry
                if let Some((name, sub)) = dotted_key(key) {
                    let index = match dotted.iter().find(|(known, _)| *known == name) {
                        Some((_, index)) => *index,
                        None => {
                            found.push(Entry {
                                name: name.clone(),
                                line: number,
                                inherited: false,
                                version_only: false,
                                keys: Vec::new(),
                            });
                            dotted.push((name, found.len() - 1));
                            found.len() - 1
                        }
                    };
                    set(&mut found[index], text, &sub, value_at, end);
                } else {
                    let mut entry = Entry {
                        name: unquoted(key),
                        line: number,
                        inherited: false,
                        version_only: false,
                        keys: Vec::new(),
                    };
                    if text[value_at..].starts_with('{') {
                        let (keys, inherited, after) = inline_table(text, value_at + 1);
                        entry.keys = keys;
                        entry.inherited = inherited;
                        end = after;
                    } else if string(text, value_at).is_some() {
                        entry.version_only = true;
                    }
                    if let Some(package) = entry.get("package").map(|k| k.value.clone()) {
                        entry.name = package;
                    }
                    found.push(entry);
                }
            }
            In::One(index) => set(&mut found[index], text, &unquoted(key), value_at, end),
        }
        pos = text[end..].find('\n').map_or(text.len(), |n| end + n + 1);
    }
    found
}

/// One key of a dependency written on a line of its own (`git = "…"` in the dependency's table, or `name.git = "…"`).
fn set(entry: &mut Entry, text: &str, key: &str, value_at: usize, value_end: usize) {
    if key == "workspace" {
        entry.inherited = text[value_at..value_end].trim() == "true";
    } else if let Some((value, span)) = string(text, value_at) {
        if key == "package" {
            entry.name = value.clone();
        }
        entry.keys.push(Key {
            name: key.to_string(),
            value,
            line: line_of(text, span.0),
            span,
        });
    }
}

/// The line (0-based) of a byte of the text.
fn line_of(text: &str, at: usize) -> usize {
    text.as_bytes()[..at]
        .iter()
        .filter(|b| **b == b'\n')
        .count()
}

fn is_dependencies(segment: &str) -> bool {
    matches!(
        segment,
        "dependencies" | "dev-dependencies" | "build-dependencies"
    )
}

/// Whether a table header is one where Cargo reads dependencies, by its whole path: `Some(None)` for a table of
/// dependencies, `Some(Some(name))` for the table of one dependency, `None` for any other table. The tables are
/// `dependencies`, `dev-dependencies` and `build-dependencies`, at the top or under `target.<…>`, and
/// `workspace.dependencies`. A table that only ends the same way (`[package.metadata.dependencies]`, which is the site's
/// own data) is not one.
fn dependency_table(parts: &[String]) -> Option<Option<&str>> {
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let rest = match parts.as_slice() {
        ["target", _, kind, rest @ ..] if is_dependencies(kind) => rest.len(),
        ["workspace", "dependencies", rest @ ..] => rest.len(),
        [kind, rest @ ..] if is_dependencies(kind) => rest.len(),
        _ => return None,
    };
    match rest {
        0 => Some(None),
        1 => Some(parts.last().copied()),
        _ => None,
    }
}

/// The parts of a table header (`[target.'cfg(unix)'.dependencies.hermet]` is `target`, `cfg(unix)`, `dependencies`,
/// `hermet`). A quoted part is taken as written between its quotes (an escaped quote inside it does not end it). `None`
/// for an array of tables (`[[bin]]`) or a line that is not a header.
fn header(line: &str) -> Option<Vec<String>> {
    let inside = line.strip_prefix('[')?;
    if inside.starts_with('[') {
        return None;
    }
    let spaces = |at: usize| line[at..].len() - line[at..].trim_start().len();
    let mut parts = Vec::new();
    let mut at = 1 + spaces(1);
    loop {
        let rest = &line[at..];
        let (part, after) = match rest.chars().next()? {
            '"' | '\'' => {
                let (part, span) = string(line, at)?;
                (part, span.1 + 1)
            }
            _ => {
                let end = rest.find(|c: char| c == '.' || c == ']' || c.is_whitespace())?;
                (rest[..end].to_string(), at + end)
            }
        };
        if part.is_empty() {
            return None;
        }
        parts.push(part);
        at = after + spaces(after);
        match line[at..].chars().next()? {
            '.' => at += 1 + spaces(at + 1),
            ']' => return Some(parts),
            _ => return None,
        }
    }
}

/// The key of a `key = value` line, as written, and where the value starts in `line`. `None` for a blank line, a
/// comment, or a line that is neither. The `=` is the first one outside the key's quotes.
fn key_of(line: &str) -> Option<(&str, usize)> {
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let mut at = 0;
    let equals = loop {
        match line[at..].chars().next()? {
            '=' => break at,
            '"' | '\'' => at = string(line, at)?.1 .1 + 1,
            c => at += c.len_utf8(),
        }
    };
    let key = line[..equals].trim();
    let value = line[equals + 1..].trim_start();
    (!key.is_empty() && !value.is_empty()).then(|| (key, line.len() - value.len()))
}

/// A dotted key of two parts (`hermet.git`, `"hermet-build".tag`): the name and the key under it, without quotes.
/// `None` for a plain key, and for a key of more parts (nothing Cargo reads in a dependency is written that deep).
fn dotted_key(key: &str) -> Option<(String, String)> {
    let key = key.trim();
    let (first, rest) = match key.chars().next()? {
        '"' | '\'' => {
            let (first, span) = string(key, 0)?;
            (first, key[span.1 + 1..].trim_start())
        }
        _ => {
            let end = key.find('.')?;
            (key[..end].trim_end().to_string(), &key[end..])
        }
    };
    let sub = rest.strip_prefix('.')?.trim();
    (!first.is_empty() && !sub.is_empty() && !sub.contains('.')).then(|| (first, unquoted(sub)))
}

fn unquoted(key: &str) -> String {
    key.trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .to_string()
}

/// A string on one line that starts at `at` (`"…"` or `'…'`): its content as written, and the content's bytes in `text`.
/// `None` when there is no string there, when it is not closed on its line, or when it is a multi-line string (`"""`).
fn string(text: &str, at: usize) -> Option<(String, (usize, usize))> {
    let rest = &text[at..];
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    if rest.starts_with(r#"""""#) || rest.starts_with("'''") {
        return None;
    }
    let mut chars = rest.char_indices().skip(1);
    while let Some((index, c)) = chars.next() {
        match c {
            '\n' => return None,
            // An escape in a basic string: the character after it is part of the string, whatever it is
            '\\' if quote == '"' => {
                chars.next().filter(|(_, next)| *next != '\n')?;
            }
            c if c == quote => return Some((rest[1..index].to_string(), (at + 1, at + index))),
            _ => {}
        }
    }
    None
}

/// Where the value that starts at `at` ends: after its last character. A value goes on over lines while a bracket of it
/// is open (an array or an inline table written over several lines) and inside a multi-line string; otherwise it ends
/// with its line, at a comment, or at the comma or bracket of whatever holds it. Strings are passed over, so a bracket
/// or a `#` inside one counts for nothing.
fn value_end(text: &str, at: usize) -> usize {
    let bytes = text.as_bytes();
    let line_end = |at: usize| text[at..].find('\n').map_or(text.len(), |n| at + n);
    let (mut at, mut depth) = (at, 0usize);
    while at < bytes.len() {
        match bytes[at] {
            quote @ (b'"' | b'\'') => {
                let triple = if quote == b'"' { r#"""""# } else { "'''" };
                if text[at..].starts_with(triple) {
                    // A multi-line string: to its closing quotes (in a basic one, an escape passes over what follows it)
                    let mut end = at + 3;
                    at = loop {
                        if end >= bytes.len() {
                            return text.len();
                        }
                        if quote == b'"' && bytes[end] == b'\\' {
                            end += 1 + text[end + 1..].chars().next().map_or(0, char::len_utf8);
                        } else if text[end..].starts_with(triple) {
                            break end + 3;
                        } else {
                            end += text[end..].chars().next().map_or(1, char::len_utf8);
                        }
                    };
                } else {
                    at = match string(text, at) {
                        Some((_, span)) => span.1 + 1,
                        // Not closed on its line: the value ends with the line
                        None => line_end(at),
                    };
                }
            }
            b'[' | b'{' => {
                depth += 1;
                at += 1;
            }
            b']' | b'}' if depth > 0 => {
                depth -= 1;
                at += 1;
            }
            b']' | b'}' | b',' | b'\n' | b'#' if depth == 0 => return at,
            // A comment inside an array or a table written over several lines: to the end of its line
            b'#' => at = line_end(at),
            _ => at += text[at..].chars().next().map_or(1, char::len_utf8),
        }
    }
    text.len()
}

/// The string keys of an inline table, from the byte after its `{`; whether it says `workspace = true`; and where the
/// table ends (after its `}`). The table may be written over several lines, with comments. Values that are not strings
/// (a list of features, `true`) are passed over.
fn inline_table(text: &str, at: usize) -> (Vec<Key>, bool, usize) {
    let (mut keys, mut inherited) = (Vec::new(), false);
    let bytes = text.as_bytes();
    let mut at = at;
    loop {
        // To the next key: over spaces, line ends, commas and comments
        while at < bytes.len() {
            match bytes[at] {
                b',' => at += 1,
                b'#' => at = text[at..].find('\n').map_or(text.len(), |n| at + n),
                b if b.is_ascii_whitespace() => at += 1,
                _ => break,
            }
        }
        if at >= bytes.len() {
            return (keys, inherited, text.len());
        }
        if bytes[at] == b'}' {
            return (keys, inherited, at + 1);
        }
        let line_end = text[at..].find('\n').map_or(text.len(), |n| at + n);
        let Some((key, value)) = key_of(&text[at..line_end]) else {
            // Not `key = value`: nothing more is read from this table
            return (keys, inherited, line_end);
        };
        let (key, value_at) = (unquoted(key), at + value);
        let end = value_end(text, value_at);
        if key == "workspace" {
            inherited = text[value_at..end].trim() == "true";
        } else if let Some((value, span)) = string(text, value_at) {
            keys.push(Key {
                name: key,
                value,
                line: line_of(text, span.0),
                span,
            });
        }
        at = end.max(value_at + 1);
    }
}

/// One value to write: the file, the line and bytes of the old value, and the new one.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Change {
    file: usize,
    line: usize,
    span: (usize, usize),
    name: String,
    old: String,
    new: String,
}

struct Decided {
    changes: Vec<Change>,
    /// One line each: the file and line, the dependency, what it is, and what was expected
    refused: Vec<String>,
    /// The dependencies on Hermet that were read (not counting those written at the workspace's root and only named here)
    seen: usize,
    files_seen: usize,
    /// The oldest version of Hermet the site was at, when it was at one
    from: Option<String>,
}

/// What to change in the site's manifests, or why nothing can be. Reads only; writes nothing.
fn decide(files: &[File]) -> Decided {
    let targets = sources();
    let mut decided = Decided {
        changes: Vec::new(),
        refused: Vec::new(),
        seen: 0,
        files_seen: 0,
        from: None,
    };
    let mut oldest: Option<(u64, u64, u64)> = None;
    for (index, file) in files.iter().enumerate() {
        let mut seen_here = false;
        for entry in &file.found {
            // A dependency is Hermet's when it has one of the names `hermet new` writes, or comes from one of the
            // repositories it writes (another crate of Hermet a site names itself)
            let by_name = targets
                .iter()
                .find(|(names, _)| names.contains(&entry.name.as_str()));
            let by_git = entry.get("git").and_then(|git| {
                targets
                    .iter()
                    .find(|(_, source)| same_repository(source.git(), &git.value))
            });
            let Some((_, target)) = by_name.or(by_git) else {
                continue;
            };
            if entry.inherited {
                continue;
            }
            decided.seen += 1;
            seen_here = true;
            let place = format!("{}:{}", file.shown, entry.line + 1);
            let expected = format!("expected {} = {}", entry.name, target.written());
            let (key, value) = target.pin();
            let other_pins: Vec<&str> = ["tag", "rev", "branch", "version"]
                .into_iter()
                .filter(|k| *k != key && entry.get(k).is_some())
                .collect();
            let what = if entry.get("path").is_some() {
                Some("a path".to_string())
            } else if entry.version_only {
                Some("a version from a registry".to_string())
            } else {
                match entry.get("git") {
                    None => Some("not from a git repository".to_string()),
                    Some(git) if !same_repository(target.git(), &git.value) => {
                        Some(format!("from another repository ({})", git.value))
                    }
                    Some(_) if !other_pins.is_empty() => {
                        Some(format!("pinned by {}", other_pins.join(" and ")))
                    }
                    Some(_) if entry.get(key).is_none() => Some(format!("without a {key}")),
                    Some(_) => None,
                }
            };
            if let Some(what) = what {
                decided
                    .refused
                    .push(format!("{place}: {} is {what}; {expected}", entry.name));
                continue;
            }
            let pin = entry.get(key).expect("checked above");
            // A tag of Hermet is a version: the site is not moved back, and the oldest one names where to read from
            if let Source::Tag { .. } = target {
                match (version(&pin.value), version(value)) {
                    (Some(site), Some(own)) if site > own => {
                        decided.refused.push(format!("{place}: {} is at {}, newer than this hermet ({value}): install that hermet (cargo install hermet-cli --version {} --locked), or go back by hand", entry.name, pin.value, pin.value.trim_start_matches('v')));
                        continue;
                    }
                    (Some(site), Some(_)) => {
                        if pin.value != value && oldest.is_none_or(|o| site < o) {
                            oldest = Some(site);
                            decided.from = Some(pin.value.trim_start_matches('v').to_string());
                        }
                    }
                    _ => {
                        decided.refused.push(format!("{place}: {} is at the tag {}, which is not a version of Hermet; {expected}", entry.name, pin.value));
                        continue;
                    }
                }
            }
            if pin.value != value {
                decided.changes.push(Change {
                    file: index,
                    line: pin.line,
                    span: pin.span,
                    name: entry.name.clone(),
                    old: pin.value.clone(),
                    new: value.to_string(),
                });
            }
        }
        decided.files_seen += usize::from(seen_here);
        // What Cargo reads here and the lines above did not show: it is written in a form this command does not read
        // (a dotted key at the top of the file, say). Moving the rest would leave it at the old version
        for name in &file.cargo_reads {
            if !file.found.iter().any(|entry| &entry.name == name) {
                decided.refused.push(format!("{}: Cargo reads a dependency on {name} in this file, and hermet update cannot tell where it is written; write it as hermet new does ({name} = {{ … }} under [dependencies] or [build-dependencies])", file.shown));
            }
        }
    }
    decided
}

/// `vX.Y.Z` as numbers.
pub(crate) fn version(tag: &str) -> Option<(u64, u64, u64)> {
    let mut parts = tag
        .strip_prefix('v')?
        .split('.')
        .map(|p| p.parse::<u64>().ok());
    match (parts.next()?, parts.next()?, parts.next()?, parts.next()) {
        (Some(a), Some(b), Some(c), None) => Some((a, b, c)),
        _ => None,
    }
}

/// Two addresses of one repository: with or without a trailing `/` or `.git`, in any letter case.
fn same_repository(a: &str, b: &str) -> bool {
    let plain = |url: &str| {
        url.trim_end_matches('/')
            .trim_end_matches(".git")
            .trim_end_matches('/')
            .to_ascii_lowercase()
    };
    plain(a) == plain(b)
}

/// The text of a file with its changes applied: each value's bytes are replaced, and nothing else moves.
fn rewritten(text: &str, changes: &[&Change]) -> String {
    // From the end, so that an earlier value's place is not moved by a later one
    let mut order: Vec<&&Change> = changes.iter().collect();
    order.sort_by_key(|c| std::cmp::Reverse(c.span.0));
    let mut out = text.to_string();
    for change in order {
        out.replace_range(change.span.0..change.span.1, &change.new);
    }
    out
}

/// One file to write: its text before, to put it back, and after.
struct Write<'a> {
    path: &'a Path,
    shown: String,
    old: &'a str,
    new: String,
}

/// Writes every changed file, or none: a file that cannot be written puts back the ones written before it.
fn write_all(writes: &[Write]) -> Result<(), String> {
    for (index, write) in writes.iter().enumerate() {
        if let Err(e) = replace_file(write.path, &write.new) {
            let mut message = format!(
                "cannot write {}: {e}",
                display_text(&write.path.to_string_lossy())
            );
            for before in &writes[..index] {
                match replace_file(before.path, before.old) {
                    Ok(()) => {
                        message.push_str(&format!("\n{} was put back as it was", before.shown))
                    }
                    Err(e) => message.push_str(&format!(
                        "\n{} could NOT be put back ({e}): it is at the new version",
                        before.shown
                    )),
                }
            }
            return Err(message);
        }
    }
    Ok(())
}

fn create_replacement(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Keep the replacement private until it has the original file's permissions.
        options.mode(0o600);
    }
    options.open(path)
}

/// Replaces a file's content in one step: the new text goes to a new file beside it, which then takes its name.
///
/// The file beside it is made by this call and by no one else: it is created only if no file of that name exists (a
/// file the owner keeps there, a backup say, is never opened or removed), under a name that carries this process's ID,
/// and it is the only thing removed when the step fails. It is given the permissions of the file it replaces before it
/// takes its name.
fn replace_file(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut tries = 0;
    let (beside, mut file) = loop {
        let beside = path.with_file_name(format!(
            ".{name}.hermet-update-{}-{tries}",
            std::process::id()
        ));
        match create_replacement(&beside) {
            Ok(file) => break (beside, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < 100 => tries += 1,
            Err(e) => return Err(e),
        }
    };
    let written = (|| {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::set_permissions(&beside, fs::metadata(path)?.permissions())?;
        fs::rename(&beside, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&beside);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(shown: &str, text: &str) -> File {
        File {
            path: PathBuf::from(shown),
            shown: shown.to_string(),
            text: text.to_string(),
            found: entries(text),
            cargo_reads: Vec::new(),
        }
    }

    /// The manifest `hermet new` writes, at another tag and another commit of workers-rs.
    fn older(text: &str) -> String {
        let (tag, rev) = (crate::new::HERMET_TAG, crate::new::WORKER_REV);
        assert!(text.contains(tag) && text.contains(rev), "{text}");
        text.replace(tag, "v0.0.1")
            .replace(rev, "0000000000000000000000000000000000000000")
    }

    fn apply(text: &str) -> Result<String, Vec<String>> {
        let files = [file("Cargo.toml", text)];
        let decided = decide(&files);
        if !decided.refused.is_empty() {
            return Err(decided.refused);
        }
        Ok(rewritten(text, &decided.changes.iter().collect::<Vec<_>>()))
    }

    #[test]
    fn a_site_of_an_older_hermet_new_becomes_what_this_hermet_new_writes() {
        let new = crate::new::cargo_toml("site", None).unwrap();
        let old = older(&new);
        let files = [file("Cargo.toml", &old)];
        let decided = decide(&files);
        assert!(decided.refused.is_empty(), "{:?}", decided.refused);
        // The three crates of Hermet and worker, each on its own line, and the version the site came from
        let names: Vec<&str> = decided.changes.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["hermet", "worker", "hermet-build", "hermet-config"]);
        assert_eq!(
            (decided.seen, decided.files_seen, decided.from.as_deref()),
            (4, 1, Some("0.0.1"))
        );
        assert_eq!(
            rewritten(&old, &decided.changes.iter().collect::<Vec<_>>()),
            new
        );
        // And the site as this hermet new writes it has nothing to change
        let files = [file("Cargo.toml", &new)];
        let decided = decide(&files);
        assert!(decided.changes.is_empty() && decided.refused.is_empty() && decided.seen == 4);
    }

    /// The site of `hermet new --template docs` has a feature on the `hermet` crate: the update moves its tag as any
    /// other, and the feature stays.
    #[test]
    fn a_site_of_markdown_pages_is_updated_and_keeps_its_feature() {
        let new = crate::new::cargo_toml_with("site", None, &["markdown"]).unwrap();
        assert!(new.contains("features = [\"markdown\"]"), "{new}");
        let old = older(&new);
        let files = [file("Cargo.toml", &old)];
        let decided = decide(&files);
        assert!(decided.refused.is_empty(), "{:?}", decided.refused);
        assert_eq!(
            (decided.changes.len(), decided.seen, decided.from.as_deref()),
            (4, 4, Some("0.0.1"))
        );
        assert_eq!(
            rewritten(&old, &decided.changes.iter().collect::<Vec<_>>()),
            new
        );
        let decided = decide(&[file("Cargo.toml", &new)]);
        assert!(decided.changes.is_empty() && decided.refused.is_empty() && decided.seen == 4);
    }

    #[test]
    fn what_is_around_a_value_stays_as_it_is() {
        let (git, tag) = (crate::new::HERMET_GIT, crate::new::HERMET_TAG);
        let old = format!(
            "[package]\nname = \"site\"\nversion = \"0.0.1\"   # the site's own version, not Hermet's\r\n\n[dependencies]\n  hermet   = {{ features = [\"a,b\", \"}}\"], tag = \"v0.0.1\" ,git=\"{git}\" }} # keep me\n\n[build-dependencies.hermet-build]\n# a comment\ngit = '{git}.git'\ntag = 'v0.0.2'\n\n[features]\nhermet = []\n"
        );
        let new = apply(&old).unwrap();
        assert_eq!(
            new,
            old.replace("tag = \"v0.0.1\" ,", &format!("tag = \"{tag}\" ,"))
                .replace("tag = 'v0.0.2'", &format!("tag = '{tag}'"))
        );
        // The package's own version and the feature named hermet were not read as dependencies
        assert!(
            new.contains("version = \"0.0.1\"   # the site's own version")
                && new.contains("hermet = []")
        );
    }

    #[test]
    fn every_way_a_dependency_is_written() {
        let (git, tag, worker_git, rev) = (
            crate::new::HERMET_GIT,
            crate::new::HERMET_TAG,
            crate::new::WORKER_GIT,
            crate::new::WORKER_REV,
        );
        let old = format!(
            "[workspace.dependencies]\nhermet = {{ git = \"{git}\", tag = \"v0.0.1\" }}\n\n[dependencies]\nhermet.workspace = true\nhermet-config = {{ workspace = true }}\nrenamed = {{ package = \"hermet-build\", git = \"{git}/\", tag = \"v0.0.1\" }}\nhermet-syntax = {{ git = \"{git}\", tag = \"v0.0.1\" }}\nserde = \"1\"\n\n[target.'cfg(target_arch = \"wasm32\")'.dependencies.worker]\ngit = \"{worker_git}\"\nrev = \"0000000000000000000000000000000000000000\"\n"
        );
        let files = [file("Cargo.toml", &old)];
        let decided = decide(&files);
        assert!(decided.refused.is_empty(), "{:?}", decided.refused);
        // The two that only say `workspace = true` are not counted; another crate from Hermet's repository is moved too
        let moved: Vec<(&str, &str)> = decided
            .changes
            .iter()
            .map(|c| (c.name.as_str(), c.new.as_str()))
            .collect();
        assert_eq!(
            moved,
            [
                ("hermet", tag),
                ("hermet-build", tag),
                ("hermet-syntax", tag),
                ("worker", rev)
            ]
        );
        assert_eq!(decided.seen, 4);
    }

    #[test]
    fn a_line_the_owner_changed_stops_everything() {
        let (git, tag, worker_git) = (
            crate::new::HERMET_GIT,
            crate::new::HERMET_TAG,
            crate::new::WORKER_GIT,
        );
        let cases: [(String, &str); 9] = [
            (
                "hermet = { path = \"../hermet/crates/hermet\" }".to_string(),
                "hermet is a path",
            ),
            (
                format!("hermet = {{ git = \"{git}\", branch = \"main\" }}"),
                "hermet is pinned by branch",
            ),
            (
                format!("hermet = {{ git = \"{git}\", rev = \"c97a057\" }}"),
                "hermet is pinned by rev",
            ),
            (
                format!("hermet = {{ git = \"{git}\", tag = \"v0.0.1\", rev = \"c97a057\" }}"),
                "hermet is pinned by rev",
            ),
            (
                format!("hermet = {{ git = \"{git}\" }}"),
                "hermet is without a tag",
            ),
            (
                "hermet = { git = \"https://example.com/fork/hermet\", tag = \"v0.0.1\" }"
                    .to_string(),
                "hermet is from another repository (https://example.com/fork/hermet)",
            ),
            (
                "hermet-build = \"0.0.1\"".to_string(),
                "hermet-build is a version from a registry",
            ),
            (
                format!("hermet = {{ git = \"{git}\", tag = \"nightly\" }}"),
                "hermet is at the tag nightly, which is not a version of Hermet",
            ),
            (
                format!("worker = {{ git = \"{worker_git}\", tag = \"v0.9.0\" }}"),
                "worker is pinned by tag",
            ),
        ];
        for (line, said) in cases {
            // A good line beside it is not changed either: the caller writes nothing when anything is refused
            let text = format!(
                "[dependencies]\nhermet-config = {{ git = \"{git}\", tag = \"v0.0.1\" }}\n{line}\n"
            );
            let refused = apply(&text).unwrap_err();
            assert!(
                refused.len() == 1
                    && refused[0].starts_with("Cargo.toml:3: ")
                    && refused[0].contains(said)
                    && refused[0].contains("expected "),
                "{line}: {refused:?}"
            );
        }
        // The expected form is the one hermet new writes
        let refused = apply("[dependencies]\nhermet = { path = \"x\" }\n").unwrap_err();
        assert!(
            refused[0].ends_with(&format!(
                "expected hermet = {{ git = \"{git}\", tag = \"{tag}\" }}"
            )),
            "{refused:?}"
        );
    }

    /// A dependency written with dotted keys is one dependency: it is moved with the others, or it stops them.
    #[test]
    fn dotted_keys_are_one_dependency() {
        let (git, tag) = (crate::new::HERMET_GIT, crate::new::HERMET_TAG);
        let old = format!(
            "[dependencies]\nhermet.git = \"{git}\"\nserde = \"1\"\nhermet.tag = \"v0.0.1\"   # here\n\"hermet-config\" . tag = 'v0.0.1'\n\"hermet-config\".git = \"{git}\"\n\n[build-dependencies]\nhermet-build = {{ git = \"{git}\", tag = \"v0.0.1\" }}\nhermet.workspace = true\n"
        );
        let files = [file("Cargo.toml", &old)];
        let decided = decide(&files);
        assert!(decided.refused.is_empty(), "{:?}", decided.refused);
        assert_eq!(
            decided
                .changes
                .iter()
                .map(|c| (c.name.as_str(), c.line))
                .collect::<Vec<_>>(),
            [("hermet", 3), ("hermet-config", 4), ("hermet-build", 8)]
        );
        // The one under [build-dependencies] that only says workspace = true is another entry, and is not counted
        assert_eq!(decided.seen, 3);
        assert_eq!(apply(&old).unwrap(), old.replace("v0.0.1", tag));

        // The same manifest with the dotted one on a branch: the inline one beside it is not moved either
        let refused = apply(&format!("[dependencies]\nhermet.git = \"{git}\"\nhermet.branch = \"main\"\nhermet-build = {{ git = \"{git}\", tag = \"v0.0.1\" }}\n")).unwrap_err();
        assert!(
            refused.len() == 1
                && refused[0].starts_with("Cargo.toml:2: hermet is pinned by branch"),
            "{refused:?}"
        );
        // Half of one (the tag alone, or the repository alone) is not what hermet new writes
        let refused = apply("[dependencies]\nhermet.tag = \"v0.0.1\"\n").unwrap_err();
        assert!(
            refused[0].contains("hermet is not from a git repository"),
            "{refused:?}"
        );
        let refused = apply(&format!("[dependencies]\nhermet.git = \"{git}\"\n")).unwrap_err();
        assert!(
            refused[0].contains("hermet is without a tag"),
            "{refused:?}"
        );

        assert_eq!(
            dotted_key("hermet.git"),
            Some(("hermet".to_string(), "git".to_string()))
        );
        assert_eq!(
            dotted_key("'a.b' . \"tag\""),
            Some(("a.b".to_string(), "tag".to_string()))
        );
        assert_eq!(
            (
                dotted_key("hermet"),
                dotted_key("\"a.b\""),
                dotted_key("a.b.c"),
                dotted_key("a.")
            ),
            (None, None, None, None)
        );
    }

    /// Only the tables Cargo reads dependencies from are read: a table of the site's own that ends the same way is not.
    #[test]
    fn a_table_that_only_ends_in_dependencies_is_not_one() {
        let (git, tag) = (crate::new::HERMET_GIT, crate::new::HERMET_TAG);
        let old = format!(
            "[dependencies]\nhermet = {{ git = \"{git}\", tag = \"v0.0.1\" }}\n\n[package.metadata.dependencies]\nhermet = {{ git = \"{git}\", tag = \"v0.0.1\" }}\nhermet-build = {{ path = \"x\" }}\n\n[package.metadata.dependencies.hermet-config]\npath = \"y\"\n\n[patch.crates-io.dependencies]\nhermet = {{ path = \"z\" }}\n\n[workspace.metadata.dependencies]\nhermet.tag = \"v0.0.1\"\n"
        );
        let files = [file("Cargo.toml", &old)];
        let decided = decide(&files);
        assert!(decided.refused.is_empty(), "{:?}", decided.refused);
        assert_eq!(
            (
                decided.seen,
                decided.changes.iter().map(|c| c.line).collect::<Vec<_>>()
            ),
            (1, vec![1])
        );
        assert_eq!(apply(&old).unwrap(), old.replacen("v0.0.1", tag, 1));

        let table = |line: &str| {
            header(line)
                .as_deref()
                .and_then(dependency_table)
                .map(|name| name.map(str::to_string))
        };
        for header in [
            "[dependencies]",
            "[dev-dependencies]",
            "[build-dependencies]",
            "[workspace.dependencies]",
            "[target.'cfg(unix)'.dependencies]",
            "[target.x86_64-unknown-linux-gnu.build-dependencies]",
        ] {
            assert_eq!(table(header), Some(None), "{header}");
        }
        for header in [
            "[dependencies.hermet]",
            "[workspace.dependencies.hermet]",
            "[target.'cfg(unix)'.dev-dependencies.hermet]",
        ] {
            assert_eq!(table(header), Some(Some("hermet".to_string())), "{header}");
        }
        for header in [
            "[package.metadata.dependencies]",
            "[package.metadata.dependencies.hermet]",
            "[workspace.dev-dependencies]",
            "[workspace.metadata.dependencies]",
            "[target.dependencies]",
            "[dependencies.hermet.features]",
            "[patch.crates-io]",
            "[features]",
        ] {
            assert_eq!(table(header), None, "{header}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn replacement_is_private_before_the_first_write() {
        use std::os::unix::fs::PermissionsExt;
        let path =
            std::env::temp_dir().join(format!("hermet-update-private-{}", std::process::id()));
        let file = create_replacement(&path).unwrap();
        let mode = file.metadata().unwrap().permissions().mode() & 0o777;
        fs::remove_file(path).unwrap();
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn a_failed_update_restores_the_previous_file() {
        let dir =
            std::env::temp_dir().join(format!("hermet-update-rollback-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let manifest = dir.join("Cargo.toml");
        let missing = dir.join("AGENTS.md");
        fs::write(&manifest, "original").unwrap();
        let writes = [
            Write {
                path: &manifest,
                shown: "Cargo.toml".into(),
                old: "original",
                new: "updated".into(),
            },
            Write {
                path: &missing,
                shown: "AGENTS.md".into(),
                old: "",
                new: "notes".into(),
            },
        ];
        assert!(write_all(&writes)
            .unwrap_err()
            .contains("Cargo.toml was put back"));
        assert_eq!(fs::read_to_string(&manifest).unwrap(), "original");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    /// The file beside the manifest is this call's own: a file the owner keeps there is neither written nor removed,
    /// and the manifest keeps its permissions.
    #[test]
    fn replacing_a_file_touches_no_other_file_and_keeps_its_permissions() {
        let dir =
            std::env::temp_dir().join(format!("hermet-update-replace-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let manifest = dir.join("Cargo.toml");
        fs::write(&manifest, "old\n").unwrap();
        // Files of the names a replacement could use, the first of this process's own among them
        let mine = dir.join(format!(
            ".Cargo.toml.hermet-update-{}-0",
            std::process::id()
        ));
        for kept in [dir.join("Cargo.toml.hermet-update"), mine.clone()] {
            fs::write(kept, "the owner's backup\n").unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&manifest, fs::Permissions::from_mode(0o640)).unwrap();
        }
        replace_file(&manifest, "new\n").unwrap();
        assert_eq!(fs::read_to_string(&manifest).unwrap(), "new\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&manifest).unwrap().permissions().mode() & 0o777,
                0o640
            );
        }
        let mut names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                mine.file_name().unwrap().to_string_lossy().into_owned(),
                "Cargo.toml".to_string(),
                "Cargo.toml.hermet-update".to_string()
            ]
        );
        assert_eq!(
            (
                fs::read_to_string(dir.join("Cargo.toml.hermet-update")).unwrap(),
                fs::read_to_string(&mine).unwrap()
            ),
            (
                "the owner's backup\n".to_string(),
                "the owner's backup\n".to_string()
            )
        );

        // A step that fails (the manifest is gone, so its permissions cannot be read) leaves nothing of its own behind
        fs::remove_file(&manifest).unwrap();
        assert!(replace_file(&manifest, "new\n").is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    /// A dependency Cargo reads and the lines did not show stops everything: the rest is not moved without it.
    #[test]
    fn a_dependency_cargo_reads_and_this_command_does_not_find_stops_everything() {
        let git = crate::new::HERMET_GIT;
        // Written at the top of the file with a dotted key: valid, and not a form the lines are read in
        let text = format!("dependencies.hermet = {{ git = \"{git}\", tag = \"v0.0.1\" }}\n\n[build-dependencies]\nhermet-build = {{ git = \"{git}\", tag = \"v0.0.1\" }}\n");
        let mut files = [file("Cargo.toml", &text)];
        assert_eq!(decide(&files).changes.len(), 1);
        files[0].cargo_reads = vec!["hermet".to_string(), "hermet-build".to_string()];
        let decided = decide(&files);
        assert!(
            decided.refused.len() == 1
                && decided.refused[0]
                    .starts_with("Cargo.toml: Cargo reads a dependency on hermet in this file"),
            "{:?}",
            decided.refused
        );
        // One that only says workspace = true is found
        let mut files = [file(
            "Cargo.toml",
            "[dependencies]\nhermet.workspace = true\n",
        )];
        files[0].cargo_reads = vec!["hermet".to_string()];
        assert!(decide(&files).refused.is_empty());

        assert!(
            is_hermets("hermet", None)
                && is_hermets(
                    "worker",
                    Some("registry+https://github.com/rust-lang/crates.io-index")
                )
        );
        assert!(
            is_hermets(
                "hermet-syntax",
                Some("git+https://github.com/toshi-kuji/hermet?tag=v0.1.0")
            ) && is_hermets(
                "x",
                Some("git+https://github.com/Toshi-Kuji/hermet.git#abc")
            )
        );
        assert!(
            !is_hermets(
                "serde",
                Some("registry+https://github.com/rust-lang/crates.io-index")
            ) && !is_hermets(
                "x",
                Some("git+https://github.com/toshi-kuji/hermet-other?tag=v1")
            ) && !is_hermets("x", None)
        );
    }

    #[test]
    fn a_site_newer_than_this_hermet_is_not_moved_back() {
        let git = crate::new::HERMET_GIT;
        let refused = apply(&format!(
            "[dependencies]\nhermet = {{ git = \"{git}\", tag = \"v999.0.0\" }}\n"
        ))
        .unwrap_err();
        assert!(
            refused[0].contains("hermet is at v999.0.0, newer than this hermet")
                && refused[0].contains("cargo install hermet-cli --version 999.0.0 --locked"),
            "{refused:?}"
        );
    }

    #[test]
    fn the_oldest_version_among_several_names_where_to_read_from() {
        let git = crate::new::HERMET_GIT;
        let files = [
            file("Cargo.toml", &format!("[dependencies]\nhermet = {{ git = \"{git}\", tag = \"v0.0.3\" }}\n")),
            file("render/Cargo.toml", &format!("[dependencies]\nhermet = {{ git = \"{git}\", tag = \"v0.0.2\" }}\n[dev-dependencies]\nhermet-build = {{ git = \"{git}\", tag = \"{}\" }}\n", crate::new::HERMET_TAG)),
            file("other/Cargo.toml", "[dependencies]\nserde = \"1\"\n"),
        ];
        let decided = decide(&files);
        assert_eq!(
            (
                decided.from.as_deref(),
                decided.changes.len(),
                decided.seen,
                decided.files_seen
            ),
            (Some("0.0.2"), 2, 3, 2)
        );
        assert_eq!(
            decided
                .changes
                .iter()
                .map(|c| (c.file, c.line))
                .collect::<Vec<_>>(),
            [(0, 1), (1, 1)]
        );
    }

    #[test]
    fn a_value_written_over_several_lines_is_read_as_one_value() {
        let (git, tag) = (crate::new::HERMET_GIT, crate::new::HERMET_TAG);
        // An inline table over several lines (TOML 1.1), with a comment and a comma at the end
        let old = format!("[dependencies]\nhermet = {{\n  git = \"{git}\", # where\n  tag = \"v0.0.1\",\n  features = [\n    \"a\",\n  ],\n}}\nserde = \"1\"\n");
        assert_eq!(apply(&old).unwrap(), old.replace("v0.0.1", tag));
        let found = entries(&old);
        assert_eq!(
            found
                .iter()
                .map(|e| (e.name.as_str(), e.line))
                .collect::<Vec<_>>(),
            [("hermet", 1), ("serde", 8)]
        );
        assert_eq!(found[0].get("tag").map(|k| k.line), Some(3));

        // What is inside an array or a multi-line string is not a dependency, and not a header
        let old = format!(
            "[dependencies]\nserde = {{ version = \"1\", features = [\n  \"hermet = 1\",\n  # hermet = 2\n] }}\nhermet = {{ git = \"{git}\", tag = \"v0.0.1\" }}\n\n[dependencies.other]\nversion = \"1\"\nfeatures = [\n  [\"dependencies\"],\n  \"hermet-build = 3\",\n]\n\n[package.metadata]\nnote = \"\"\"\n[dependencies]\nhermet = \"9\"\n\\\"\"\"\nhermet-config = \"8\"\n\"\"\"\nlist = [\n[dependencies]\n,\n]\n"
        );
        let found = entries(&old);
        assert_eq!(
            found.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["serde", "hermet", "other"]
        );
        assert_eq!(apply(&old).unwrap(), old.replace("v0.0.1", tag));
    }

    #[test]
    fn a_manifest_that_is_not_well_formed_is_read_without_a_panic() {
        // An escape at the end of the text, before a character of several bytes, and strings that are not closed
        assert_eq!(string("\"a\\", 0), None);
        assert_eq!(string("\"\\あ\" x", 0), Some(("\\あ".to_string(), (1, 5))));
        assert_eq!(
            (
                string("\"a\nb\"", 0),
                string("\"\"\"a\"\"\"", 0),
                string("x", 0)
            ),
            (None, None, None)
        );
        for text in ["[dependencies]\nhermet = \"\\", "[dependencies]\nhermet = { git = \"\\あ", "[dependencies]\nhermet = {", "[dependencies]\nhermet = [\n\"\"\"\\", "[dependencies]\nhermet = { git = 'あ", "[dependencies.\"a\\", "[dependencies]\n\"hermet\\\" = 1\n= 2\nあ.い = 'う'\nhermet = { , = }\nhermet = { あ }"] {
            let _ = decide(&[file("Cargo.toml", text)]);
        }
    }

    #[test]
    fn quoted_keys_and_quoted_parts_of_a_header() {
        let (git, tag) = (crate::new::HERMET_GIT, crate::new::HERMET_TAG);
        // An escaped quote inside a part of a header does not end the part
        assert_eq!(
            header("[target.\"cfg(feature = \\\"x\\\")\".dependencies]"),
            Some(
                ["target", "cfg(feature = \\\"x\\\")", "dependencies"]
                    .map(String::from)
                    .to_vec()
            )
        );
        let old = format!("[target.\"cfg(feature = \\\"x\\\")\".dependencies]\nhermet = {{ git = \"{git}\", tag = \"v0.0.1\" }}\n");
        assert_eq!(apply(&old).unwrap(), old.replace("v0.0.1", tag));
        // `"workspace"` and `"package"` are the keys workspace and package, in a dependency's table and as dotted keys
        let old = format!("[dependencies.hermet]\n\"workspace\" = true\n\n[dependencies.renamed]\n\"package\" = \"hermet-build\"\n\"git\" = \"{git}\"\n'tag' = \"v0.0.1\"\n\n[dev-dependencies]\nhermet-config.\"workspace\" = true\nother.\"package\" = \"hermet-syntax\"\nother.git = \"{git}\"\nother.tag = \"v0.0.1\"\n");
        let found = entries(&old);
        assert_eq!(
            found
                .iter()
                .map(|e| (e.name.as_str(), e.inherited))
                .collect::<Vec<_>>(),
            [
                ("hermet", true),
                ("hermet-build", false),
                ("hermet-config", true),
                ("hermet-syntax", false)
            ]
        );
        assert_eq!(apply(&old).unwrap(), old.replace("v0.0.1", tag));
    }

    #[test]
    fn the_parts_of_a_header_and_of_a_line() {
        assert_eq!(
            header("[dependencies]"),
            Some(vec!["dependencies".to_string()])
        );
        assert_eq!(
            header("[ target.'cfg(unix)'.\"build-dependencies\" . hermet ] # x"),
            Some(
                ["target", "cfg(unix)", "build-dependencies", "hermet"]
                    .map(String::from)
                    .to_vec()
            )
        );
        assert_eq!(header("[[bin]]"), None);
        assert_eq!(
            (
                key_of("# a comment"),
                key_of(""),
                key_of("a"),
                key_of("a =")
            ),
            (None, None, None, None)
        );
        assert_eq!(
            (key_of("a = 1"), key_of("\"a = b\".c='d'")),
            (Some(("a", 4)), Some(("\"a = b\".c", 10)))
        );
        assert_eq!(
            string("x = \"a\\\"b\" rest", 4),
            Some(("a\\\"b".to_string(), (5, 9)))
        );
        assert_eq!(version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(
            (
                version("1.2.3"),
                version("v1.2"),
                version("v1.2.3.4"),
                version("v1.2.x")
            ),
            (None, None, None, None)
        );
        assert!(
            same_repository("https://github.com/A/b", "https://github.com/a/B.git/")
                && !same_repository("https://github.com/a/b", "https://github.com/a/bc")
        );
        assert_eq!(
            (
                short("v0.1.0"),
                short("123b3a7023db1cea8768c93561eb459d6f273bf0")
            ),
            ("v0.1.0", "123b3a7")
        );
    }
}
