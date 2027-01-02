//! `assets/`: the images and fonts of a site, of which only the ones the site names are published (Issue #730).
//!
//! What names a file is `hermet::asset_url!("img/logo.png")` in the site's Rust, or `url("img/logo.png")` in its CSS.
//! The CSS is read by the build script, before the site is compiled. Which `asset_url!` there are is known only to the
//! compiler (an alias, `cfg`, a call from another macro), so each one writes its file into a section of the Worker's
//! Wasm ([`hermet_syntax::ASSETS_SECTION`]), and the commands that build the site come here after compiling
//! ([`publish`]). The source is never searched to decide what is published.
//!
//! Code compiled only for the build machine is not in that Wasm. The render program of static generation tells the files
//! it came across, and they are published before its pages are checked ([`publish_rendered`]).
//!
//! **A site that has `static/` uses that folder, as before, and `assets/` is ignored** ([`in_use`]): a site made before
//! this can keep files of its own in a folder of that name, and updating Hermet publishes none of them. A site without
//! `static/` publishes none of them either, because nothing in it names one.
//!
//! Two things that a build script writes before compiling depend on the files `asset_url!` names, which are not known yet.
//! [`publish`] writes them into the built Wasm ([`settled`]), so a file nobody names changes neither:
//! - **The Content-Security-Policy**, which allows the site's own images or fonts when it names one
//!   ([`hermet_syntax::ASSETS_POLICY_MARK`]). The headers of generated pages get the same ([`publish_rendered`]).
//! - **`Generated::html_key`**, under which a page is kept across deploys, which has the references in it.
//!
//! One thing cannot wait: whether the configuration serves the public directory. For `asset_url!` that goes by the text of
//! the source ([`has_macro`]). A reference it does not tell stops the build; the text alone gives an empty directory.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use crate::{target, Diagnostic, StaticFile, PUBLIC_DIR};
use hermet_syntax::StaticKind;

/// The folder of a site's images and fonts.
pub const ASSETS_DIR: &str = "assets";

/// The folder's deprecated name. It is removed in 1.0.0 (Issue #731).
pub const STATIC_DIR: &str = "static";

/// The rule of every file served under `/static/`: a year's cache, because the names contain a hash of the contents.
pub(crate) const HEADERS_RULE: &str = "/static/*\n  Cache-Control: public, max-age=31536000, immutable\n  X-Content-Type-Options: nosniff\n";

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Whether the site uses `assets/`: it has the folder, and no `static/`.
pub fn in_use(root: &Path) -> bool {
    exists(&root.join(ASSETS_DIR)) && !exists(&root.join(STATIC_DIR))
}

/// The name of the folder a site's `url(…)` is read from, for messages.
pub(crate) fn folder(root: &Path) -> &'static str {
    if exists(&root.join(STATIC_DIR)) {
        STATIC_DIR
    } else {
        ASSETS_DIR
    }
}

/// The warning for a site that has a `static/` folder: one for the site, whether its Rust or only its CSS names the
/// files. `None` without the folder.
pub fn static_deprecated(root: &Path) -> Option<Diagnostic> {
    if !exists(&root.join(STATIC_DIR)) {
        return None;
    }
    let fix = if exists(&root.join(ASSETS_DIR)) {
        "this site already has an assets/ folder, which Hermet does not use while static/ is there. Look at what is in it first, and move what is not for the site to a folder of another name.\nThen move the files of static/ into assets/, delete static/, and replace static_url! with asset_url!.\nOnly referenced files in assets/ are published."
    } else {
        "Rename static/ to assets/ and replace static_url! with asset_url!.\nOnly referenced files in assets/ are published."
    };
    Some(
        Diagnostic::new(
            "static.deprecated",
            "static/",
            "static/ is deprecated and will be removed in Hermet 1.0.0",
        )
        .fix(fix)
        .warning(),
    )
}

/// Reads one file of `assets/` that the site names. `Ok(None)` if it is not there. What is not named is never read.
///
/// Symbolic links are refused, as in `public/`: a link could publish a file from outside the folder.
pub(crate) fn read(root: &Path, rel: &str) -> Result<Option<StaticFile>, String> {
    if let Some(problem) = crate::static_problem(ASSETS_DIR, rel) {
        return Err(problem);
    }
    let kind = hermet_syntax::static_kind(rel)
        .expect("checked by static_problem")
        .0;
    let mut path = root.join(ASSETS_DIR);
    for part in std::iter::once(None).chain(rel.split('/').map(Some)) {
        path.extend(part);
        match fs::symlink_metadata(&path) {
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => return Ok(None),
            Err(e) => return Err(format!("cannot read {ASSETS_DIR}/{rel}: {e}")),
            Ok(m) if m.file_type().is_symlink() => return Err(format!("{ASSETS_DIR}/{rel}: symbolic links are not allowed. Put the file itself in {ASSETS_DIR}/ (the link target would be served without authentication)")),
            Ok(_) => {}
        }
    }
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(&path).map_err(|e| format!("cannot read {ASSETS_DIR}/{rel}: {e}"))?;
    Ok(Some(StaticFile {
        url: hermet_syntax::static_url(rel, &bytes),
        rel: rel.to_string(),
        kind,
        bytes,
    }))
}

/// The files of `assets/` that the site's CSS names: a `url("…")` in a `<style>` of a template (`templates`: path under
/// `src/`, and the file without its scripts) or in `src/global.css`. A path that names no file is left for the CSS to
/// report, with its place; so is CSS that cannot be read.
pub(crate) fn named_in_css(
    root: &Path,
    templates: &[(String, hermet_syntax::Extracted)],
) -> Result<Vec<StaticFile>, String> {
    let mut css: Vec<String> = templates
        .iter()
        .filter(|(_, extracted)| extracted.html.to_ascii_lowercase().contains("url("))
        .filter_map(|(rel, extracted)| hermet_syntax::scope_file(rel, &extracted.html).ok())
        .map(|scoped| scoped.css)
        .collect();
    css.extend(fs::read_to_string(root.join("src/global.css")).ok());
    let named: BTreeSet<String> = css
        .iter()
        .filter_map(|css| hermet_syntax::css::static_urls(css).ok())
        .flatten()
        .map(|url| url.path)
        .collect();
    let mut files = Vec::new();
    let mut problems = Vec::new();
    for rel in named {
        if let Some(problem) = crate::static_problem(ASSETS_DIR, &rel) {
            // The file is there and cannot be served. For a path that is none of a file here (../, https:), or a
            // missing one, the CSS says what it takes
            if hermet_syntax::static_rel_ok(&rel) && root.join(ASSETS_DIR).join(&rel).is_file() {
                problems.push(problem);
            }
            continue;
        }
        match read(root, &rel) {
            Ok(found) => files.extend(found),
            Err(problem) => problems.push(problem),
        }
    }
    if problems.is_empty() {
        Ok(files)
    } else {
        Err(problems.join("\n"))
    }
}

/// Whether a Rust file of the site has the word `asset_url`: the site may name a file of `assets/`, so the configuration has
/// to serve the public directory. Nothing is published, and no policy is decided, by this.
pub(crate) fn has_macro(source: &str) -> bool {
    let part_of_name = |c: char| c.is_alphanumeric() || c == '_';
    source.match_indices("asset_url").any(|(at, word)| {
        !source[..at].ends_with(part_of_name)
            && !source[at + word.len()..].starts_with(part_of_name)
    })
}

/// The kinds of files that `asset_url!` names.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Kinds {
    images: bool,
    fonts: bool,
}

impl Kinds {
    fn of<'a>(rels: impl Iterator<Item = &'a String>) -> Self {
        let mut kinds = Self::default();
        for rel in rels {
            match hermet_syntax::static_kind(rel) {
                Some((StaticKind::Image, _)) => kinds.images = true,
                Some((StaticKind::Font, _)) => kinds.fonts = true,
                None => {}
            }
        }
        kinds
    }

    fn or(self, other: Self) -> Self {
        Self {
            images: self.images || other.images,
            fonts: self.fonts || other.fonts,
        }
    }
}

/// What the build script writes for `hermet::generated!()` to put into the section: the files the CSS names, the
/// length of the policy, whether the public directory is served, and the key. Empty on a site that does not use `assets/`.
pub(crate) fn section(css: &[StaticFile], policy: &str, serves: bool, key: &str) -> String {
    let mut text: String = css
        .iter()
        .map(|f| format!("css {}\t{}\n", f.rel, f.url))
        .collect();
    let more =
        |images, fonts| hermet_syntax::csp_with_files(policy, images, fonts).len() - policy.len();
    text.push_str(&format!(
        "policy {} {} {}\n",
        policy.len(),
        more(true, false),
        more(false, true)
    ));
    if serves {
        text.push_str("serves\n");
    }
    text.push_str(&format!("key {key}\n"));
    text
}

/// What a built Worker's Wasm says of `assets/`.
#[derive(Debug, Default, PartialEq)]
struct Named {
    /// Path in `assets/` and URL, from `asset_url!`
    rust: BTreeSet<(String, String)>,
    /// The same, from the CSS
    css: BTreeSet<(String, String)>,
    /// The length of the policy the build script wrote, and what images and fonts add to it
    policy: [usize; 3],
    serves: bool,
    key: Option<String>,
}

impl Named {
    fn take(&mut self, wasm: &[u8]) -> Result<(), String> {
        let lines = target::assets_lines(wasm)?;
        self.take_lines(lines.iter().map(String::as_str))
    }

    fn take_lines<'a>(&mut self, lines: impl IntoIterator<Item = &'a str>) -> Result<(), String> {
        for line in lines {
            let file = |text: &str| {
                text.split_once('\t')
                    .map(|(rel, url)| (rel.to_string(), url.to_string()))
            };
            let known = match line.split_once(' ') {
                Some(("rust", rest)) => file(rest).map(|f| {
                    self.rust.insert(f);
                }),
                Some(("css", rest)) => file(rest).map(|f| {
                    self.css.insert(f);
                }),
                Some(("policy", bytes)) => bytes
                    .split(' ')
                    .map(|n| n.parse().ok())
                    .collect::<Option<Vec<usize>>>()
                    .and_then(|all| all.try_into().ok())
                    .map(|all| self.policy = all),
                None if line == "serves" => {
                    self.serves = true;
                    Some(())
                }
                Some(("key", key)) => {
                    self.key = Some(key.to_string());
                    Some(())
                }
                _ => None,
            };
            known.ok_or_else(|| {
                format!(
                    "the built Worker's section {} is not one this version of Hermet reads",
                    hermet_syntax::ASSETS_SECTION
                )
            })?;
        }
        Ok(())
    }

    fn urls(&self) -> impl Iterator<Item = &String> {
        self.rust.iter().chain(&self.css).map(|(_, url)| url)
    }
}

/// The URLs of the files of `assets/` that a built Worker names, read from its Wasm: each has to be in the public
/// directory. Empty for a site that does not use the folder.
pub fn urls_in_wasm(wasm: &[u8]) -> Result<BTreeSet<String>, String> {
    let mut named = Named::default();
    named.take(wasm)?;
    Ok(named.urls().cloned().collect())
}

/// The Wasm files in the folder of the Worker's main module (`main`, as the configuration has it: `build/index.js`).
fn wasm_files(root: &Path, main: &str) -> Result<Vec<std::path::PathBuf>, String> {
    let dir = root.join(main);
    let dir = dir.parent().unwrap_or(root);
    let e = |e: std::io::Error| format!("cannot read {}: {e}", dir.display());
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).map_err(e)? {
        let path = entry.map_err(e)?.path();
        if path.extension().is_some_and(|x| x == "wasm") {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// One Wasm binary read once from disk and inspected in a single pass.
struct LoadedWasm {
    path: std::path::PathBuf,
    bytes: Vec<u8>,
    named: Named,
    public_files: BTreeSet<String>,
    data_ranges: Vec<std::ops::Range<usize>>,
}

/// Called when the Worker has been built, on every build: publishes the files of `assets/` that the site names, takes
/// away the ones it no longer names, and puts the references into the key of the pages kept across deploys. Nothing is
/// done on a site that does not use `assets/`.
///
/// `main`: the Worker's main module, relative to the site's folder. Its Wasm is beside it.
pub fn publish(root: &Path, main: &str, base_path: &str) -> Result<(), String> {
    publish_with_kinds(root, main, base_path).map(|_| ())
}

/// Same as [`publish`], returning the [`Kinds`] of `assets/` files named by `asset_url!` in the Worker so static
/// generation can pass them directly to [`publish_rendered`] without re-reading `.wasm` files.
pub(crate) fn publish_with_kinds(
    root: &Path,
    main: &str,
    base_path: &str,
) -> Result<Kinds, String> {
    if !in_use(root) {
        return Ok(Kinds::default());
    }
    let wasm = wasm_files(root, main)?;
    let mut loaded = Vec::with_capacity(wasm.len());
    let mut all_named = Named::default();
    for path in wasm {
        let bytes = fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let sections = target::inspect_wasm_assets(&bytes)?;
        let mut file_named = Named::default();
        file_named.take_lines(sections.assets_lines.iter().map(String::as_str))?;
        all_named.take_lines(sections.assets_lines.iter().map(String::as_str))?;
        loaded.push(LoadedWasm {
            path,
            bytes,
            named: file_named,
            public_files: sections.public_files,
            data_ranges: sections.data_ranges,
        });
    }
    let kinds = publish_named(root, &all_named, base_path)?;
    // The files under /static/ that are no longer named go. The ones of the build itself there (the font CSS) stay
    if all_named.key.is_some() {
        let mut keep: BTreeSet<String> = all_named.urls().cloned().collect();
        for file in &loaded {
            keep.extend(file.public_files.iter().cloned());
        }
        clear(&root.join(PUBLIC_DIR), &keep)?;
    }
    for mut file in loaded {
        if settle_in_place(&mut file.bytes, &file.named, &file.data_ranges)? {
            fs::write(&file.path, &file.bytes)
                .map_err(|e| format!("cannot write {}: {e}", file.path.display()))?;
        }
    }
    Ok(kinds)
}

/// [`publish`] for a build that makes no Worker to send (`hermet check --full`): the Wasm files are given, and are not
/// written to. The build script may have written the public directory again, for the Worker of the last build too, so the
/// files are added to it; none is taken away. Returns the files of `assets/` that nothing names, as paths in the folder.
pub fn publish_for_check(root: &Path, wasm: &Path, base_path: &str) -> Result<Vec<String>, String> {
    if !in_use(root) {
        return Ok(Vec::new());
    }
    let bytes = fs::read(wasm).map_err(|e| format!("cannot read {}: {e}", wasm.display()))?;
    let mut named = Named::default();
    named.take(&bytes)?;
    publish_named(root, &named, base_path)?;
    if named.key.is_none() {
        return Ok(Vec::new());
    }
    let named: BTreeSet<&String> = named
        .rust
        .iter()
        .chain(&named.css)
        .map(|(r, _)| r)
        .collect();
    let mut all = Vec::new();
    list(&root.join(ASSETS_DIR), "", &mut all)
        .map_err(|e| format!("cannot read {ASSETS_DIR}/: {e}"))?;
    all.retain(|rel| !named.contains(rel));
    all.sort();
    Ok(all)
}

/// The files in `dir`, as paths in it, without the ones whose name starts with a `.`. A link is listed, not followed.
fn list(dir: &Path, at: &str, found: &mut Vec<String>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let rel = format!("{at}{name}");
        if entry.file_type()?.is_dir() {
            list(&entry.path(), &format!("{rel}/"), found)?;
        } else {
            found.push(rel);
        }
    }
    Ok(())
}

fn publish_named(root: &Path, named: &Named, base_path: &str) -> Result<Kinds, String> {
    let kinds = Kinds::of(named.rust.iter().map(|(rel, _)| rel));
    // No line of the build script: a build that only checks the code, or a hermet crate older than this. The public
    // directory is left as it is
    if named.key.is_none() {
        return Ok(kinds);
    }
    let mut files = BTreeMap::new();
    for (rel, url) in named.rust.iter().chain(&named.css) {
        let file = named_file(root, rel, url)?;
        files.insert(file.url.clone(), file);
    }
    if let (Some((rel, _)), false) = (named.rust.first(), named.serves) {
        return Err(format!("{ASSETS_DIR}/{rel} is named with asset_url!, and the site's configuration does not serve files: Hermet adds that when a .rs file under src/ has the text asset_url. Write the asset_url! in a file under src/"));
    }
    // The build script checked its own policy (check_csp_size). Here the files of asset_url! are added to it
    let [written, images, fonts] = named.policy;
    let length =
        written + if kinds.images { images } else { 0 } + if kinds.fonts { fonts } else { 0 };
    if length > hermet_syntax::CSP_LIMIT {
        return Err(format!("the CSP header is {length} bytes with the files of {ASSETS_DIR}/ that asset_url! names, over the limit of {} bytes. Merge <style> elements to reduce the number of hashes", hermet_syntax::CSP_LIMIT));
    }
    // The setting that serves the folder may be there for a site that names nothing in the end
    if named.serves {
        let public = root.join(PUBLIC_DIR);
        fs::create_dir_all(&public)
            .map_err(|e| format!("cannot create {}: {e}", public.display()))?;
    }
    write(root, files.values(), base_path)?;
    Ok(kinds)
}

/// The files the render program of static generation named (`list`: [`hermet_syntax::PRERENDER_ASSETS_ENV`]), published
/// beside the ones of the Worker. `main` as for [`publish`]. `out` is what the program wrote: the policy of its pages is
/// completed there. When `worker_kinds` is supplied (from [`publish_with_kinds`]), `.wasm` files are not re-read.
pub(crate) fn publish_rendered(
    root: &Path,
    main: &str,
    list: &Path,
    out: &Path,
    base_path: &str,
    worker_kinds: Option<Kinds>,
) -> Result<(), String> {
    let text = match fs::read_to_string(list) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("cannot read {}: {e}", list.display())),
    };
    if !in_use(root) && text.is_empty() {
        return Ok(());
    }
    let site = fs::canonicalize(root).ok();
    let mut files = Vec::new();
    for line in text.lines() {
        let mut parts = line.split('\t');
        let (Some(package), Some(rel), Some(url)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(format!(
                "{} has a line that cannot be read: {line}",
                list.display()
            ));
        };
        if fs::canonicalize(package).ok() != site {
            return Err(format!("{ASSETS_DIR}/{rel} is named with asset_url! in {package}, and only the files of the site's own {ASSETS_DIR}/ are served. A render package of its own cannot use asset_url! yet: put the file in the site's public/ and name it by its URL"));
        }
        files.push(named_file(root, rel, url)?);
    }
    write(root, files.iter(), base_path)?;
    // What the generated pages may load: the files the program named, and the ones of the Worker, whose Server Islands
    // are put into these pages
    let worker_kinds = match worker_kinds {
        Some(kinds) => kinds,
        None => {
            let mut named = Named::default();
            for path in wasm_files(root, main)? {
                let bytes =
                    fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
                named.take(&bytes)?;
            }
            Kinds::of(named.rust.iter().map(|(rel, _)| rel))
        }
    };
    let rendered_kinds = Kinds::of(files.iter().map(|file| &file.rel));
    allow_in_headers(&out.join("_headers"), rendered_kinds.or(worker_kinds))
}

/// Adds `kinds` to every Content-Security-Policy of the `_headers` that the render program wrote.
fn allow_in_headers(path: &Path, kinds: Kinds) -> Result<(), String> {
    if kinds == Kinds::default() || !path.is_file() {
        return Ok(());
    }
    let e = |e: std::io::Error| format!("cannot change {}: {e}", path.display());
    let text = fs::read_to_string(path).map_err(e)?;
    let mut new = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        match line.split_once(':') {
            Some((name, policy))
                if line.starts_with([' ', '\t'])
                    && name.trim().eq_ignore_ascii_case("content-security-policy") =>
            {
                let policy =
                    hermet_syntax::csp_with_files(policy.trim(), kinds.images, kinds.fonts);
                crate::check_csp_size(&policy)?;
                new.push_str(&format!("{name}: {policy}\n"));
            }
            _ => new.push_str(line),
        }
    }
    fs::write(path, new).map_err(e)
}

/// The file of `assets/` at `rel`, which has to be the one the code was compiled with (`url` has the hash of its contents).
fn named_file(root: &Path, rel: &str, url: &str) -> Result<StaticFile, String> {
    match read(root, rel)? {
        Some(file) if file.url == url => Ok(file),
        Some(_) => Err(format!("{ASSETS_DIR}/{rel} is not the file the site was compiled with: it changed during the build (run the command again), or another package has a file of that name (asset_url! can only be used in the site's own package)")),
        None => Err(format!("{ASSETS_DIR}/{rel} is named with asset_url! and is not in the site's {ASSETS_DIR}/: it was removed during the build, or asset_url! is in another package (it can only be used in the site's own package)")),
    }
}

/// Removes the files under `/static/` in the public directory that are not in `keep` (URLs).
fn clear(public: &Path, keep: &BTreeSet<String>) -> Result<(), String> {
    let dir = public.join(STATIC_DIR);
    if !dir.is_dir() {
        return Ok(());
    }
    let mut there = Vec::new();
    let e = |e: std::io::Error| format!("cannot clear {}: {e}", dir.display());
    list(&dir, "/static/", &mut there).map_err(e)?;
    for url in there.iter().filter(|url| !keep.contains(*url)) {
        fs::remove_file(public.join(&url[1..])).map_err(e)?;
    }
    Ok(())
}

/// Writes the files to the public directory, and to `_headers` the rules they need that are not in it yet.
fn write<'a>(
    root: &Path,
    files: impl Iterator<Item = &'a StaticFile>,
    base_path: &str,
) -> Result<(), String> {
    let public = root.join(PUBLIC_DIR);
    let e = |e: std::io::Error| format!("cannot write the {ASSETS_DIR}/ files: {e}");
    let mut rules = Vec::new();
    for file in files {
        let to = public.join(file.url.trim_start_matches('/'));
        fs::create_dir_all(to.parent().unwrap_or(&public)).map_err(e)?;
        fs::write(to, &file.bytes).map_err(e)?;
        rules.push(format!("{base_path}{HEADERS_RULE}"));
        if file.rel.ends_with(".svg") {
            rules.push(hermet_syntax::prerender::svg_rule());
        }
    }
    if rules.is_empty() {
        return Ok(());
    }
    let path = public.join("_headers");
    let before = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(why) => return Err(e(why)),
    };
    let mut headers = before.clone();
    for rule in rules {
        if !headers.contains(&rule) {
            if !headers.is_empty() && !headers.ends_with('\n') {
                headers.push('\n');
            }
            headers.push_str(&rule);
        }
    }
    if headers != before {
        fs::write(&path, headers).map_err(e)?;
    }
    Ok(())
}

/// Patches the Wasm buffer in place with what the compiler decided about `asset_url!`. Returns `true` when any byte
/// changed.
/// - The kinds of files it names, for the policy ([`hermet_syntax::ASSETS_POLICY_MARK`])
/// - The references in `Generated::html_key`, so that a page kept across deploys is rendered again when a file it can name
///   has changed
///
/// The build script gives the key before the site is compiled, and says which it gave (the `key` line). The new key is a
/// hash of that one and of the URLs, which have the hash of each file's contents in them. It has the same length, so it is
/// written over the first one where the module's data has it, and nothing else in the Wasm moves.
fn settle_in_place(
    wasm: &mut [u8],
    named: &Named,
    data_ranges: &[std::ops::Range<usize>],
) -> Result<bool, String> {
    let Some(key) = named.key.as_ref().filter(|_| !named.rust.is_empty()) else {
        return Ok(false);
    };
    let mut text = format!("{key}\n");
    for (_, url) in &named.rust {
        text.push_str(&format!("{url}\n"));
    }
    let new = crate::hex(&hermet_syntax::sha256(text.as_bytes())[..16]);
    if new.len() != key.len() {
        return Err(
            "the built Worker's key of its HTML is not one this version of Hermet reads"
                .to_string(),
        );
    }
    let kinds = Kinds::of(named.rust.iter().map(|(rel, _)| rel));
    let digit = |on: bool| if on { b'1' } else { b'0' };
    let key_bytes = key.as_bytes();
    let new_bytes = new.as_bytes();
    let mark = hermet_syntax::ASSETS_POLICY_MARK.as_bytes();
    let digits = [digit(kinds.images), b' ', digit(kinds.fonts)];
    let mut marked = false;
    let mut changed = false;
    for range in data_ranges {
        let data = &mut wasm[range.clone()];
        let mut pos = 0;
        while pos + key_bytes.len() <= data.len() {
            let Some(rel) = find_subslice(&data[pos..], key_bytes) else {
                break;
            };
            let at = pos + rel;
            let target = &mut data[at..at + key_bytes.len()];
            if target != new_bytes {
                target.copy_from_slice(new_bytes);
                changed = true;
            }
            pos = at + key_bytes.len();
        }
        let mut pos = 0;
        while pos + mark.len() <= data.len() {
            let Some(rel) = find_subslice(&data[pos..], mark) else {
                break;
            };
            let at = pos + rel + mark.len();
            if at + digits.len() <= data.len() {
                let target = &mut data[at..at + digits.len()];
                if target != digits {
                    target.copy_from_slice(&digits);
                    changed = true;
                }
                marked = true;
            }
            pos = at;
        }
    }
    if !marked {
        return Err(format!("the built Worker does not say where its Content-Security-Policy takes the files of {ASSETS_DIR}/. Use the same version of hermet and hermet-build in Cargo.toml"));
    }
    Ok(changed)
}

/// First offset in `haystack` where `needle` occurs, without allocating.
fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    let (&first, rest) = needle.split_first()?;
    let limit = haystack.len().checked_sub(needle.len())?;
    let mut i = 0;
    while i <= limit {
        let offset = haystack[i..=limit].iter().position(|&b| b == first)?;
        let at = i + offset;
        if haystack[at + 1..at + needle.len()] == *rest {
            return Some(at);
        }
        i = at + 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        build, public_folders, tests::test_config, try_generate_parts, ConfigSource, Site,
    };

    /// A site in a folder of its own, removed at the end.
    struct Folder(std::path::PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl Folder {
        fn new(name: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("hermet-assets-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let site = Self(root);
            site.put("Cargo.toml", "[package]\nname = \"x\"\n");
            site.put("src/pages/home.html", "<p>hi</p>");
            site
        }

        fn put(&self, rel: &str, text: &str) {
            let path = self.0.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        /// The generated code and the `assets/` lines of a build, or its problems.
        fn generate(&self) -> Result<(String, String), Vec<String>> {
            try_generate_parts(&self.0, Site::Worker, ConfigSource::Unavailable)
                .map(|(parts, _)| (parts.code, parts.assets))
                .map_err(|found| found.iter().map(Diagnostic::text).collect())
        }

        /// Runs the build script for the Worker, and puts in `build/` the Wasm a compiler would make of its output and of
        /// `asset_url!` for each path in `rust`.
        fn compile(&self, rust: &[&str]) {
            let out = self.0.join("out");
            fs::create_dir_all(&out).unwrap();
            let config = test_config();
            build(
                &self.0,
                &out,
                ConfigSource::Resolved(&config),
                Some("wasm32"),
            )
            .unwrap();
            let read = |name: &str| fs::read_to_string(out.join(name)).unwrap();
            let mut named: Vec<String> = rust.iter().map(|rel| self.line(rel)).collect();
            named.push(read("hermet_assets"));
            let named: Vec<(&str, &[u8])> = named
                .iter()
                .map(|text| (hermet_syntax::ASSETS_SECTION, text.as_bytes()))
                .chain([(
                    hermet_syntax::PUBLIC_FILES_SECTION,
                    read("hermet_public_files").as_bytes().to_vec().leak() as &[u8],
                )])
                .collect();
            fs::create_dir_all(self.0.join("build")).unwrap();
            fs::write(self.0.join("build/index.js"), "").unwrap();
            fs::write(
                self.0.join("build/index_bg.wasm"),
                wasm(&named, &data(&read("hermet_gen.rs"))),
            )
            .unwrap();
        }

        fn line(&self, rel: &str) -> String {
            format!("rust {rel}\t{}\n", self.url(rel))
        }

        fn url(&self, rel: &str) -> String {
            let bytes = fs::read(self.0.join(ASSETS_DIR).join(rel)).unwrap();
            hermet_syntax::static_url(rel, &bytes)
        }

        fn publish(&self) -> Result<(), String> {
            publish(&self.0, "build/index.js", "")
        }

        /// The files in the public directory, as URLs, without `_headers`.
        fn public(&self) -> Vec<String> {
            let mut found = Vec::new();
            let _ = list(&self.0.join(PUBLIC_DIR), "/", &mut found);
            found.retain(|url| url != "/_headers");
            found.sort();
            found
        }

        fn data(&self) -> String {
            let wasm = fs::read(self.0.join("build/index_bg.wasm")).unwrap();
            let data = target::inspect_wasm_assets(&wasm)
                .unwrap()
                .data_ranges
                .remove(0);
            String::from_utf8_lossy(&wasm[data]).into_owned()
        }

        fn key(&self) -> String {
            self.data().split("html_key: \"").nth(1).unwrap()[..32].to_string()
        }

        /// The policy the Worker sends: `Generated::csp`, with what `hermet::App::new` reads in the data.
        fn policy(&self) -> String {
            let data = self.data();
            let csp = data.split("csp: \"").nth(1).unwrap();
            let kinds = data
                .split(hermet_syntax::ASSETS_POLICY_MARK)
                .nth(1)
                .unwrap()
                .as_bytes();
            hermet_syntax::csp_with_files(
                &csp[..csp.find('"').unwrap()],
                kinds[0] == b'1',
                kinds[2] == b'1',
            )
        }
    }

    /// The data of a Worker: its generated values, and the place for the kinds of files as `hermet` has it.
    fn data(generated: &str) -> String {
        format!("{generated}{}0 0;", hermet_syntax::ASSETS_POLICY_MARK)
    }

    fn number(mut n: usize) -> Vec<u8> {
        let mut out = Vec::new();
        while n >= 0x80 {
            out.push(n as u8 | 0x80);
            n >>= 7;
        }
        out.push(n as u8);
        out
    }

    fn wasm(sections: &[(&str, &[u8])], data: &str) -> Vec<u8> {
        let mut out = b"\0asm\x01\0\0\0".to_vec();
        let mut add = |kind: u8, content: Vec<u8>| {
            out.push(kind);
            out.extend(number(content.len()));
            out.extend(content);
        };
        add(11, data.as_bytes().to_vec());
        for (name, content) in sections {
            let mut section = number(name.len());
            section.extend(name.bytes());
            section.extend(*content);
            add(0, section);
        }
        out
    }

    #[test]
    fn only_the_files_the_site_names_are_published() {
        let site = Folder::new("named");
        for rel in ["img/rust.png", "img/css.png", "img/private.png", "icon.svg"] {
            site.put(&format!("assets/{rel}"), rel);
        }
        // None of these could be served, and none is named
        for rel in ["work.psd", ".DS_Store", "Bad Name.png"] {
            site.put(&format!("assets/{rel}"), rel);
        }
        site.put("src/lib.rs", "hermet::asset_url!(\"img/rust.png\")");
        site.put("src/global.css", "p { background: url(\"img/css.png\"); }");
        site.compile(&["img/rust.png", "icon.svg"]);
        // Before it is compiled, the ones of the CSS
        assert_eq!(site.public(), [site.url("img/css.png")]);
        site.publish().unwrap();
        let mut all = ["img/rust.png", "img/css.png", "icon.svg"].map(|rel| site.url(rel));
        all.sort();
        assert_eq!(site.public(), all);
        let headers = || fs::read_to_string(site.0.join(PUBLIC_DIR).join("_headers")).unwrap();
        assert!(
            headers().contains(HEADERS_RULE)
                && headers().contains(&hermet_syntax::prerender::svg_rule()),
            "{}",
            headers()
        );
        // Again: the same files, and no rule twice
        let before = headers();
        site.publish().unwrap();
        assert_eq!((site.public(), headers()), (all.to_vec(), before));
        // What is no longer named goes, with a build script that did not run again
        fs::write(
            site.0.join("build/index_bg.wasm"),
            wasm(
                &[
                    (
                        hermet_syntax::ASSETS_SECTION,
                        site.line("img/rust.png").as_bytes(),
                    ),
                    (
                        hermet_syntax::ASSETS_SECTION,
                        section(&[], "", true, &"0".repeat(32)).as_bytes(),
                    ),
                ],
                &data(""),
            ),
        )
        .unwrap();
        site.publish().unwrap();
        assert_eq!(site.public(), [site.url("img/rust.png")]);
        // hermet check --full adds, takes nothing away, and lists what nothing names (without the names that start with a dot)
        let unnamed = publish_for_check(&site.0, &site.0.join("build/index_bg.wasm"), "").unwrap();
        assert_eq!(
            unnamed,
            [
                "Bad Name.png",
                "icon.svg",
                "img/css.png",
                "img/private.png",
                "work.psd"
            ]
        );
        assert_eq!(site.public(), [site.url("img/rust.png")]);
    }

    /// Updating Hermet publishes nothing of a folder of this name that a site kept for itself.
    #[test]
    fn a_folder_of_the_sites_own_is_left_alone() {
        // Beside static/, which is served as before
        let site = Folder::new("beside-static");
        site.put("static/logo.png", "served");
        site.put("assets/logo.png", "private");
        site.put("assets/notes.txt", "private");
        site.put("src/global.css", "p { background: url(\"logo.png\"); }");
        let (_, lines) = site.generate().unwrap();
        assert_eq!(lines, "");
        assert_eq!(public_folders(&site.0), "static");
        site.compile(&[]);
        let served = hermet_syntax::static_url("logo.png", b"served");
        assert_eq!(site.public(), [served.clone()]);
        // Even with a Wasm that names one: the folder is not in use
        fs::write(
            site.0.join("build/index_bg.wasm"),
            wasm(
                &[(
                    hermet_syntax::ASSETS_SECTION,
                    site.line("logo.png").as_bytes(),
                )],
                "",
            ),
        )
        .unwrap();
        site.publish().unwrap();
        assert_eq!(site.public(), [served]);

        // Without static/: nothing names a file
        let site = Folder::new("no-static");
        let (before, _) = site.generate().unwrap();
        site.put("assets/logo.png", "private");
        site.put("assets/notes.txt", "private");
        // A function of the site's own with a longer name is not the macro
        site.put("src/lib.rs", "fn my_asset_url() {} fn asset_urls() {}");
        let (after, _) = site.generate().unwrap();
        assert_eq!(before, after, "the policy and the key are the same");
        site.compile(&[]);
        site.publish().unwrap();
        assert_eq!(site.public(), [] as [String; 0]);
    }

    #[test]
    fn the_policy_and_the_key_follow_the_named_files_alone() {
        let site = Folder::new("key");
        site.put("assets/a.png", "a");
        site.put("assets/css.png", "css");
        site.put("src/lib.rs", "hermet::asset_url!(\"a.png\")");
        site.put("src/global.css", "p { background: url(\"css.png\"); }");
        let build = |rust: &[&str]| {
            site.compile(rust);
            let given = site.key();
            site.publish().unwrap();
            // Written once: publishing again finds the key it wrote
            let key = site.key();
            site.publish().unwrap();
            assert_eq!(site.key(), key);
            (given, key)
        };
        let (given, first) = build(&["a.png"]);
        assert_ne!(given, first);
        let (code, lines) = site.generate().unwrap();
        let policy = site.policy();
        assert!(
            policy.contains("img-src 'self'") && !policy.contains("font-src"),
            "{policy}"
        );
        // A file nobody names: added, then changed
        for text in ["new", "changed"] {
            site.put("assets/other.png", text);
            site.put("assets/other.woff2", text);
            assert_eq!(site.generate().unwrap(), (code.clone(), lines.clone()));
            assert_eq!(build(&["a.png"]), (given.clone(), first.clone()));
            assert_eq!(site.policy(), policy);
        }
        // One that asset_url! names, then one that the CSS names
        site.put("assets/a.png", "a2");
        let (same, second) = build(&["a.png"]);
        assert_eq!(same, given);
        assert_ne!(second, first);
        site.put("assets/css.png", "css2");
        let (other, _) = build(&["a.png"]);
        assert_ne!(other, given);
        // Both kinds, then the font alone
        build(&["a.png", "other.woff2"]);
        assert!(site.policy().contains("img-src 'self'; font-src 'self'; "));
        site.put("src/global.css", "");
        build(&["other.woff2"]);
        let policy = site.policy();
        assert!(
            policy.contains("font-src 'self'") && !policy.contains("img-src"),
            "{policy}"
        );
    }

    /// The word in a comment is not a reference (the review of #735): the first file that nobody names changes neither the
    /// policy nor the key.
    #[test]
    fn the_word_in_a_comment_changes_nothing() {
        let site = Folder::new("comment");
        site.put("src/lib.rs", "// hermet::asset_url!(\"later.woff2\")");
        site.compile(&[]);
        let before = (site.policy(), site.key());
        assert!(
            !before.0.contains("img-src") && !before.0.contains("font-src"),
            "{}",
            before.0
        );
        for name in ["draft.png", "later.woff2"] {
            site.put(&format!("assets/{name}"), "draft");
            site.compile(&[]);
            site.publish().unwrap();
            assert_eq!((site.policy(), site.key()), before);
            assert_eq!(site.public(), [] as [String; 0]);
        }
        // Named by the compiled code, it changes both
        site.compile(&["draft.png"]);
        site.publish().unwrap();
        assert!(site.policy().contains("img-src 'self'"));
        assert_ne!(site.key(), before.1);
    }

    /// The kind of a file does not depend on the case of its extension, and neither does the policy (the review of #735).
    #[test]
    fn a_font_with_an_uppercase_extension_is_allowed() {
        let site = Folder::new("uppercase");
        site.put("assets/Title.WOFF2", "font");
        site.put("src/lib.rs", "hermet::asset_url!(\"Title.WOFF2\")");
        site.compile(&["Title.WOFF2"]);
        site.publish().unwrap();
        assert_eq!(site.public(), [site.url("Title.WOFF2")]);
        assert!(site.policy().contains("font-src 'self'"));
    }

    /// The limit counts what the named files add, and a Worker without the place for them is not sent with a policy that
    /// blocks them.
    #[test]
    fn the_policy_has_to_hold_the_named_files() {
        let site = Folder::new("limit");
        site.put("assets/a.png", "a");
        let publish = |policy: &str, data: &str| {
            fs::create_dir_all(site.0.join("build")).unwrap();
            fs::write(site.0.join("build/index.js"), "").unwrap();
            fs::write(
                site.0.join("build/index_bg.wasm"),
                wasm(
                    &[
                        (hermet_syntax::ASSETS_SECTION, site.line("a.png").as_bytes()),
                        (
                            hermet_syntax::ASSETS_SECTION,
                            section(&[], policy, true, &"0".repeat(32)).as_bytes(),
                        ),
                    ],
                    data,
                ),
            )
            .unwrap();
            site.publish()
        };
        let most = hermet_syntax::CSP_LIMIT - "; img-src 'self'".len();
        let policy = |length: usize, end: &str| "x".repeat(length - end.len()) + end;
        publish(&policy(most, ""), &data("")).unwrap();
        // The images of public/ are in the written policy, so nothing is added to it (the second review of #735)
        for length in [most + 1, hermet_syntax::CSP_LIMIT] {
            publish(&policy(length, "; img-src 'self'"), &data("")).unwrap();
        }
        assert!(publish(&policy(most + 1, ""), &data(""))
            .unwrap_err()
            .contains("over the limit"));
        assert!(publish(&policy(most, ""), "")
            .unwrap_err()
            .contains("the same version of hermet and hermet-build"));
    }

    #[test]
    fn what_the_site_names_has_to_be_servable() {
        let site = Folder::new("problems");
        site.put("assets/a.png", "a");
        site.put("assets/b.SVG", "<svg/>");
        site.put("assets/work.psd", "x");
        let problem = |css: &str| {
            site.put("src/global.css", css);
            site.generate().unwrap_err().join("\n")
        };
        assert!(problem("p { background: url(\"none.png\"); }").contains("is not in assets/"));
        assert!(problem("p { background: url(\"b.SVG\"); }")
            .contains("assets/b.SVG: use a lowercase .svg extension"));
        assert!(problem("p { background: url(\"work.psd\"); }")
            .contains("assets/work.psd: only images"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            site.put("secret/s.png", "secret");
            symlink(site.0.join("secret/s.png"), site.0.join("assets/link.png")).unwrap();
            symlink(site.0.join("secret"), site.0.join("assets/dir")).unwrap();
            for rel in ["link.png", "dir/s.png"] {
                let text = problem(&format!("p {{ background: url(\"{rel}\"); }}"));
                assert!(text.contains("symbolic links are not allowed"), "{text}");
            }
            // A link nobody names stops nothing
            site.put("src/global.css", "");
            site.generate().unwrap();
            // The folder itself
            fs::rename(site.0.join("assets"), site.0.join("elsewhere")).unwrap();
            symlink(site.0.join("elsewhere"), site.0.join("assets")).unwrap();
            let text = problem("p { background: url(\"a.png\"); }");
            assert!(text.contains("symbolic links are not allowed"), "{text}");
            fs::remove_file(site.0.join("assets")).unwrap();
            fs::rename(site.0.join("elsewhere"), site.0.join("assets")).unwrap();
        }
        site.put("src/global.css", "");

        // The compiled code against the folder and the policy
        let stops = |rust: &str, change: &dyn Fn()| {
            site.compile(&[rust]);
            change();
            let e = site.publish().unwrap_err();
            assert!(
                !site.public().iter().any(|url| url.starts_with("/static/")),
                "nothing is published"
            );
            e
        };
        // No .rs file under src/ has the word
        assert!(stops("a.png", &|| ()).contains("does not serve files"));
        site.put("src/lib.rs", "hermet::asset_url!(\"a.png\")");
        assert!(stops("a.png", &|| site.put("assets/a.png", "changed"))
            .contains("is not the file the site was compiled with"));
        assert!(
            stops("a.png", &|| fs::remove_file(site.0.join("assets/a.png"))
                .unwrap())
            .contains("is not in the site's assets/")
        );
    }

    /// What only the render program of static generation names.
    #[test]
    fn the_files_the_render_program_names_are_published() {
        let site = Folder::new("render");
        site.put("assets/a.png", "a");
        site.put("assets/native.png", "native");
        site.put("src/lib.rs", "hermet::asset_url!(\"a.png\")");
        site.compile(&["a.png"]);
        site.publish().unwrap();
        let list = site.0.join("list");
        let out = site.0.join("rendered");
        let headers = || fs::read_to_string(out.join("_headers")).unwrap();
        // Two pages, one with a policy of its own that allows its images already
        let rules = "/a/\n  content-security-policy: default-src 'none'; connect-src 'self'; form-action 'self'\n  referrer-policy: x\n/b/\n  content-security-policy: default-src 'none'; img-src https://i.example\n";
        site.put("rendered/_headers", rules);
        site.put("assets/native.woff2", "native");
        // The program named nothing
        publish_rendered(&site.0, "build/index.js", &list, &out, "", None).unwrap();
        assert_eq!(site.public(), [site.url("a.png")]);
        // What the Worker names is in the pages with its Server Islands
        let images = rules.replace("connect-src 'self';", "connect-src 'self'; img-src 'self';");
        assert_eq!(headers(), images);
        let line = |package: &Path| {
            ["native.png", "native.woff2"]
                .map(|rel| format!("{}\t{rel}\t{}\n", package.display(), site.url(rel)))
                .concat()
        };
        fs::write(&list, line(&site.0)).unwrap();
        publish_rendered(&site.0, "build/index.js", &list, &out, "", None).unwrap();
        assert_eq!(
            site.public(),
            ["a.png", "native.png", "native.woff2"].map(|rel| site.url(rel))
        );
        assert_eq!(
            headers(),
            images
                .replace("img-src 'self';", "img-src 'self'; font-src 'self';")
                .replace(
                    "img-src https://i.example",
                    "img-src https://i.example; font-src 'self'"
                )
        );
        // The next build starts from what the Worker names
        site.publish().unwrap();
        assert_eq!(site.public(), [site.url("a.png")]);
        // Another package has another assets/
        fs::write(&list, line(&site.0.join("src"))).unwrap();
        assert!(
            publish_rendered(&site.0, "build/index.js", &list, &out, "", None)
                .unwrap_err()
                .contains("render package of its own")
        );
        assert_eq!(site.public(), [site.url("a.png")]);
    }

    /// One notice for a site, by the folder; no plain rename where an assets/ is there already.
    #[test]
    fn a_site_with_static_is_told_once_how_to_move() {
        let site = Folder::new("deprecated");
        assert_eq!(static_deprecated(&site.0), None);
        site.put("assets/mine.txt", "x");
        assert_eq!(static_deprecated(&site.0), None);
        site.put("static/a.png", "x");
        let both = static_deprecated(&site.0).unwrap();
        assert_eq!(
            (both.code, both.severity),
            ("static.deprecated", crate::Severity::Warning)
        );
        let fix = both.fix.unwrap();
        assert!(
            fix.contains("already has an assets/ folder")
                && !fix.contains("Rename static/ to assets/"),
            "{fix}"
        );
        fs::remove_dir_all(site.0.join("assets")).unwrap();
        let alone = static_deprecated(&site.0).unwrap();
        assert_eq!(
            alone.message,
            "static/ is deprecated and will be removed in Hermet 1.0.0"
        );
        assert_eq!(alone.fix.unwrap(), "Rename static/ to assets/ and replace static_url! with asset_url!.\nOnly referenced files in assets/ are published.");
    }

    #[test]
    fn single_pass_in_place_patching_and_kinds_handoff() {
        // 1. In-place patching across multiple data sections is exact and idempotent
        let key = "0123456789abcdef0123456789abcdef";
        let url_img = "/static/a.0123456789ab.png";
        let url_font = "/static/b.0123456789ab.woff2";
        let mut expected_text = format!("{key}\n");
        expected_text.push_str(&format!("{url_img}\n"));
        expected_text.push_str(&format!("{url_font}\n"));
        let expected_key = crate::hex(&hermet_syntax::sha256(expected_text.as_bytes())[..16]);

        let mut module = b"\0asm\x01\0\0\0".to_vec();
        let mut add = |kind: u8, content: Vec<u8>| {
            module.push(kind);
            module.extend(number(content.len()));
            module.extend(content);
        };
        add(11, format!("prefix:{key}:suffix").into_bytes());
        add(
            11,
            format!("before:{}0 0;after", hermet_syntax::ASSETS_POLICY_MARK).into_bytes(),
        );
        let assets_payload =
            format!("rust a.png\t{url_img}\nrust b.woff2\t{url_font}\nkey {key}\nserves\n");
        let mut custom = number(hermet_syntax::ASSETS_SECTION.len());
        custom.extend(hermet_syntax::ASSETS_SECTION.bytes());
        custom.extend(assets_payload.bytes());
        add(0, custom);

        let sections = target::inspect_wasm_assets(&module).unwrap();
        let mut named = Named::default();
        named
            .take_lines(sections.assets_lines.iter().map(String::as_str))
            .unwrap();
        assert_eq!(sections.data_ranges.len(), 2);

        assert!(settle_in_place(&mut module, &named, &sections.data_ranges).unwrap());
        assert_eq!(
            &module[sections.data_ranges[0].clone()],
            format!("prefix:{expected_key}:suffix").as_bytes()
        );
        assert_eq!(
            &module[sections.data_ranges[1].clone()],
            format!("before:{}1 1;after", hermet_syntax::ASSETS_POLICY_MARK).as_bytes()
        );
        // Second pass makes no changes (no redundant rewrite)
        assert!(!settle_in_place(&mut module, &named, &sections.data_ranges).unwrap());

        // 2. publish_with_kinds hands off Kinds so publish_rendered performs 0 .wasm disk reads
        let site = Folder::new("handoff");
        site.put("assets/a.png", "img-a");
        site.put("assets/native.woff2", "font-native");
        site.put("src/lib.rs", "hermet::asset_url!(\"a.png\")");
        site.compile(&["a.png"]);

        let kinds = publish_with_kinds(&site.0, "build/index.js", "").unwrap();
        assert_eq!(
            kinds,
            Kinds {
                images: true,
                fonts: false,
            }
        );

        let list = site.0.join("list");
        let out_fallback = site.0.join("rendered-fallback");
        let out_handoff = site.0.join("rendered-handoff");
        let rules = "/a/\n  content-security-policy: default-src 'none'; connect-src 'self'\n";
        site.put("rendered-fallback/_headers", rules);
        site.put("rendered-handoff/_headers", rules);
        fs::write(
            &list,
            format!(
                "{}\tnative.woff2\t{}\n",
                site.0.display(),
                site.url("native.woff2")
            ),
        )
        .unwrap();

        publish_rendered(&site.0, "build/index.js", &list, &out_fallback, "", None).unwrap();
        // Remove the built Worker directory entirely: publish_rendered with Some(kinds) must not read it
        fs::remove_dir_all(site.0.join("build")).unwrap();
        publish_rendered(
            &site.0,
            "build/index.js",
            &list,
            &out_handoff,
            "",
            Some(kinds),
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(out_handoff.join("_headers")).unwrap(),
            fs::read_to_string(out_fallback.join("_headers")).unwrap()
        );

        // 3. Failed validation leaves the .wasm file untouched on disk
        site.compile(&["a.png"]);
        let wasm_path = site.0.join("build/index_bg.wasm");
        let before_bytes = fs::read(&wasm_path).unwrap();
        site.put("assets/a.png", "mutated");
        assert!(site.publish().is_err());
        assert_eq!(fs::read(&wasm_path).unwrap(), before_bytes);
    }

    #[test]
    #[ignore]
    fn bench_publish_multi_megabyte_wasm() {
        let site = Folder::new("bench-wasm");
        site.put("assets/logo.png", "png-data");
        site.put("assets/font.woff2", "woff2-data");
        site.put("src/lib.rs", "hermet::asset_url!(\"logo.png\")");
        site.compile(&["logo.png"]);

        // Build an ~8 MiB Wasm fixture with padding in the data section + realistic sections
        let out = site.0.join("out");
        let generated = fs::read_to_string(out.join("hermet_gen.rs")).unwrap();
        let assets_sec = fs::read_to_string(out.join("hermet_assets")).unwrap();
        let public_sec = fs::read_to_string(out.join("hermet_public_files")).unwrap();
        let mut padded_data = String::with_capacity(8 * 1024 * 1024 + generated.len() + 256);
        padded_data.push_str(&"X".repeat(4 * 1024 * 1024));
        padded_data.push_str(&data(&generated));
        padded_data.push_str(&"Y".repeat(4 * 1024 * 1024));

        let rust_line = site.line("logo.png");
        let fixture = wasm(
            &[
                (hermet_syntax::ASSETS_SECTION, rust_line.as_bytes()),
                (hermet_syntax::ASSETS_SECTION, assets_sec.as_bytes()),
                (hermet_syntax::PUBLIC_FILES_SECTION, public_sec.as_bytes()),
            ],
            &padded_data,
        );
        let wasm_path = site.0.join("build/index_bg.wasm");
        let list = site.0.join("list");
        let rendered_out = site.0.join("rendered");
        let rules = "/a/\n  content-security-policy: default-src 'none'; connect-src 'self'\n";
        let iters = 20;

        let mut total = std::time::Duration::ZERO;
        for _ in 0..iters {
            fs::write(&wasm_path, &fixture).unwrap();
            site.put("rendered/_headers", rules);
            let start = std::time::Instant::now();
            let kinds = publish_with_kinds(&site.0, "build/index.js", "").unwrap();
            publish_rendered(
                &site.0,
                "build/index.js",
                &list,
                &rendered_out,
                "",
                Some(kinds),
            )
            .unwrap();
            total += start.elapsed();
        }
        let hwm = fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("VmHWM:"))
                    .map(String::from)
            })
            .unwrap_or_default();
        eprintln!(
            "BENCH fixture_bytes={} iters={} total_ms={:.2} avg_ms={:.2} {}",
            fixture.len(),
            iters,
            total.as_secs_f64() * 1000.0,
            total.as_secs_f64() * 1000.0 / iters as f64,
            hwm
        );
    }
}
