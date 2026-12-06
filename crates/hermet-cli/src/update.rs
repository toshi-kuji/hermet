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
//! - **The site's code is not touched.** What a version asks of the code is in its release notes.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{ExitCode, Stdio},
};

use hermet_build::{credentials, json::Json};

use crate::{
    new::{sources, Source},
    Args,
};

/// Where the release notes are: each release's page lists what a site changes in its code, when there is something.
const RELEASES: &str = "https://github.com/toshi-kuji/hermet/releases";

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
    let site = crate::canonical(&dir).map_err(|e| format!("cannot read the site folder {}: {e}", dir.display()))?;
    if !site.join("Cargo.toml").is_file() {
        eprintln!("hermet update: no Cargo.toml in {}: run it in the site folder, or give it with --dir.", site.display());
        return Ok(ExitCode::from(1));
    }
    let manifests = match manifests(&site) {
        Ok(found) => found,
        Err(e) => {
            eprintln!("hermet update: {e}");
            return Ok(ExitCode::from(1));
        }
    };
    let own = env!("CARGO_PKG_VERSION");
    let mut files = Vec::new();
    for (path, cargo_reads) in manifests {
        let text = fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let shown = shown(&site, &path);
        let found = entries(&text);
        files.push(File { path, shown, text, found, cargo_reads });
    }
    let decided = decide(&files);

    if !decided.refused.is_empty() {
        eprintln!("hermet update: nothing was changed. {} not as hermet new writes {}:", if decided.refused.len() == 1 { "A dependency on Hermet is" } else { "Some dependencies on Hermet are" }, if decided.refused.len() == 1 { "it" } else { "them" });
        for refusal in &decided.refused {
            eprintln!("  {refusal}");
        }
        eprintln!("hermet update changes only the lines hermet new wrote. Change these by hand, or bring them back to that form and run it again.");
        return Ok(ExitCode::from(1));
    }
    if decided.seen == 0 {
        eprintln!("hermet update: no dependency on Hermet in {}: this does not look like a Hermet site.", files.iter().map(|f| f.shown.as_str()).collect::<Vec<_>>().join(", "));
        return Ok(ExitCode::from(1));
    }
    if decided.changes.is_empty() {
        println!("The site is already at Hermet {own} ({} in {}). Nothing to change.", count(decided.seen, "dependency", "dependencies"), count(decided.files_seen, "file", "files"));
        return Ok(ExitCode::SUCCESS);
    }

    println!("{} to Hermet {own}:", if plan_only { "hermet update --plan: this would move the site" } else { "hermet update: moving the site" });
    let width = decided.changes.iter().map(|c| c.name.len()).max().unwrap_or(0);
    for change in &decided.changes {
        println!("  {}:{}  {:width$}  {} -> {}", files[change.file].shown, change.line + 1, change.name, short(&change.old), short(&change.new));
    }
    let changed_files = {
        let mut seen: Vec<usize> = decided.changes.iter().map(|c| c.file).collect();
        seen.dedup();
        seen
    };
    if plan_only {
        println!("Nothing was written (--plan).");
        return Ok(ExitCode::SUCCESS);
    }
    write_all(&files, &decided.changes, &changed_files)?;
    println!("Changed {} in {}.", count(decided.changes.len(), "line", "lines"), count(changed_files.len(), "file", "files"));
    println!("Next:");
    match &decided.from {
        Some(from) => println!("  1. Read the release notes of each version after {from}, up to {own}, for what a site changes in its code:"),
        None => println!("  1. Read the release notes of {own} for what a site changes in its code:"),
    }
    println!("     {RELEASES}");
    println!("  2. hermet check   (then hermet build; Cargo downloads the new crates the first time)");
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
    match path.strip_prefix(site) {
        Ok(inside) => inside.to_string_lossy().replace('\\', "/"),
        Err(_) => path.to_string_lossy().into_owned(),
    }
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
        .map_err(|e| hermet_build::cargo_start_problem("list the site's manifests (cargo metadata)", &e))?;
    if !output.status.success() {
        return Err(format!("cargo could not read the site's manifests:\n{}", String::from_utf8_lossy(&output.stderr).trim_end()));
    }
    let unreadable = || "cannot read what cargo metadata printed".to_string();
    let json = String::from_utf8(output.stdout).ok().and_then(|text| Json::parse(&text)).ok_or_else(unreadable)?;
    let root = json.get("workspace_root").and_then(Json::str).ok_or_else(unreadable)?;
    let mut found = vec![(Path::new(root).join("Cargo.toml"), Vec::new())];
    for package in json.get("packages").ok_or_else(unreadable)?.list() {
        let path = PathBuf::from(package.get("manifest_path").and_then(Json::str).ok_or_else(unreadable)?);
        let dependencies = package.get("dependencies").ok_or_else(unreadable)?.list();
        let mut read: Vec<String> = dependencies
            .iter()
            .filter_map(|dependency| {
                let name = dependency.get("name").and_then(Json::str)?;
                is_hermets(name, dependency.get("source").and_then(Json::str)).then(|| name.to_string())
            })
            .collect();
        read.sort();
        read.dedup();
        found.push((path, read));
    }
    // Cargo prints the paths its own way; they are compared as the system resolves them
    let mut found: Vec<(PathBuf, Vec<String>)> = found.into_iter().map(|(path, read)| (crate::canonical(&path).unwrap_or(path), read)).collect();
    let own = site.join("Cargo.toml");
    // A workspace's root that is also a package comes twice: the one with what Cargo reads in it is kept
    found.sort_by(|a, b| (a.0 != own, &a.0, a.1.is_empty()).cmp(&(b.0 != own, &b.0, b.1.is_empty())));
    found.dedup_by(|later, first| later.0 == first.0);
    Ok(found)
}

/// Whether a dependency as Cargo reports it (its package name, and its source: `git+https://…?tag=v0.1.0`, or none for a
/// path) is one of Hermet's: a name `hermet new` writes, or a repository it writes.
fn is_hermets(name: &str, source: Option<&str>) -> bool {
    let repository = source.and_then(|s| s.strip_prefix("git+")).map(|s| s.split(['?', '#']).next().unwrap_or(s));
    sources().iter().any(|(names, target)| names.contains(&name) || repository.is_some_and(|r| same_repository(target.git(), r)))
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
    /// The line of the value (0-based), and its bytes on that line, without the quotes
    line: usize,
    span: (usize, usize),
}

impl Entry {
    fn get(&self, key: &str) -> Option<&Key> {
        self.keys.iter().find(|k| k.name == key)
    }
}

/// The dependencies of a manifest, wherever dependencies are written: `[dependencies]`, `[build-dependencies]`,
/// `[dev-dependencies]`, `[workspace.dependencies]`, `[target.….dependencies]`, as a line (`name = { … }`, `name = "1"`,
/// `name.workspace = true`) or as a table of its own (`[dependencies.name]`). The file is read line by line, since it is
/// written back line by line: comments, order and spacing stay as they are.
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
    for (number, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed.starts_with('[') {
            at = match header(trimmed).as_deref().and_then(dependency_table) {
                Some(None) => In::Dependencies,
                Some(Some(name)) => {
                    found.push(Entry { name: name.to_string(), line: number, inherited: false, version_only: false, keys: Vec::new() });
                    In::One(found.len() - 1)
                }
                None => In::Other,
            };
            dotted.clear();
            continue;
        }
        let Some((key, value, value_at)) = key_value(trimmed) else { continue };
        let value_at = indent + value_at;
        match at {
            In::Other => {}
            In::Dependencies => {
                // A dotted key: `hermet.git = "…"` and `hermet.tag = "…"` are one dependency, written key by key
                // (`hermet.workspace = true` is the same form). The lines of one name in this table are one entry
                if let Some((name, sub)) = dotted_key(key) {
                    let index = match dotted.iter().find(|(known, _)| *known == name) {
                        Some((_, index)) => *index,
                        None => {
                            found.push(Entry { name: name.clone(), line: number, inherited: false, version_only: false, keys: Vec::new() });
                            dotted.push((name, found.len() - 1));
                            found.len() - 1
                        }
                    };
                    let entry = &mut found[index];
                    if sub == "workspace" {
                        entry.inherited = value.trim_end().starts_with("true");
                    } else if let Some((text, span)) = string(value, value_at) {
                        if sub == "package" {
                            entry.name = text.clone();
                        }
                        entry.keys.push(Key { name: sub, value: text, line: number, span });
                    }
                    continue;
                }
                let mut entry = Entry { name: unquoted(key), line: number, inherited: false, version_only: false, keys: Vec::new() };
                if let Some(inside) = value.strip_prefix('{') {
                    let (keys, inherited) = inline_table(inside, number, value_at + 1);
                    entry.keys = keys;
                    entry.inherited = inherited;
                } else if string(value, 0).is_some() {
                    entry.version_only = true;
                }
                if let Some(package) = entry.get("package").map(|k| k.value.clone()) {
                    entry.name = package;
                }
                found.push(entry);
            }
            In::One(index) => {
                let entry = &mut found[index];
                if key == "workspace" {
                    entry.inherited = value.trim_end().starts_with("true");
                } else if let Some((text, span)) = string(value, value_at) {
                    if key == "package" {
                        entry.name = text.clone();
                    }
                    entry.keys.push(Key { name: unquoted(key), value: text, line: number, span });
                }
            }
        }
    }
    found
}

fn is_dependencies(segment: &str) -> bool {
    matches!(segment, "dependencies" | "dev-dependencies" | "build-dependencies")
}

/// Whether a table header is one where Cargo reads dependencies, by its whole path: `Some(None)` for a table of
/// dependencies, `Some(Some(name))` for the table of one dependency, `None` for any other table. The tables are
/// `dependencies`, `dev-dependencies` and `build-dependencies`, at the top or under `target.<…>`, and
/// `workspace.dependencies`. A table that only ends the same way (`[package.metadata.dependencies]`, which is the site's
/// own data) is not one.
fn dependency_table(parts: &[String]) -> Option<Option<&str>> {
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let rest = match parts.as_slice() {
        ["target", _, kind, rest @ ..] if is_dependencies(kind) => rest,
        ["workspace", "dependencies", rest @ ..] => rest,
        [kind, rest @ ..] if is_dependencies(kind) => rest,
        _ => return None,
    };
    match rest {
        [] => Some(None),
        [name] => Some(Some(name)),
        _ => None,
    }
}

/// The parts of a table header (`[target.'cfg(unix)'.dependencies.hermet]` is `target`, `cfg(unix)`, `dependencies`,
/// `hermet`). `None` for an array of tables (`[[bin]]`) or a line that is not a header.
fn header(line: &str) -> Option<Vec<String>> {
    let inside = line.strip_prefix('[')?;
    if inside.starts_with('[') {
        return None;
    }
    let mut parts = Vec::new();
    let mut rest = inside.trim_start();
    loop {
        let (part, after) = match rest.chars().next()? {
            quote @ ('"' | '\'') => {
                let end = rest[1..].find(quote)? + 1;
                (rest[1..end].to_string(), &rest[end + 1..])
            }
            _ => {
                let end = rest.find(|c: char| c == '.' || c == ']' || c.is_whitespace())?;
                (rest[..end].to_string(), &rest[end..])
            }
        };
        parts.push(part);
        rest = after.trim_start();
        match rest.chars().next()? {
            '.' => rest = rest[1..].trim_start(),
            ']' => return Some(parts),
            _ => return None,
        }
    }
}

/// `key = value` of a line: the key as written, the value from its first character, and where the value starts in `line`.
/// `None` for a blank line, a comment, or a line that is neither.
fn key_value(line: &str) -> Option<(&str, &str, usize)> {
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let equals = line.find('=')?;
    let key = line[..equals].trim();
    let after = &line[equals + 1..];
    let value = after.trim_start();
    (!key.is_empty() && !value.is_empty()).then(|| (key, value, line.len() - value.len()))
}

/// A dotted key of two parts (`hermet.git`, `"hermet-build".tag`): the name and the key under it, without quotes.
/// `None` for a plain key, and for a key of more parts (nothing Cargo reads in a dependency is written that deep).
fn dotted_key(key: &str) -> Option<(String, String)> {
    let key = key.trim();
    let (first, rest) = match key.chars().next()? {
        quote @ ('"' | '\'') => {
            let end = key[1..].find(quote)? + 1;
            (&key[1..end], key[end + 1..].trim_start())
        }
        _ => {
            let end = key.find('.')?;
            (key[..end].trim_end(), &key[end..])
        }
    };
    let sub = rest.strip_prefix('.')?.trim();
    (!first.is_empty() && !sub.is_empty() && !sub.contains('.')).then(|| (first.to_string(), unquoted(sub)))
}

fn unquoted(key: &str) -> String {
    key.trim().trim_matches(|c| c == '"' || c == '\'').to_string()
}

/// A string at the start of `text` (`"…"` or `'…'`): its content, and the content's bytes counted from `offset`.
fn string(text: &str, offset: usize) -> Option<(String, (usize, usize))> {
    let quote = text.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let mut end = 1;
    let bytes = text.as_bytes();
    while end < bytes.len() {
        match bytes[end] {
            // An escape in a basic string: the next character is part of the string
            b'\\' if quote == '"' => end += 2,
            b if b == quote as u8 => return Some((text[1..end].to_string(), (offset + 1, offset + end))),
            _ => end += 1,
        }
    }
    None
}

/// The string keys of an inline table, from the character after its `{`, and whether it says `workspace = true`.
/// `offset` is where `inside` starts on the line. Values that are not strings (a list of features, `true`) are passed over.
fn inline_table(inside: &str, line: usize, offset: usize) -> (Vec<Key>, bool) {
    let (mut keys, mut inherited) = (Vec::new(), false);
    let bytes = inside.as_bytes();
    let mut at = 0;
    loop {
        while at < bytes.len() && (bytes[at] == b',' || bytes[at].is_ascii_whitespace()) {
            at += 1;
        }
        if at >= bytes.len() || bytes[at] == b'}' {
            break;
        }
        let Some(equals) = inside[at..].find('=') else { break };
        let key = unquoted(&inside[at..at + equals]);
        at += equals + 1;
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if let Some((value, span)) = string(&inside[at..], offset + at) {
            at = span.1 - offset + 1;
            keys.push(Key { name: key, value, line, span });
            continue;
        }
        // Not a string: up to the comma or brace that ends it, outside any string or bracket inside it
        let start = at;
        let mut depth = 0usize;
        while at < bytes.len() {
            match bytes[at] {
                b'"' | b'\'' => match string(&inside[at..], 0) {
                    Some((_, (_, end))) => at += end,
                    None => at = bytes.len() - 1,
                },
                b'[' | b'{' => depth += 1,
                b']' if depth > 0 => depth -= 1,
                b'}' if depth > 0 => depth -= 1,
                b',' | b'}' if depth == 0 => break,
                _ => {}
            }
            at += 1;
        }
        if key == "workspace" && inside[start..at.min(inside.len())].trim() == "true" {
            inherited = true;
        }
    }
    (keys, inherited)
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
    let mut decided = Decided { changes: Vec::new(), refused: Vec::new(), seen: 0, files_seen: 0, from: None };
    let mut oldest: Option<(u64, u64, u64)> = None;
    for (index, file) in files.iter().enumerate() {
        let mut seen_here = false;
        for entry in &file.found {
            // A dependency is Hermet's when it has one of the names `hermet new` writes, or comes from one of the
            // repositories it writes (another crate of Hermet a site names itself)
            let by_name = targets.iter().find(|(names, _)| names.contains(&entry.name.as_str()));
            let by_git = entry.get("git").and_then(|git| targets.iter().find(|(_, source)| same_repository(source.git(), &git.value)));
            let Some((_, target)) = by_name.or(by_git) else { continue };
            if entry.inherited {
                continue;
            }
            decided.seen += 1;
            seen_here = true;
            let place = format!("{}:{}", file.shown, entry.line + 1);
            let expected = format!("expected {} = {}", entry.name, target.written());
            let (key, value) = target.pin();
            let other_pins: Vec<&str> = ["tag", "rev", "branch", "version"].into_iter().filter(|k| *k != key && entry.get(k).is_some()).collect();
            let what = if entry.get("path").is_some() {
                Some("a path".to_string())
            } else if entry.version_only {
                Some("a version from a registry".to_string())
            } else {
                match entry.get("git") {
                    None => Some("not from a git repository".to_string()),
                    Some(git) if !same_repository(target.git(), &git.value) => Some(format!("from another repository ({})", git.value)),
                    Some(_) if !other_pins.is_empty() => Some(format!("pinned by {}", other_pins.join(" and "))),
                    Some(_) if entry.get(key).is_none() => Some(format!("without a {key}")),
                    Some(_) => None,
                }
            };
            if let Some(what) = what {
                decided.refused.push(format!("{place}: {} is {what}; {expected}", entry.name));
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
                decided.changes.push(Change { file: index, line: pin.line, span: pin.span, name: entry.name.clone(), old: pin.value.clone(), new: value.to_string() });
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
fn version(tag: &str) -> Option<(u64, u64, u64)> {
    let mut parts = tag.strip_prefix('v')?.split('.').map(|p| p.parse::<u64>().ok());
    match (parts.next()?, parts.next()?, parts.next()?, parts.next()) {
        (Some(a), Some(b), Some(c), None) => Some((a, b, c)),
        _ => None,
    }
}

/// Two addresses of one repository: with or without a trailing `/` or `.git`, in any letter case.
fn same_repository(a: &str, b: &str) -> bool {
    let plain = |url: &str| url.trim_end_matches('/').trim_end_matches(".git").trim_end_matches('/').to_ascii_lowercase();
    plain(a) == plain(b)
}

/// The text of a file with its changes applied. Lines keep their endings; nothing else moves.
fn rewritten(text: &str, changes: &[&Change]) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    for (number, line) in text.split_inclusive('\n').enumerate() {
        // From the right, so that an earlier value's place is not moved by a later one on the same line
        let mut here: Vec<&&Change> = changes.iter().filter(|c| c.line == number).collect();
        here.sort_by_key(|c| std::cmp::Reverse(c.span.0));
        let mut line = line.to_string();
        for change in here {
            line.replace_range(change.span.0..change.span.1, &change.new);
        }
        out.push_str(&line);
    }
    out
}

/// Writes every changed file, or none: a file that cannot be written puts back the ones written before it.
fn write_all(files: &[File], changes: &[Change], changed_files: &[usize]) -> Result<(), String> {
    let mut written: Vec<&File> = Vec::new();
    for &index in changed_files {
        let file = &files[index];
        let mine: Vec<&Change> = changes.iter().filter(|c| c.file == index).collect();
        if let Err(e) = replace_file(&file.path, &rewritten(&file.text, &mine)) {
            let mut message = format!("cannot write {}: {e}", file.path.display());
            for before in written {
                match replace_file(&before.path, &before.text) {
                    Ok(()) => message.push_str(&format!("\n{} was put back as it was", before.shown)),
                    Err(e) => message.push_str(&format!("\n{} could NOT be put back ({e}): it is at the new version", before.shown)),
                }
            }
            return Err(message);
        }
        written.push(file);
    }
    Ok(())
}

/// Replaces a file's content in one step: the new text goes to a new file beside it, which then takes its name.
///
/// The file beside it is made by this call and by no one else: it is created only if no file of that name exists (a
/// file the owner keeps there, a backup say, is never opened or removed), under a name that carries this process's ID,
/// and it is the only thing removed when the step fails. It is given the permissions of the file it replaces before it
/// takes its name.
fn replace_file(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut tries = 0;
    let (beside, mut file) = loop {
        let beside = path.with_file_name(format!(".{name}.hermet-update-{}-{tries}", std::process::id()));
        match fs::OpenOptions::new().write(true).create_new(true).open(&beside) {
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
        File { path: PathBuf::from(shown), shown: shown.to_string(), text: text.to_string(), found: entries(text), cargo_reads: Vec::new() }
    }

    /// The manifest `hermet new` writes, at another tag and another commit of workers-rs.
    fn older(text: &str) -> String {
        let (tag, rev) = (crate::new::HERMET_TAG, crate::new::WORKER_REV);
        assert!(text.contains(tag) && text.contains(rev), "{text}");
        text.replace(tag, "v0.0.1").replace(rev, "0000000000000000000000000000000000000000")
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
        assert_eq!((decided.seen, decided.files_seen, decided.from.as_deref()), (4, 1, Some("0.0.1")));
        assert_eq!(rewritten(&old, &decided.changes.iter().collect::<Vec<_>>()), new);
        // And the site as this hermet new writes it has nothing to change
        let files = [file("Cargo.toml", &new)];
        let decided = decide(&files);
        assert!(decided.changes.is_empty() && decided.refused.is_empty() && decided.seen == 4);
    }

    #[test]
    fn what_is_around_a_value_stays_as_it_is() {
        let (git, tag) = (crate::new::HERMET_GIT, crate::new::HERMET_TAG);
        let old = format!(
            "[package]\nname = \"site\"\nversion = \"0.0.1\"   # the site's own version, not Hermet's\r\n\n[dependencies]\n  hermet   = {{ features = [\"a,b\", \"}}\"], tag = \"v0.0.1\" ,git=\"{git}\" }} # keep me\n\n[build-dependencies.hermet-build]\n# a comment\ngit = '{git}.git'\ntag = 'v0.0.2'\n\n[features]\nhermet = []\n"
        );
        let new = apply(&old).unwrap();
        assert_eq!(new, old.replace("tag = \"v0.0.1\" ,", &format!("tag = \"{tag}\" ,")).replace("tag = 'v0.0.2'", &format!("tag = '{tag}'")));
        // The package's own version and the feature named hermet were not read as dependencies
        assert!(new.contains("version = \"0.0.1\"   # the site's own version") && new.contains("hermet = []"));
    }

    #[test]
    fn every_way_a_dependency_is_written() {
        let (git, tag, worker_git, rev) = (crate::new::HERMET_GIT, crate::new::HERMET_TAG, crate::new::WORKER_GIT, crate::new::WORKER_REV);
        let old = format!(
            "[workspace.dependencies]\nhermet = {{ git = \"{git}\", tag = \"v0.0.1\" }}\n\n[dependencies]\nhermet.workspace = true\nhermet-config = {{ workspace = true }}\nrenamed = {{ package = \"hermet-build\", git = \"{git}/\", tag = \"v0.0.1\" }}\nhermet-syntax = {{ git = \"{git}\", tag = \"v0.0.1\" }}\nserde = \"1\"\n\n[target.'cfg(target_arch = \"wasm32\")'.dependencies.worker]\ngit = \"{worker_git}\"\nrev = \"0000000000000000000000000000000000000000\"\n"
        );
        let files = [file("Cargo.toml", &old)];
        let decided = decide(&files);
        assert!(decided.refused.is_empty(), "{:?}", decided.refused);
        // The two that only say `workspace = true` are not counted; another crate from Hermet's repository is moved too
        let moved: Vec<(&str, &str)> = decided.changes.iter().map(|c| (c.name.as_str(), c.new.as_str())).collect();
        assert_eq!(moved, [("hermet", tag), ("hermet-build", tag), ("hermet-syntax", tag), ("worker", rev)]);
        assert_eq!(decided.seen, 4);
    }

    #[test]
    fn a_line_the_owner_changed_stops_everything() {
        let (git, tag, worker_git) = (crate::new::HERMET_GIT, crate::new::HERMET_TAG, crate::new::WORKER_GIT);
        let cases: [(String, &str); 9] = [
            ("hermet = { path = \"../hermet/crates/hermet\" }".to_string(), "hermet is a path"),
            (format!("hermet = {{ git = \"{git}\", branch = \"main\" }}"), "hermet is pinned by branch"),
            (format!("hermet = {{ git = \"{git}\", rev = \"c97a057\" }}"), "hermet is pinned by rev"),
            (format!("hermet = {{ git = \"{git}\", tag = \"v0.0.1\", rev = \"c97a057\" }}"), "hermet is pinned by rev"),
            (format!("hermet = {{ git = \"{git}\" }}"), "hermet is without a tag"),
            ("hermet = { git = \"https://example.com/fork/hermet\", tag = \"v0.0.1\" }".to_string(), "hermet is from another repository (https://example.com/fork/hermet)"),
            ("hermet-build = \"0.0.1\"".to_string(), "hermet-build is a version from a registry"),
            (format!("hermet = {{ git = \"{git}\", tag = \"nightly\" }}"), "hermet is at the tag nightly, which is not a version of Hermet"),
            (format!("worker = {{ git = \"{worker_git}\", tag = \"v0.9.0\" }}"), "worker is pinned by tag"),
        ];
        for (line, said) in cases {
            // A good line beside it is not changed either: the caller writes nothing when anything is refused
            let text = format!("[dependencies]\nhermet-config = {{ git = \"{git}\", tag = \"v0.0.1\" }}\n{line}\n");
            let refused = apply(&text).unwrap_err();
            assert!(refused.len() == 1 && refused[0].starts_with("Cargo.toml:3: ") && refused[0].contains(said) && refused[0].contains("expected "), "{line}: {refused:?}");
        }
        // The expected form is the one hermet new writes
        let refused = apply("[dependencies]\nhermet = { path = \"x\" }\n").unwrap_err();
        assert!(refused[0].ends_with(&format!("expected hermet = {{ git = \"{git}\", tag = \"{tag}\" }}")), "{refused:?}");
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
        assert_eq!(decided.changes.iter().map(|c| (c.name.as_str(), c.line)).collect::<Vec<_>>(), [("hermet", 3), ("hermet-config", 4), ("hermet-build", 8)]);
        // The one under [build-dependencies] that only says workspace = true is another entry, and is not counted
        assert_eq!(decided.seen, 3);
        assert_eq!(apply(&old).unwrap(), old.replace("v0.0.1", tag));

        // The same manifest with the dotted one on a branch: the inline one beside it is not moved either
        let refused = apply(&format!("[dependencies]\nhermet.git = \"{git}\"\nhermet.branch = \"main\"\nhermet-build = {{ git = \"{git}\", tag = \"v0.0.1\" }}\n")).unwrap_err();
        assert!(refused.len() == 1 && refused[0].starts_with("Cargo.toml:2: hermet is pinned by branch"), "{refused:?}");
        // Half of one (the tag alone, or the repository alone) is not what hermet new writes
        let refused = apply("[dependencies]\nhermet.tag = \"v0.0.1\"\n").unwrap_err();
        assert!(refused[0].contains("hermet is not from a git repository"), "{refused:?}");
        let refused = apply(&format!("[dependencies]\nhermet.git = \"{git}\"\n")).unwrap_err();
        assert!(refused[0].contains("hermet is without a tag"), "{refused:?}");

        assert_eq!(dotted_key("hermet.git"), Some(("hermet".to_string(), "git".to_string())));
        assert_eq!(dotted_key("'a.b' . \"tag\""), Some(("a.b".to_string(), "tag".to_string())));
        assert_eq!((dotted_key("hermet"), dotted_key("\"a.b\""), dotted_key("a.b.c"), dotted_key("a.")), (None, None, None, None));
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
        assert_eq!((decided.seen, decided.changes.iter().map(|c| c.line).collect::<Vec<_>>()), (1, vec![1]));
        assert_eq!(apply(&old).unwrap(), old.replacen("v0.0.1", tag, 1));

        let table = |line: &str| header(line).as_deref().and_then(dependency_table).map(|name| name.map(str::to_string));
        for header in ["[dependencies]", "[dev-dependencies]", "[build-dependencies]", "[workspace.dependencies]", "[target.'cfg(unix)'.dependencies]", "[target.x86_64-unknown-linux-gnu.build-dependencies]"] {
            assert_eq!(table(header), Some(None), "{header}");
        }
        for header in ["[dependencies.hermet]", "[workspace.dependencies.hermet]", "[target.'cfg(unix)'.dev-dependencies.hermet]"] {
            assert_eq!(table(header), Some(Some("hermet".to_string())), "{header}");
        }
        for header in ["[package.metadata.dependencies]", "[package.metadata.dependencies.hermet]", "[workspace.dev-dependencies]", "[workspace.metadata.dependencies]", "[target.dependencies]", "[dependencies.hermet.features]", "[patch.crates-io]", "[features]"] {
            assert_eq!(table(header), None, "{header}");
        }
    }

    /// The file beside the manifest is this call's own: a file the owner keeps there is neither written nor removed,
    /// and the manifest keeps its permissions.
    #[test]
    fn replacing_a_file_touches_no_other_file_and_keeps_its_permissions() {
        let dir = std::env::temp_dir().join(format!("hermet-update-replace-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let manifest = dir.join("Cargo.toml");
        fs::write(&manifest, "old\n").unwrap();
        // Files of the names a replacement could use, the first of this process's own among them
        let mine = dir.join(format!(".Cargo.toml.hermet-update-{}-0", std::process::id()));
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
            assert_eq!(fs::metadata(&manifest).unwrap().permissions().mode() & 0o777, 0o640);
        }
        let mut names: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, [mine.file_name().unwrap().to_string_lossy().into_owned(), "Cargo.toml".to_string(), "Cargo.toml.hermet-update".to_string()]);
        assert_eq!((fs::read_to_string(dir.join("Cargo.toml.hermet-update")).unwrap(), fs::read_to_string(&mine).unwrap()), ("the owner's backup\n".to_string(), "the owner's backup\n".to_string()));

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
        assert!(decided.refused.len() == 1 && decided.refused[0].starts_with("Cargo.toml: Cargo reads a dependency on hermet in this file"), "{:?}", decided.refused);
        // One that only says workspace = true is found
        let mut files = [file("Cargo.toml", "[dependencies]\nhermet.workspace = true\n")];
        files[0].cargo_reads = vec!["hermet".to_string()];
        assert!(decide(&files).refused.is_empty());

        assert!(is_hermets("hermet", None) && is_hermets("worker", Some("registry+https://github.com/rust-lang/crates.io-index")));
        assert!(is_hermets("hermet-syntax", Some("git+https://github.com/toshi-kuji/hermet?tag=v0.1.0")) && is_hermets("x", Some("git+https://github.com/Toshi-Kuji/hermet.git#abc")));
        assert!(!is_hermets("serde", Some("registry+https://github.com/rust-lang/crates.io-index")) && !is_hermets("x", Some("git+https://github.com/toshi-kuji/hermet-other?tag=v1")) && !is_hermets("x", None));
    }

    #[test]
    fn a_site_newer_than_this_hermet_is_not_moved_back() {
        let git = crate::new::HERMET_GIT;
        let refused = apply(&format!("[dependencies]\nhermet = {{ git = \"{git}\", tag = \"v999.0.0\" }}\n")).unwrap_err();
        assert!(refused[0].contains("hermet is at v999.0.0, newer than this hermet") && refused[0].contains("cargo install hermet-cli --version 999.0.0 --locked"), "{refused:?}");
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
        assert_eq!((decided.from.as_deref(), decided.changes.len(), decided.seen, decided.files_seen), (Some("0.0.2"), 2, 3, 2));
        assert_eq!(decided.changes.iter().map(|c| (c.file, c.line)).collect::<Vec<_>>(), [(0, 1), (1, 1)]);
    }

    #[test]
    fn the_parts_of_a_header_and_of_a_line() {
        assert_eq!(header("[dependencies]"), Some(vec!["dependencies".to_string()]));
        assert_eq!(header("[ target.'cfg(unix)'.\"build-dependencies\" . hermet ] # x"), Some(["target", "cfg(unix)", "build-dependencies", "hermet"].map(String::from).to_vec()));
        assert_eq!(header("[[bin]]"), None);
        assert_eq!(key_value("  # a comment"), None);
        assert_eq!(key_value("a = 1"), Some(("a", "1", 4)));
        assert_eq!(string("\"a\\\"b\" rest", 10), Some(("a\\\"b".to_string(), (11, 15))));
        assert_eq!(version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!((version("1.2.3"), version("v1.2"), version("v1.2.3.4"), version("v1.2.x")), (None, None, None, None));
        assert!(same_repository("https://github.com/A/b", "https://github.com/a/B.git/") && !same_repository("https://github.com/a/b", "https://github.com/a/bc"));
        assert_eq!((short("v0.1.0"), short("123b3a7023db1cea8768c93561eb459d6f273bf0")), ("v0.1.0", "123b3a7"));
    }
}
