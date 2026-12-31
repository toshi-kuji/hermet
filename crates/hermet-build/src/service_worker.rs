//! The site's Service Worker (`Config::service_worker` in cloudflare.rs; Issue #39).
//!
//! Hermet writes `/sw.js` itself, in static generation, from the finished pages: after the render program and the
//! assembly, before the checks and the publication ([`apply`]). A site does not write one. What the Service Worker
//! stores is decided here, at build time:
//!
//! - the generated pages under the scope;
//! - the same-site files those pages need: the font CSS file and the fonts of `@font-face`, images (`srcset` included),
//!   Client Island JS, the modules and the JS loaded later that the import map names, icons and the web app manifest.
//!   Audio and video are not stored.
//!
//! Every page, generated or rendered, registers the Service Worker ([`registration_script`]) and its Content Security
//! Policy allows that ([`page_csp`]): the Worker's pages get both from the build (`crate::generate`), and the generated
//! pages get them here when they do not have them yet (a render program in a package of its own has no configuration).

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    ops::ControlFlow,
    path::Path,
};

use hermet_syntax::{
    base64, hex,
    prerender::{resolve, rule_matches, rule_url, scan_filtered, served_pathname, served_url},
    sha256,
};

use hermet_syntax::base_path::unmounted;

use crate::{json::Json, prerender::indexed_file, target::ServiceWorker};

/// The URL the Service Worker is served at. Its place decides the widest scope it can have (`/`).
pub const SCRIPT_URL: &str = "/sw.js";
/// The file static generation writes it to, in the public directory.
pub const SCRIPT_FILE: &str = "sw.js";
/// The response header a stored page carries the Service Worker's version in.
pub const VERSION_HEADER: &str = "hermet-sw-version";
/// The one Trusted Types policy of a site with a Service Worker: it passes only [`SCRIPT_URL`].
pub const TRUSTED_TYPES_POLICY: &str = "hermet-sw";

const WORKER_JS: &str = include_str!("service_worker/sw.js");
const REGISTER_JS: &str = include_str!("service_worker/register.js");

/// The inline script that registers the Service Worker with `scope`, once the page has loaded. One form for every page
/// of the site, so one hash in the policy.
///
/// It creates the Trusted Types policy [`TRUSTED_TYPES_POLICY`] when it is evaluated, not at `load` and whether or
/// not the browser has `navigator.serviceWorker`: the page's policy allows that one name from the start, and a name
/// can be created once. The script is inline at the end of `<head>`, so it is evaluated while the document is parsed,
/// before any module of the site (a Client Island) runs; created at `load`, the name was free until then for a
/// script of the site to take, with rules of its own (2026-12-06; `tests/sw_policy_browser.cjs`). Only the
/// registration waits for `load`.
///
/// What runs before it is what stands earlier in the head and is not deferred. In a page Hermet renders that is
/// Hermet's own inline scripts only: the site's JS is always a module there. In a generated page whose HTML the site
/// wrote itself (a render package of its own, `assemble`), a classic script of the site's earlier in the head does.
///
/// `base_path` is the site's: the script and the scope are the site's paths, and the browser is given both with it.
pub fn registration_script(scope: &str, base_path: &str) -> String {
    let script = REGISTER_JS
        .trim()
        .replace(SCRIPT_URL, &format!("{base_path}{SCRIPT_URL}"))
        .replace(
            "__HERMET_SW_SCOPE__",
            &json_string(&format!("{base_path}{scope}")),
        );
    assert!(
        !script.contains("</"),
        "the registration script containing </ cannot be written directly inside <script>"
    );
    script
}

/// The hash of [`registration_script`] as `script-src` lists it (`'sha256-…'`).
pub fn registration_hash(scope: &str, base_path: &str) -> String {
    format!(
        "'sha256-{}'",
        base64(&sha256(registration_script(scope, base_path).as_bytes()))
    )
}

/// `csp` with what a page that registers the Service Worker needs: the registration script's hash in `script-src`
/// (a policy with `default-src` and no `script-src` gets a `script-src` with the words of `default-src` and the
/// hash), the Trusted Types policy [`TRUSTED_TYPES_POLICY`] in place of `'none'`, and `'self'` in `worker-src` (in
/// place of `'none'`). A policy that has them already comes back unchanged.
pub fn page_csp(csp: &str, script_hash: &str) -> String {
    csp.split(',')
        .map(|policy| one_policy(policy.trim(), script_hash))
        .collect::<Vec<_>>()
        .join(", ")
}

fn one_policy(policy: &str, script_hash: &str) -> String {
    let mut directives: Vec<String> = policy
        .split(';')
        .map(|d| d.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|d| !d.is_empty())
        .collect();
    let name = |d: &str| d.split(' ').next().unwrap_or("").to_ascii_lowercase();
    // Only a policy of pages: one that restricts scripts. A policy with neither directive (frame-ancestors alone, say) is left as it is
    if !directives
        .iter()
        .any(|d| matches!(name(d).as_str(), "script-src" | "default-src"))
    {
        return policy.to_string();
    }
    let mut worker_src = false;
    for d in directives.iter_mut() {
        let mut words: Vec<&str> = d.split(' ').collect();
        match name(d).as_str() {
            "script-src" | "script-src-elem" => {
                words.retain(|w| !w.eq_ignore_ascii_case("'none'"));
                if !words.contains(&script_hash) {
                    words.push(script_hash);
                }
            }
            "trusted-types" => {
                words.retain(|w| !w.eq_ignore_ascii_case("'none'"));
                if !words.contains(&TRUSTED_TYPES_POLICY) {
                    words.push(TRUSTED_TYPES_POLICY);
                }
            }
            "worker-src" => {
                worker_src = true;
                words.retain(|w| !w.eq_ignore_ascii_case("'none'"));
                if !words.iter().any(|w| w.eq_ignore_ascii_case("'self'")) {
                    words.push("'self'");
                }
            }
            _ => continue,
        }
        *d = words.join(" ");
    }
    // No script-src of its own: scripts fall back to default-src, which a hash cannot join without allowing more than
    // scripts. The policy gets a script-src with the words of default-src (so the page's scripts are allowed as they
    // were) and the hash
    if !directives
        .iter()
        .any(|d| matches!(name(d).as_str(), "script-src" | "script-src-elem"))
    {
        if let Some(at) = directives.iter().position(|d| name(d) == "default-src") {
            let mut words: Vec<&str> = directives[at]
                .split(' ')
                .skip(1)
                .filter(|w| !w.eq_ignore_ascii_case("'none'"))
                .collect();
            if !words.contains(&script_hash) {
                words.push(script_hash);
            }
            let script_src = format!("script-src {}", words.join(" "));
            directives.insert(at + 1, script_src);
        }
    }
    if !worker_src {
        directives.push("worker-src 'self'".to_string());
    }
    directives.join("; ")
}

/// `html` with the registration script at the end of its `<head>`. `None` when the head has it already, as a script
/// the browser runs; `Err` when the page has no `<head>…</head>` to put it in.
///
/// The page is read as a document, not searched as text (`hermet_syntax::insert_head_script`): a `</head>` in a
/// comment or in the title, or the script's text in a comment, an attribute value or a `<template>`, would otherwise
/// leave the page with a script the browser never runs, and the build would not say so.
fn with_registration(html: &str, script: &str) -> Result<Option<String>, String> {
    hermet_syntax::insert_head_script(html, script).map_err(|e| {
        format!("{e}, so the script that registers the Service Worker cannot be added")
    })
}

/// A string as JSON (and as a JavaScript string literal).
fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '<' => out.push_str("\\u003c"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// What one page needs besides its HTML: the paths (relative to the public directory, decoded) its elements name.
/// Only what a page shows or runs: stylesheets, preloads, icons, the manifest, scripts, the import map's files, images.
/// Audio and video (`<video src>`, `<audio src>`, `<source src>`) are left out. A path may name no file: the caller
/// keeps the ones that exist.
pub fn page_files(url: &str, html: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut add = |value: &str| {
        if let Some(rel) = resolve(url, value) {
            found.push(rel);
        }
    };
    let _ = scan_filtered(
        html,
        &["link", "script", "style", "img", "source", "video"],
        |el| {
            if el.name.eq_ignore_ascii_case("link") {
                const RELS: [&str; 7] = [
                    "stylesheet",
                    "preload",
                    "modulepreload",
                    "icon",
                    "apple-touch-icon",
                    "mask-icon",
                    "manifest",
                ];
                let wanted = el.attr("rel").is_some_and(|rel| {
                    rel.split_ascii_whitespace()
                        .any(|r| RELS.iter().any(|w| r.eq_ignore_ascii_case(w)))
                });
                // A preload of audio or video is not stored, like the file itself
                let media = el.attr("as").is_some_and(|a| {
                    ["audio", "video", "track"]
                        .iter()
                        .any(|m| a.trim().eq_ignore_ascii_case(m))
                });
                if wanted && !media {
                    if let Some(href) = el.attr("href") {
                        add(&href);
                    }
                }
            } else if el.name.eq_ignore_ascii_case("script") {
                if let Some(src) = el.attr("src") {
                    add(&src);
                } else if el
                    .attr("type")
                    .is_some_and(|t| t.trim().eq_ignore_ascii_case("importmap"))
                {
                    for value in el.content.map(import_map_urls).unwrap_or_default() {
                        add(&value);
                    }
                }
            } else if el.name.eq_ignore_ascii_case("style") {
                for value in el.content.map(css_urls).unwrap_or_default() {
                    add(&value);
                }
            } else if el.name.eq_ignore_ascii_case("img") {
                if let Some(src) = el.attr("src") {
                    add(&src);
                }
                for value in el
                    .attr("srcset")
                    .as_deref()
                    .map(srcset_urls)
                    .unwrap_or_default()
                {
                    add(&value);
                }
            } else if el.name.eq_ignore_ascii_case("source") {
                // <source srcset> is an image of <picture>; <source src> is audio or video
                for value in el
                    .attr("srcset")
                    .as_deref()
                    .map(srcset_urls)
                    .unwrap_or_default()
                {
                    add(&value);
                }
            } else if el.name.eq_ignore_ascii_case("video") {
                if let Some(poster) = el.attr("poster") {
                    add(&poster);
                }
            }
            ControlFlow::<()>::Continue(())
        },
    );
    found
}

/// The URLs of a `srcset`: the first word of each candidate (`a.png 1x, b.png 2x`).
fn srcset_urls(srcset: &str) -> Vec<String> {
    srcset
        .split(',')
        .filter_map(|candidate| candidate.split_ascii_whitespace().next())
        .map(str::to_string)
        .collect()
}

/// The URLs an import map names: the values of `imports` and the keys of `integrity` (Client Island JS that is loaded
/// later is there by its integrity alone).
fn import_map_urls(map: &str) -> Vec<String> {
    let Some(json) = Json::parse(map) else {
        return Vec::new();
    };
    let fields = |key: &str| match json.get(key) {
        Some(Json::Obj(fields)) => fields.clone(),
        _ => Vec::new(),
    };
    fields("imports")
        .into_iter()
        .filter_map(|(_, v)| v.str().map(str::to_string))
        .chain(fields("integrity").into_iter().map(|(k, _)| k))
        .collect()
}

/// The arguments of every `url(…)` in a stylesheet, quoted or not. Hermet's CSS has them only in `@font-face`.
fn css_urls(css: &str) -> Vec<String> {
    let lower = css.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = lower[from..].find("url(") {
        let start = from + at + 4;
        let Some(len) = css[start..].find(')') else {
            break;
        };
        let value = css[start..start + len]
            .trim()
            .trim_matches(|c| c == '"' || c == '\'');
        if !value.is_empty() && !value.to_ascii_lowercase().starts_with("data:") {
            out.push(value.to_string());
        }
        from = start + len;
    }
    out
}

/// The icons a web app manifest names (`icons[].src`).
fn manifest_urls(manifest: &str) -> Vec<String> {
    let Some(json) = Json::parse(manifest) else {
        return Vec::new();
    };
    json.get("icons")
        .map(|icons| {
            icons
                .list()
                .iter()
                .filter_map(|icon| icon.get("src").and_then(Json::str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Whether the file at `rel` was written by the build under a name that carries a hash of its contents
/// (`static/img/logo.0123456789abcdef.png`, `assets/menu.0123456789abcdef.js`): its contents never change under that URL.
fn hashed_name(rel: &str) -> bool {
    if !(rel.starts_with("static/") || rel.starts_with("assets/")) {
        return false;
    }
    let name = rel.rsplit('/').next().unwrap_or("");
    let mut parts = name.rsplitn(3, '.');
    let (Some(ext), Some(hash), Some(stem)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !ext.is_empty()
        && !stem.is_empty()
        && hash.len() == 16
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether the hash in the name of the file at `rel` ([`hashed_name`]) is the start of `sum`, the SHA-256 of its contents in hex.
pub(crate) fn names_its_contents(rel: &str, sum: &str) -> bool {
    hashed_name(rel)
        && rel
            .rsplit('/')
            .next()
            .unwrap_or("")
            .rsplitn(3, '.')
            .nth(1)
            .is_some_and(|hash| sum.starts_with(hash))
}

/// What the Service Worker of one build stores.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Stored {
    /// The generated pages under the scope: their URLs
    pub pages: Vec<String>,
    /// Files whose URL carries a hash of their contents: URL and SHA-256 (hex)
    pub hashed: Vec<(String, String)>,
    /// Files at a fixed URL: URL and SHA-256 (hex)
    pub fixed: Vec<(String, String)>,
}

/// What [`apply`] did, for the progress line.
#[derive(Debug, PartialEq, Eq)]
pub enum Applied {
    /// A Service Worker of `scope` and `version` that stores this many pages and files. `bytes` is their total size as
    /// written (before the compression they are sent with): what a first visit downloads into the cache
    Stores {
        scope: String,
        version: String,
        pages: usize,
        files: usize,
        bytes: u64,
    },
    /// The Service Worker that removes itself
    Removes,
}

impl Applied {
    pub fn line(&self) -> String {
        match self {
            Applied::Stores { scope, version, pages, files, bytes } => {
                format!("Service Worker: /sw.js (scope {scope}, version {version}) stores {pages} generated pages and {files} files they need: {} before compression, downloaded at a first visit", size_text(*bytes))
            }
            Applied::Removes => "Service Worker: /sw.js removes the Service Worker registered before (ServiceWorker::removed)".to_string(),
        }
    }
}

/// A size in bytes, with megabytes or kilobytes (of 1,000) beside it from 1 kB up: `19600000 bytes (19.6 MB)`.
fn size_text(bytes: u64) -> String {
    match bytes {
        0..=999 => format!("{bytes} bytes"),
        1_000..=999_999 => format!("{bytes} bytes ({:.1} kB)", bytes as f64 / 1e3),
        _ => format!("{bytes} bytes ({:.1} MB)", bytes as f64 / 1e6),
    }
}

/// Compact metadata for an in-scope generated page, retained after dropping the HTML buffer.
struct PageSummary {
    bytes: u64,
    sha256_hex: String,
    files: Vec<String>,
}

/// Compact metadata for a referenced static asset, retained after dropping the raw byte buffer.
struct AssetSummary {
    bytes: u64,
    sha256_hex: String,
}

/// Writes the Service Worker into the output of static generation (`out`, the temporary directory of the finished
/// pages), before the checks and the publication. `public` is the public directory the build wrote (`static/`,
/// `public/`, Client Island JS).
///
/// With a scope: every page gets the registration script and its `_headers` rule the policy that allows it, when they
/// are not there yet; the pages under the scope and the files they need are listed; `/sw.js` is written with the list;
/// the listed pages' `_headers` rules get the version header; and `/sw.js` gets its own rule.
/// Removed: `/sw.js` is the Service Worker that removes itself, with its rule; the pages are left as they are.
///
/// `base` is the site's base path: the scope is a path of the site, and what the browser is given has the base path.
pub fn apply(
    out: &Path,
    public: &Path,
    declared: &ServiceWorker,
    base: &str,
) -> Result<Applied, String> {
    if out.join(SCRIPT_FILE).exists() || public.join(SCRIPT_FILE).exists() {
        return Err(format!("{SCRIPT_URL} is already there (written by the render program, the assembly or public/). The site declares a Service Worker (Config::service_worker), and Hermet writes {SCRIPT_URL} itself: remove that file"));
    }
    let headers_file = out.join("_headers");
    let ServiceWorker::Scope(scope) = declared else {
        let mut headers = fs::read_to_string(&headers_file).unwrap_or_default();
        fs::write(
            out.join(SCRIPT_FILE),
            worker_js("removed", "removed", None, &[], &Stored::default(), base),
        )
        .map_err(|e| format!("cannot write {SCRIPT_FILE}: {e}"))?;
        push_rule(&mut headers, &script_rule(base));
        fs::write(&headers_file, headers).map_err(|e| format!("cannot write _headers: {e}"))?;
        return Ok(Applied::Removes);
    };

    let mut files = Vec::new();
    crate::prerender::walk(out, out, &mut files)?;
    // A scope with no generated page under it stores nothing: a misspelled scope, most likely. Stop before anything is written for it
    if !files
        .iter()
        .filter_map(|rel| served_url(rel))
        .any(|url| url.starts_with(scope.as_str()))
    {
        return Err(format!("no generated page is under the scope {scope} of the Service Worker, so it would store nothing: check the scope given to Config::service_worker (ServiceWorker::removed() is the declaration that takes a Service Worker away)"));
    }
    let mut public_files = Vec::new();
    if public.is_dir() {
        crate::prerender::walk(public, public, &mut public_files)?;
    }
    let mut headers = fs::read_to_string(&headers_file).unwrap_or_default();
    let current_headers = fs::read_to_string(public.join("_headers")).unwrap_or_default();
    let out_set: HashSet<&str> = files.iter().map(String::as_str).collect();
    let public_set: HashSet<&str> = public_files.iter().map(String::as_str).collect();

    // Every generated page registers the Service Worker, in the scope or not
    let script = registration_script(scope, base);
    let mut pages: BTreeMap<String, Option<PageSummary>> = BTreeMap::new();
    for rel in &files {
        let Some(path) = served_url(rel) else {
            continue;
        };
        let url = format!("{base}{path}");
        let file = out.join(rel);
        // A file that is not UTF-8 is left for the checks to report
        let Ok(html) = fs::read_to_string(&file) else {
            continue;
        };
        let html = match with_registration(&html, &script).map_err(|e| format!("{url}: {e}"))? {
            Some(page) => {
                fs::write(&file, &page)
                    .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
                page
            }
            None => html,
        };
        let summary = path.starts_with(scope.as_str()).then(|| PageSummary {
            bytes: html.len() as u64,
            sha256_hex: hex(&sha256(html.as_bytes())),
            files: page_files(&url, &html)
                .iter()
                .filter_map(|path| unmounted(base, path).map(str::to_string))
                .collect(),
        });
        pages.insert(url, summary);
    }
    let hash = registration_hash(scope, base);
    let all: Vec<&str> = pages.keys().map(String::as_str).collect();
    headers = map_page_rules(&headers, &all, &|name, value| {
        name.eq_ignore_ascii_case("content-security-policy")
            .then(|| page_csp(value, &hash))
    });

    // The pages under the scope, and the files they need that are in the output or in the public directory
    // Use the path from the matching directory's index for every read, including indirect references.
    let read = |rel: &str| {
        let path = indexed_file(rel, &out_set)
            .map(|name| out.join(name))
            .or_else(|| indexed_file(rel, &public_set).map(|name| public.join(name)))?;
        fs::read(path).ok()
    };
    let current_index = HeaderIndex::new(&current_headers);
    let headers_index = HeaderIndex::new(&headers);
    let mut stored = Stored::default();
    // Each stored page's own version, beside its URL (16 characters of a SHA-256 in hex). Kept apart from `Stored`,
    // whose `pages` is the list of URLs it has been since 0.10.0
    let mut page_versions: Vec<(String, String)> = Vec::new();
    let mut needed: BTreeMap<String, AssetSummary> = BTreeMap::new();
    let mut hash_input = String::new();
    let mut bytes = 0u64;
    for (url, summary) in &mut pages {
        let Some(summary) = summary else { continue };
        let html_sum = &summary.sha256_hex;
        let page_version = hex(&sha256(
            format!(
                "page\n{url}\n{html_sum}\n{}\n{}",
                current_index.matching(url),
                headers_index.matching(url)
            )
            .as_bytes(),
        ))[..16]
            .to_string();
        stored.pages.push(url.clone());
        page_versions.push((url.clone(), page_version));
        bytes += summary.bytes;
        hash_input.push_str(&format!("page {url} {html_sum}\n"));
        let mut wanted = std::mem::take(&mut summary.files);
        while let Some(rel) = wanted.pop() {
            // A page is stored as a page (or not at all, outside the scope), never as a file of another page
            if needed.contains_key(&rel) || rel == SCRIPT_FILE || served_url(&rel).is_some() {
                continue;
            }
            let Some(asset_bytes) = read(&rel) else {
                continue;
            };
            let file_url = format!("{base}/{rel}");
            let lower = rel.to_ascii_lowercase();
            // What a stored file names in turn: the fonts of a stylesheet, the icons of a web app manifest
            let more = if lower.ends_with(".css") {
                css_urls(&String::from_utf8_lossy(&asset_bytes))
            } else if lower.ends_with(".webmanifest") {
                manifest_urls(&String::from_utf8_lossy(&asset_bytes))
            } else {
                Vec::new()
            };
            wanted.extend(more.iter().filter_map(|value| {
                unmounted(base, &resolve(&file_url, value)?).map(str::to_string)
            }));
            let asset_summary = AssetSummary {
                bytes: asset_bytes.len() as u64,
                sha256_hex: hex(&sha256(&asset_bytes)),
            };
            needed.insert(rel, asset_summary);
        }
    }
    bytes += needed.values().map(|asset| asset.bytes).sum::<u64>();
    for (rel, asset) in needed {
        let sum = asset.sha256_hex;
        // A hash in the name counts for a file the build wrote. One in the output was placed by the render program or the
        // assembly: there it counts only when it is the hash of the contents (the JS a render package writes with its pages)
        let hashed = hashed_name(&rel)
            && (indexed_file(&rel, &out_set).is_none() || names_its_contents(&rel, &sum));
        hash_input.push_str(&format!(
            "{} {base}/{rel} {sum}\n",
            if hashed { "hashed" } else { "fixed" }
        ));
        if hashed {
            &mut stored.hashed
        } else {
            &mut stored.fixed
        }
        .push((format!("{base}/{rel}"), sum));
    }
    // The version: the scope, the Service Worker's code, every stored page and file, and the headers they are served
    // with (the pages' policy among them), before the version header is written into them
    let version = hex(&sha256(
        format!("{WORKER_JS}\n{base}{scope}\n{hash_input}\n{current_headers}\n{headers}")
            .as_bytes(),
    ))[..16]
        .to_string();
    let headers_version = hex(&sha256(
        format!("{current_headers}\n{}", non_page_rules(&headers, &pages)).as_bytes(),
    ))[..16]
        .to_string();
    fs::write(
        out.join(SCRIPT_FILE),
        worker_js(
            &version,
            &headers_version,
            Some(scope),
            &page_versions,
            &stored,
            base,
        ),
    )
    .map_err(|e| format!("cannot write {SCRIPT_FILE}: {e}"))?;

    headers = with_version_header(&headers, &page_versions);
    push_rule(&mut headers, &script_rule(base));
    fs::write(&headers_file, headers).map_err(|e| format!("cannot write _headers: {e}"))?;
    Ok(Applied::Stores {
        scope: scope.clone(),
        version,
        pages: stored.pages.len(),
        files: stored.hashed.len() + stored.fixed.len(),
        bytes,
    })
}

/// What [`share_one_version`] wrote.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Shared {
    /// `_headers` of the output, with the one version in the rule of every stored page
    pub headers: String,
    /// `/sw.js` with the one version for every stored page: what is published in place of the file in the output
    pub script: String,
    /// The version of that `/sw.js`
    pub version: String,
    /// The version every stored page carries
    pub pages_version: String,
    /// How many pages carry it
    pub pages: usize,
}

impl Shared {
    pub fn line(&self) -> String {
        format!(
            "Service Worker: _headers has more rules than it may, so the {} stored pages carry one version ({}) in place of a version each, and their rules are folded like those of other pages. /sw.js is now version {}. When one stored page changes, a browser fetches all of them again at the next installation",
            self.pages, self.pages_version, self.version
        )
    }
}

/// Gives the pages the Service Worker in `out` stores one version between them, in place of a version each
/// ([`apply`]), so that their `_headers` rules can be folded: a rule that carries a page's own version is like no other
/// rule. The publication calls this only when `_headers` has more rules than it may and folding the rules as they are
/// did not bring them under the limit (Issue #280). `headers` is the output's `_headers` as [`apply`] left it (rules
/// added to it since are kept).
///
/// Nothing is written here. The two texts are given back, and the publication writes them where it publishes, once the
/// checks have passed: the output stays as [`apply`] left it, so a publication that stops on a check can be run again
/// on the same output (a `/sw.js` written here, with `_headers` still as it was, would no longer agree with it).
///
/// What the Service Worker stores is read from the `/sw.js` that [`apply`] wrote, so this needs nothing passed on from
/// [`apply`]: a caller that uses [`apply`] and the publication by themselves gets the same as `hermet build`.
///
/// - The one version is made from every stored page's own version (its URL, its HTML and the rules that match it), so
///   it changes when one page's HTML or policy does, and stays when only another file changes.
/// - The Service Worker's version is another one than [`apply`] gave: a build that goes from a version each to one
///   version, or back, is a new version to the browser even when nothing else changed, and no page stored the other
///   way is taken for a page of this one (a stored copy is reused by the header it carries).
///
/// `None` when `out` has no `/sw.js` that [`apply`] wrote with pages to store (no Service
/// Worker, the one that removes itself, a file of the site's own), or when `headers` does not have each stored page's
/// version in that page's rule.
pub(crate) fn share_one_version(out: &Path, headers: &str) -> Option<Shared> {
    let Ok(js) = fs::read_to_string(out.join(SCRIPT_FILE)) else {
        return None;
    };
    // Only the file apply wrote: it starts as the Service Worker's code does, and has the two lines as worker_js fills them
    if js.lines().next() != WORKER_JS.lines().next() {
        return None;
    }
    let (version_line, pages_line) = ("const VERSION = ", "const PAGES = new Map(");
    let value = |start: &str, end: &str| {
        js.lines()
            .find_map(|l| l.strip_prefix(start)?.strip_suffix(end))
            .and_then(Json::parse)
    };
    let (Some(version), Some(listed)) = (value(version_line, ";"), value(pages_line, ");")) else {
        return None;
    };
    let Some(version) = version.str() else {
        return None;
    };
    let pages: Vec<(String, String)> = listed
        .list()
        .iter()
        .filter_map(|pair| match pair.list() {
            [url, version] => Some((url.str()?.to_string(), version.str()?.to_string())),
            _ => None,
        })
        .collect();
    if pages.is_empty() || pages.len() != listed.list().len() {
        return None;
    }
    let all: String = pages
        .iter()
        .map(|(url, version)| format!("{url} {version}\n"))
        .collect();
    let pages_version = hex(&sha256(
        format!("one version for the pages\n{all}").as_bytes(),
    ))[..16]
        .to_string();
    let version = hex(&sha256(
        format!("{version}\none version for the pages\n{pages_version}").as_bytes(),
    ))[..16]
        .to_string();
    let mut page_map: HashMap<&str, &str> = HashMap::with_capacity(pages.len());
    for (page, version) in &pages {
        page_map.entry(page.as_str()).or_insert(version.as_str());
    }
    // The version line of each stored page's rule, as with_version_header wrote it
    let mut own: Option<&str> = None;
    let mut changed = 0;
    let mut with_one = String::with_capacity(headers.len());
    for line in headers.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        if let Some(url) = rule_url(body) {
            own = page_map.get(url).copied();
        } else if let Some(expected) = own {
            if body
                .trim()
                .strip_prefix(VERSION_HEADER)
                .and_then(|rest| rest.strip_prefix(": "))
                == Some(expected)
            {
                let indent = &body[..body.len() - body.trim_start().len()];
                with_one.push_str(&format!(
                    "{indent}{VERSION_HEADER}: {pages_version}{}",
                    &line[body.len()..]
                ));
                own = None;
                changed += 1;
                continue;
            }
        }
        with_one.push_str(line);
    }
    if changed != pages.len() {
        return None;
    }
    let shared: Vec<(String, String)> = pages
        .iter()
        .map(|(url, _)| (url.clone(), pages_version.clone()))
        .collect();
    let script: String = js
        .split_inclusive('\n')
        .map(|line| {
            let end = &line[line.trim_end_matches(['\n', '\r']).len()..];
            if line.starts_with(version_line) {
                format!("{version_line}{};{end}", json_string(&version))
            } else if line.starts_with(pages_line) {
                format!("{pages_line}{});{end}", pairs_js(&shared))
            } else {
                line.to_string()
            }
        })
        .collect();
    Some(Shared {
        headers: with_one,
        script,
        version,
        pages_version,
        pages: pages.len(),
    })
}

/// The `_headers` rule of `/sw.js`: looked up again at every check for an update (so a new version and the removal
/// reach the browser), never taken for another type, and allowed to fetch from its own site only.
pub fn script_rule(base: &str) -> String {
    format!("{base}{SCRIPT_URL}\n  Cache-Control: no-cache\n  X-Content-Type-Options: nosniff\n  Content-Security-Policy: default-src 'none'; connect-src 'self'\n")
}

fn push_rule(headers: &mut String, rule: &str) {
    if !headers.is_empty() && !headers.ends_with('\n') {
        headers.push('\n');
    }
    headers.push_str(rule);
}

/// A list of pairs as `/sw.js` has it: `[["/a/","…"],["/b/","…"]]`.
fn pairs_js(items: &[(String, String)]) -> String {
    format!(
        "[{}]",
        items
            .iter()
            .map(|(url, sum)| format!("[{},{}]", json_string(url), json_string(sum)))
            .collect::<Vec<_>>()
            .join(",")
    )
}

/// The Service Worker's code for one build. `scope` is `None` for the one that removes itself. `pages` are the stored
/// pages with the version of each; the files are `stored.hashed` and `stored.fixed`.
fn worker_js(
    version: &str,
    headers_version: &str,
    scope: Option<&str>,
    pages: &[(String, String)],
    stored: &Stored,
    base: &str,
) -> String {
    let pairs = pairs_js;
    let filled = [
        ("\"__HERMET_SW_VERSION__\"", json_string(version)),
        (
            "\"__HERMET_SW_HEADERS_VERSION__\"",
            json_string(headers_version),
        ),
        (
            "__HERMET_SW_SCOPE__",
            scope.map_or("null".to_string(), |scope| {
                json_string(&format!("{base}{scope}"))
            }),
        ),
        (
            "\"/sw.js?complete\"",
            json_string(&format!("{base}{SCRIPT_URL}?complete")),
        ),
        ("__HERMET_SW_PAGES__", pairs(pages)),
        ("__HERMET_SW_HASHED__", pairs(&stored.hashed)),
        ("__HERMET_SW_FIXED__", pairs(&stored.fixed)),
    ];
    let mut js = WORKER_JS.to_string();
    for (mark, value) in filled {
        assert_eq!(
            js.matches(mark).count(),
            1,
            "the Service Worker's code has {mark} once"
        );
        js = js.replace(mark, &value);
    }
    js
}

/// The path part of a `_headers` rule URL (stripping `https://host` if present).
fn rule_path(url: &str) -> &str {
    url.strip_prefix("https://")
        .map_or(url, |rest| rest.find('/').map_or("/", |i| &rest[i..]))
}

/// Whether a `_headers` rule path contains a `*` wildcard or `:name` parameter segment (matching `rule_matches`).
fn is_pattern_path(path: &str) -> bool {
    path.contains('*')
        || path
            .as_bytes()
            .windows(2)
            .any(|w| w[0] == b':' && w[1].is_ascii_alphabetic())
}

/// Read-only index of `_headers` rule blocks, separating exact `rule_path` rules from wildcard/`:param` pattern rules
/// while preserving original `_headers` block order when emitting matches.
struct HeaderIndex<'a> {
    blocks: Vec<String>,
    exact: HashMap<&'a str, Vec<usize>>,
    patterns: Vec<(usize, &'a str)>,
}

impl<'a> HeaderIndex<'a> {
    fn new(headers: &'a str) -> Self {
        let mut blocks: Vec<String> = Vec::new();
        let mut exact: HashMap<&'a str, Vec<usize>> = HashMap::new();
        let mut patterns: Vec<(usize, &'a str)> = Vec::new();
        for line in headers.split_inclusive('\n') {
            let body = line.trim_end_matches(['\n', '\r']);
            if let Some(url) = rule_url(body) {
                let idx = blocks.len();
                let mut block = String::with_capacity(body.len() + 1);
                block.push_str(body);
                block.push('\n');
                blocks.push(block);
                let path = rule_path(url);
                if path.starts_with('/') && is_pattern_path(path) {
                    patterns.push((idx, path));
                } else {
                    exact.entry(path).or_default().push(idx);
                }
            } else if let Some(current) = blocks.last_mut() {
                current.push_str(body);
                current.push('\n');
            }
        }
        Self {
            blocks,
            exact,
            patterns,
        }
    }

    fn matching(&self, page_url: &str) -> String {
        let encoded = served_pathname(page_url);
        let mut matched: Vec<usize> = Vec::new();
        if let Some(indices) = self.exact.get(page_url) {
            matched.extend_from_slice(indices);
        }
        if encoded != page_url && encoded.starts_with('/') {
            if let Some(indices) = self.exact.get(encoded.as_str()) {
                matched.extend_from_slice(indices);
            }
        }
        for &(idx, path) in &self.patterns {
            if path == page_url || rule_matches(path, page_url) || rule_matches(path, &encoded) {
                matched.push(idx);
            }
        }
        if matched.is_empty() {
            return String::new();
        }
        if matched.len() > 1 {
            matched.sort_unstable();
        }
        let cap: usize = matched.iter().map(|&idx| self.blocks[idx].len()).sum();
        let mut out = String::with_capacity(cap);
        for idx in matched {
            out.push_str(&self.blocks[idx]);
        }
        out
    }
}

/// The rules in `headers` that match `page_url` (exact, wildcard/`:param`, or host-qualified).
#[cfg(test)]
fn matching_rules(headers: &str, page_url: &str) -> String {
    HeaderIndex::new(headers).matching(page_url)
}

/// The rules in `headers` that are not exact rules for a generated page in `pages` (asset rules and wildcard rules).
fn non_page_rules<V>(headers: &str, pages: &BTreeMap<String, V>) -> String {
    let mut keep = false;
    let mut out = String::new();
    for line in headers.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        if let Some(url) = rule_url(body) {
            keep = !pages.contains_key(url);
        }
        if keep {
            out.push_str(body);
            out.push('\n');
        }
    }
    out
}

/// `headers` with the header lines of the rules that apply to one of `pages` rewritten: `change(name, value)` gives the
/// new value, or `None` to keep the line.
fn map_page_rules(
    headers: &str,
    pages: &[&str],
    change: &dyn Fn(&str, &str) -> Option<String>,
) -> String {
    let page_set: HashSet<&str> = pages.iter().copied().collect();
    let mut applies = false;
    let mut out = String::with_capacity(headers.len());
    for line in headers.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        if let Some(url) = rule_url(body) {
            applies = page_set.contains(url)
                || (url.starts_with('/')
                    && is_pattern_path(url)
                    && pages.iter().any(|page| rule_matches(url, page)));
        } else if applies && !body.trim().starts_with(['#', '!']) {
            if let Some((name, value)) = body.split_once(':') {
                if let Some(new) = change(name.trim(), value.trim()) {
                    let indent = &body[..body.len() - body.trim_start().len()];
                    out.push_str(&format!(
                        "{indent}{}: {new}{}",
                        name.trim(),
                        &line[body.len()..]
                    ));
                    continue;
                }
            }
        }
        out.push_str(line);
    }
    out
}

/// `headers` with each page's version header in the rule of each of `pages`: at the end of the rule written for
/// exactly that URL, or in a new rule when the page has none of its own (its headers come from a pattern).
fn with_version_header(headers: &str, pages: &[(String, String)]) -> String {
    let mut page_map: HashMap<&str, &str> = HashMap::with_capacity(pages.len());
    for (page, version) in pages {
        page_map.entry(page.as_str()).or_insert(version.as_str());
    }
    let mut seen: HashSet<&str> = HashSet::with_capacity(pages.len());
    let mut out = String::with_capacity(headers.len() + pages.len() * 40);
    // The rule being read is one of the pages' own, and the header has not been written into it yet
    let mut open: Option<&str> = None;
    let close = |out: &mut String, open: &mut Option<&str>| {
        if let Some(version) = open.take() {
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&format!("  {VERSION_HEADER}: {version}\n"));
        }
    };
    for line in headers.split_inclusive('\n') {
        if let Some(url) = rule_url(line) {
            close(&mut out, &mut open);
            if let Some(&version) = page_map.get(url) {
                // Two rules for one URL: the header goes into the first
                if seen.insert(url) {
                    open = Some(version);
                }
            }
        }
        out.push_str(line);
    }
    close(&mut out, &mut open);
    for (page, version) in pages
        .iter()
        .filter(|(page, _)| !seen.contains(page.as_str()))
    {
        push_rule(
            &mut out,
            &format!("{page}\n  {VERSION_HEADER}: {version}\n"),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "'sha256-X'";

    #[test]
    fn the_policy_of_a_page_that_registers() {
        // Hermet's policy: the hash joins script-src, the policy replaces 'none', worker-src is added
        let csp = "default-src 'none'; script-src 'sha256-A'; style-src 'sha256-B'; connect-src 'self'; require-trusted-types-for 'script'; trusted-types 'none'";
        let with = page_csp(csp, HASH);
        assert_eq!(with, "default-src 'none'; script-src 'sha256-A' 'sha256-X'; style-src 'sha256-B'; connect-src 'self'; require-trusted-types-for 'script'; trusted-types hermet-sw; worker-src 'self'");
        // Unchanged when it is there already
        assert_eq!(page_csp(&with, HASH), with);
        // A page without scripts until now
        assert_eq!(
            page_csp(
                "default-src 'none'; script-src 'none'; trusted-types 'none'",
                HASH
            ),
            "default-src 'none'; script-src 'sha256-X'; trusted-types hermet-sw; worker-src 'self'"
        );
        // A policy of the site's own beside it that does not restrict scripts is left alone; a worker-src the site
        // wrote gets 'self' (in place of 'none', or beside what it has) and is not written twice
        assert_eq!(
            page_csp(
                "frame-ancestors 'none', default-src 'none'; script-src 'none'; worker-src 'none'",
                HASH
            ),
            "frame-ancestors 'none', default-src 'none'; script-src 'sha256-X'; worker-src 'self'"
        );
        // A policy with default-src and no script-src gets one: the words of default-src and the hash (review of 29ba945)
        assert_eq!(
            page_csp("default-src 'self'", HASH),
            "default-src 'self'; script-src 'self' 'sha256-X'; worker-src 'self'"
        );
        assert_eq!(
            page_csp("default-src 'none'", HASH),
            "default-src 'none'; script-src 'sha256-X'; worker-src 'self'"
        );
        assert_eq!(page_csp("img-src *; DEFAULT-SRC 'self' https:; style-src 'self'", HASH), "img-src *; DEFAULT-SRC 'self' https:; script-src 'self' https: 'sha256-X'; style-src 'self'; worker-src 'self'");
        let twice = page_csp("default-src 'self'", HASH);
        assert_eq!(page_csp(&twice, HASH), twice);
        assert_eq!(
            page_csp("script-src 'none'; worker-src blob:", HASH),
            "script-src 'sha256-X'; worker-src blob: 'self'"
        );
        assert_eq!(
            page_csp("script-src 'sha256-X'; worker-src 'self' blob:", HASH),
            "script-src 'sha256-X'; worker-src 'self' blob:"
        );
    }

    #[test]
    fn the_registration_script() {
        let script = registration_script("/guide/", "");
        assert!(
            script.contains("{scope:\"/guide/\"}")
                && script.contains("createPolicy(\"hermet-sw\"")
                && !script.contains('\n'),
            "{script}"
        );
        assert_eq!(
            registration_hash("/guide/", ""),
            format!("'sha256-{}'", base64(&sha256(script.as_bytes())))
        );
        assert_ne!(registration_hash("/guide/", ""), registration_hash("/", ""));
        let page = "<!doctype html><html><head><title>x</title></HEAD><body></body></html>";
        let with = with_registration(page, &script).unwrap().unwrap();
        assert_eq!(with, format!("<!doctype html><html><head><title>x</title><script>{script}</script></HEAD><body></body></html>"));
        // Not twice
        assert_eq!(with_registration(&with, &script), Ok(None));
        let e = with_registration("<p>no head</p>", &script).unwrap_err();
        assert_eq!(e, "the page has no <head>…</head>, so the script that registers the Service Worker cannot be added");
    }

    #[test]
    fn what_a_page_needs() {
        let html = r#"<!doctype html><html><head>
<link rel="stylesheet" href="/static/fonts.0123456789abcdef.css">
<link rel="preload" as="style" href="/static/other.css">
<link rel="preload" as="video" href="/static/film.mp4">
<link rel="icon" href="/favicon.svg"><link rel="manifest" href="/manifest.webmanifest">
<link rel="canonical" href="/guide/a/"><link rel="alternate" href="/feed.xml">
<script type="importmap">{"imports":{"uplot":"/assets/uplot.0123456789abcdef.js"},"integrity":{"/assets/uplot.0123456789abcdef.js":"sha256-a","/assets/later.0123456789abcdef.js":"sha256-b"}}</script>
<script type="module" src="/assets/menu.0123456789abcdef.js"></script>
<style>@font-face{font-family:x;src:url("/static/fonts/x.0123456789abcdef.woff2") format("woff2")}</style>
</head><body>
<img src="/static/img/a.0123456789abcdef.png" srcset="/static/img/a.0123456789abcdef.png 1x, b.png 2x">
<picture><source srcset="/c.avif"><img src="../d.png"></picture>
<video poster="/poster.png" src="/static/film.mp4"><source src="/static/film.webm"></video>
<audio src="/static/sound.mp3"></audio>
<img src="https://example.com/e.png"><a href="/guide/b/">b</a>
</body></html>"#;
        let mut found = page_files("/guide/a/", html);
        found.sort();
        found.dedup();
        assert_eq!(
            found,
            [
                "assets/later.0123456789abcdef.js",
                "assets/menu.0123456789abcdef.js",
                "assets/uplot.0123456789abcdef.js",
                "c.avif",
                "favicon.svg",
                "guide/a/b.png",
                "guide/d.png",
                "manifest.webmanifest",
                "poster.png",
                "static/fonts.0123456789abcdef.css",
                "static/fonts/x.0123456789abcdef.woff2",
                "static/img/a.0123456789abcdef.png",
                "static/other.css",
            ]
        );
        assert_eq!(css_urls("@font-face{src:url(\"a.woff2\"),url('b.woff'),URL( c.woff2 ),url(data:font/woff2;base64,AA)}"), ["a.woff2", "b.woff", "c.woff2"]);
        assert_eq!(
            manifest_urls(
                r#"{"name":"x","icons":[{"src":"/icons/a.png","sizes":"192x192"},{"src":"icons/b.png"},{"sizes":"1x1"}]}"#
            ),
            ["/icons/a.png", "icons/b.png"]
        );
        assert!(manifest_urls("not json").is_empty() && import_map_urls("not json").is_empty());
    }

    #[test]
    fn names_with_a_hash() {
        for yes in [
            "static/img/logo.0123456789abcdef.png",
            "assets/menu.0123456789abcdef.js",
            "static/fonts.0123456789abcdef.css",
            "static/a.b.0123456789abcdef.woff2",
        ] {
            assert!(hashed_name(yes), "{yes}");
        }
        for no in [
            "logo.0123456789abcdef.png",
            "static/logo.png",
            "static/logo.0123456789abcdeg.png",
            "static/logo.0123456789abcde.png",
            "static/.0123456789abcdef.png",
            "assets/0123456789abcdef.js",
        ] {
            assert!(!hashed_name(no), "{no}");
        }
    }

    #[test]
    fn page_rules_get_the_policy_and_the_version() {
        let headers = "/assets/*\n  Cache-Control: immutable\n/a/\n  content-security-policy: default-src 'none'; script-src 'none'\n  x-content-type-options: nosniff\n/blog/*\n  Content-Security-Policy: default-src 'none'; script-src 'none'\n/*.svg\n  Content-Security-Policy: default-src 'none'; sandbox\n";
        let change = |name: &str, value: &str| {
            name.eq_ignore_ascii_case("content-security-policy")
                .then(|| page_csp(value, HASH))
        };
        let with = map_page_rules(headers, &["/a/", "/blog/x/"], &change);
        // The page's own rule and the pattern that applies to a page; not the rules of other files
        assert_eq!(
            with,
            "/assets/*\n  Cache-Control: immutable\n/a/\n  content-security-policy: default-src 'none'; script-src 'sha256-X'; worker-src 'self'\n  x-content-type-options: nosniff\n/blog/*\n  Content-Security-Policy: default-src 'none'; script-src 'sha256-X'; worker-src 'self'\n/*.svg\n  Content-Security-Policy: default-src 'none'; sandbox\n"
        );
        // Each page's version goes to the end of its own rule; a page without one gets a rule
        let pair = |u: &str, v: &str| (u.to_string(), v.to_string());
        let versioned = with_version_header(
            "/a/\n  x: 1\n/b/\n  x: 2",
            &[pair("/a/", "va"), pair("/b/", "vb"), pair("/c/", "vc")],
        );
        assert_eq!(versioned, "/a/\n  x: 1\n  hermet-sw-version: va\n/b/\n  x: 2\n  hermet-sw-version: vb\n/c/\n  hermet-sw-version: vc\n");
        assert_eq!(
            with_version_header("/a/\n  x: 1\n/a/\n  y: 1\n", &[pair("/a/", "va")]),
            "/a/\n  x: 1\n  hermet-sw-version: va\n/a/\n  y: 1\n"
        );
        // A policy with an HTTPS source is a header of its rule, not the start of another: the policy is changed, and
        // the version goes after the rule's last header (review of 4a6e755)
        let insights = "/a/\n  Content-Security-Policy: default-src 'none'; script-src https://static.cloudflareinsights.com\n  x: 1\n";
        let with = map_page_rules(insights, &["/a/"], &change);
        assert_eq!(with, "/a/\n  Content-Security-Policy: default-src 'none'; script-src https://static.cloudflareinsights.com 'sha256-X'; worker-src 'self'\n  x: 1\n");
        assert_eq!(
            with_version_header(&with, &[pair("/a/", "va")]),
            format!("{with}  hermet-sw-version: va\n")
        );
        // A rule with a host is a rule of its own, as Wrangler reads it: the page's rule ends before it
        assert_eq!(
            with_version_header(
                "/a/\n  x: 1\nhttps://example.com/a/\n  y: 1\n",
                &[pair("/a/", "va")]
            ),
            "/a/\n  x: 1\n  hermet-sw-version: va\nhttps://example.com/a/\n  y: 1\n"
        );
    }

    #[test]
    fn header_index_and_rule_helpers_preserve_order_hosts_encoding_and_duplicates() {
        // Interleaved pattern, exact, host-qualified, duplicate, and percent-encoded rules
        let headers = concat!(
            "# leading comment ignored\r\n",
            "/docs/*\r\n",
            "  x-wildcard: 1\r\n",
            "/docs/a/\n",
            "  x-exact: first\n",
            "/docs/:slug/\n",
            "  x-param: 1\n",
            "https://example.com/docs/a/\n",
            "  x-host: 1\n",
            "/docs/hello%20world/\n",
            "  x-encoded: 1\n",
            "/docs/a/\n",
            "  x-exact: second\n",
            "/*\n",
            "  x-all: 1\n",
            "/other/\n",
            "  x-other: 1"
        );
        let index = HeaderIndex::new(headers);

        // /docs/a/ matches /docs/*, first /docs/a/, /docs/:slug/, host-qualified /docs/a/, second /docs/a/, and /* in original order
        let matched_a = matching_rules(headers, "/docs/a/");
        assert_eq!(matched_a, index.matching("/docs/a/"));
        assert_eq!(
            matched_a,
            concat!(
                "/docs/*\n  x-wildcard: 1\n",
                "/docs/a/\n  x-exact: first\n",
                "/docs/:slug/\n  x-param: 1\n",
                "https://example.com/docs/a/\n  x-host: 1\n",
                "/docs/a/\n  x-exact: second\n",
                "/*\n  x-all: 1\n",
            )
        );

        // Percent-encoded path via served_pathname matches /docs/hello%20world/ in original order
        assert_eq!(
            index.matching("/docs/hello world/"),
            concat!(
                "/docs/*\n  x-wildcard: 1\n",
                "/docs/:slug/\n  x-param: 1\n",
                "/docs/hello%20world/\n  x-encoded: 1\n",
                "/*\n  x-all: 1\n",
            )
        );

        // /other/ (missing trailing newline in input) gets normalized with trailing newline
        assert_eq!(
            index.matching("/other/"),
            "/*\n  x-all: 1\n/other/\n  x-other: 1\n"
        );

        // map_page_rules: rewrites exact, duplicate exact, wildcard, and :param rules matching pages,
        // leaves non-matching exact rules and host-qualified rules untouched
        let map_input = concat!(
            "/docs/a/\n  content-security-policy: default-src 'none'\n",
            "/docs/:slug/\n  content-security-policy: default-src 'none'\n",
            "https://example.com/docs/a/\n  content-security-policy: default-src 'none'\n",
            "/docs/a/\n  content-security-policy: default-src 'self'\n",
            "/other/\n  content-security-policy: default-src 'none'\n",
        );
        let change = |name: &str, value: &str| {
            name.eq_ignore_ascii_case("content-security-policy")
                .then(|| page_csp(value, HASH))
        };
        let mapped = map_page_rules(map_input, &["/docs/a/"], &change);
        assert_eq!(
            mapped,
            concat!(
                "/docs/a/\n  content-security-policy: default-src 'none'; script-src 'sha256-X'; worker-src 'self'\n",
                "/docs/:slug/\n  content-security-policy: default-src 'none'; script-src 'sha256-X'; worker-src 'self'\n",
                "https://example.com/docs/a/\n  content-security-policy: default-src 'none'\n",
                "/docs/a/\n  content-security-policy: default-src 'self'; script-src 'self' 'sha256-X'; worker-src 'self'\n",
                "/other/\n  content-security-policy: default-src 'none'\n",
            )
        );

        // share_one_version: rewrites every stored page's version line, preserving host-qualified and duplicate rules
        let (out, public) = site("share-order", CSP);
        // Add a duplicate rule and a host-qualified rule for /docs/a/
        let orig_headers = fs::read_to_string(out.join("_headers")).unwrap();
        fs::write(
            out.join("_headers"),
            format!(
                "{orig_headers}https://example.com/docs/a/\n  x-host: 1\n/docs/a/\n  x-dup: 1\n"
            ),
        )
        .unwrap();
        apply(
            &out,
            &public,
            &ServiceWorker::Scope("/docs/".to_string()),
            "",
        )
        .unwrap();
        let staged = fs::read_to_string(out.join("_headers")).unwrap();
        let shared = share_one_version(&out, &staged)
            .expect("share_one_version should rewrite all stored pages");
        assert_eq!(shared.pages, 2);
        assert_eq!(
            shared
                .headers
                .matches(&format!("  {VERSION_HEADER}: {}", shared.pages_version))
                .count(),
            2
        );
        assert!(shared
            .headers
            .contains("https://example.com/docs/a/\n  x-host: 1\n"));
        assert!(shared.headers.contains("/docs/a/\n  x-dup: 1\n"));
        // Missing one stored page's version line returns None
        let broken = staged.replacen(&format!("  {VERSION_HEADER}:"), "  x-other:", 1);
        assert!(share_one_version(&out, &broken).is_none());
        let _ = fs::remove_dir_all(out.parent().unwrap());
    }

    /// A finished output and a public directory: two pages under /docs/, one outside, a rule for each (as
    /// `write_prerendered` writes them), a font CSS file with its font, an image of static/ and one of public/.
    fn site(name: &str, csp: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("hermet-sw-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (out, public) = (root.join("out"), root.join("public"));
        let put = |dir: &Path, rel: &str, text: &str| {
            let file = dir.join(rel);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        };
        let page = |title: &str| {
            format!("<!doctype html><html><head><title>{title}</title><link rel=\"stylesheet\" href=\"/static/fonts.0123456789abcdef.css\"></head><body><img src=\"/static/img/a.0123456789abcdef.png\"><img src=\"/logo.svg\"><img src=\"/missing.png\"><a href=\"/docs/b/\">b</a></body></html>")
        };
        put(&out, "index.html", &page("home"));
        put(&out, "docs/a/index.html", &page("a"));
        put(&out, "docs/b/index.html", &page("b"));
        put(&out, "_headers", &["/", "/docs/a/", "/docs/b/"].map(|url| format!("{url}\n  content-security-policy: {csp}\n  x-content-type-options: nosniff\n")).concat());
        put(
            &public,
            "static/fonts.0123456789abcdef.css",
            "@font-face{font-family:x;src:url(\"/static/fonts/x.0123456789abcdef.woff2\")}",
        );
        put(&public, "static/fonts/x.0123456789abcdef.woff2", "font");
        put(&public, "static/img/a.0123456789abcdef.png", "image");
        put(&public, "logo.svg", "<svg/>");
        put(
            &public,
            "_headers",
            "/static/*\n  Cache-Control: public, max-age=31536000, immutable\n",
        );
        (out, public)
    }

    const CSP: &str = "default-src 'none'; script-src 'none'; require-trusted-types-for 'script'; trusted-types 'none'";

    /// A site under a base path: the same pages and files are stored, each under its URL there, and the scope is there too
    #[test]
    fn a_site_under_a_base_path_stores_the_same_files() {
        let run = |name: &str, base: &str| {
            let (out, public) = site(name, CSP);
            // What the build gives apply for that base path: URLs in the pages and the CSS, and the rules of _headers
            for (dir, rel) in [
                (&out, "index.html"),
                (&out, "docs/a/index.html"),
                (&out, "docs/b/index.html"),
                (&public, "static/fonts.0123456789abcdef.css"),
            ] {
                let text = fs::read_to_string(dir.join(rel))
                    .unwrap()
                    .replace("=\"/", &format!("=\"{base}/"))
                    .replace("(\"/", &format!("(\"{base}/"));
                fs::write(dir.join(rel), text).unwrap();
            }
            for dir in [&out, &public] {
                let text = fs::read_to_string(dir.join("_headers")).unwrap();
                let rules: String = text
                    .split_inclusive('\n')
                    .map(|line| match line.starts_with('/') {
                        true => format!("{base}{line}"),
                        false => line.to_string(),
                    })
                    .collect();
                fs::write(dir.join("_headers"), rules).unwrap();
            }
            let scope = ServiceWorker::Scope("/docs/".to_string());
            let Applied::Stores { pages, files, .. } = apply(&out, &public, &scope, base).unwrap()
            else {
                panic!("nothing is stored");
            };
            let read = |rel: &str| fs::read_to_string(out.join(rel)).unwrap();
            let all = (read("sw.js"), read("_headers"), read("docs/a/index.html"));
            let _ = fs::remove_dir_all(out.parent().unwrap());
            (pages, files, all)
        };
        let root = run("at-the-root", "");
        let (pages, files, (js, headers, page)) = run("under-a-path", "/products/blog");
        assert_eq!((pages, files), (root.0, root.1));
        assert_eq!(files, 4);
        assert!(
            js.contains("const SCOPE = \"/products/blog/docs/\";"),
            "{js}"
        );
        for url in [
            "/products/blog/docs/a/",
            "/products/blog/logo.svg",
            "/products/blog/static/fonts/x.0123456789abcdef.woff2",
        ] {
            assert!(js.contains(&format!("\"{url}\"")), "{url}: {js}");
        }
        assert!(
            !js.contains("\"/docs/") && !js.contains("\"/static/") && !js.contains("blog/products")
        );
        assert!(
            headers.contains("\n/products/blog/sw.js\n") && !headers.contains("\n/sw.js"),
            "{headers}"
        );
        assert!(
            page.contains("(\"/products/blog/sw.js\"") || page.contains("\"/products/blog/sw.js\""),
            "{page}"
        );
        assert!(page.contains("{scope:\"/products/blog/docs/\"}"), "{page}");
    }

    #[test]
    fn only_public_assets_are_stored_including_indirect_references() {
        let (out, public) = site("asset-index", CSP);
        fs::write(public.join("_redirects"), "/a /b 301\n").unwrap();
        fs::write(out.join("search.js"), "export default []").unwrap();
        fs::write(public.join("日.png"), "image").unwrap();
        fs::write(public.join("poster.png"), "poster").unwrap();
        fs::write(
            public.join("app.css"),
            "body { background: url(/_headers) }",
        )
        .unwrap();
        fs::write(
            out.join("app.webmanifest"),
            r#"{"icons":[{"src":"/_redirects"},{"src":"/%E6%97%A5.png"}]}"#,
        )
        .unwrap();
        fs::write(out.join("docs/a/index.html"), r#"<html><head>
            <link rel="stylesheet" href="/app.css"><link rel="manifest" href="/app.webmanifest">
            <script type="importmap">{"imports":{"index":"../../search.js","unused":"/_headers"}}</script>
            </head><body><video poster="/_redirects"></video><video poster="../../poster.png"></video>
            <img src="/static%2Fimg/a.0123456789abcdef.png"></body></html>"#).unwrap();
        fs::write(
            out.join("docs/b/index.html"),
            "<html><head></head><body></body></html>",
        )
        .unwrap();
        let result = apply(
            &out,
            &public,
            &ServiceWorker::Scope("/docs/".to_string()),
            "",
        )
        .unwrap();
        let Applied::Stores { files, .. } = result else {
            panic!("expected files")
        };
        let js = fs::read_to_string(out.join(SCRIPT_FILE)).unwrap();
        for rel in [
            "search.js",
            "poster.png",
            "app.css",
            "app.webmanifest",
            "日.png",
        ] {
            assert!(js.contains(&format!("\"/{rel}\"")), "{rel}");
        }
        assert_eq!(files, 5);
        let _ = fs::remove_dir_all(out.parent().unwrap());
    }

    #[test]
    fn static_generation_writes_the_service_worker() {
        let (out, public) = site("scope", CSP);
        let applied = apply(
            &out,
            &public,
            &ServiceWorker::Scope("/docs/".to_string()),
            "",
        )
        .unwrap();
        let Applied::Stores {
            scope,
            version,
            pages,
            files,
            bytes,
        } = &applied
        else {
            panic!("{applied:?}")
        };
        assert_eq!(
            (scope.as_str(), *pages, *files),
            ("/docs/", 2, 4),
            "{applied:?}"
        );
        // The size: the two stored pages as written (with the registration) and the four files, before compression (Issue #127)
        let on_disk = |dir: &Path, rel: &str| fs::metadata(dir.join(rel)).unwrap().len();
        let total = on_disk(&out, "docs/a/index.html")
            + on_disk(&out, "docs/b/index.html")
            + [
                "static/fonts.0123456789abcdef.css",
                "static/fonts/x.0123456789abcdef.woff2",
                "static/img/a.0123456789abcdef.png",
                "logo.svg",
            ]
            .map(|f| on_disk(&public, f))
            .iter()
            .sum::<u64>();
        assert_eq!(*bytes, total);
        assert!(applied.line().contains("scope /docs/") && applied.line().ends_with(&format!("stores 2 generated pages and 4 files they need: {total} bytes ({:.1} kB) before compression, downloaded at a first visit", total as f64 / 1e3)), "{}", applied.line());
        assert_eq!(
            [0, 999, 1_000, 15_071, 999_999, 1_000_000, 19_600_000].map(size_text),
            [
                "0 bytes",
                "999 bytes",
                "1000 bytes (1.0 kB)",
                "15071 bytes (15.1 kB)",
                "999999 bytes (1000.0 kB)",
                "1000000 bytes (1.0 MB)",
                "19600000 bytes (19.6 MB)"
            ]
        );
        // /sw.js: the pages under the scope (with per-page versions), HEADERS_VERSION, and the files they need
        let js = fs::read_to_string(out.join("sw.js")).unwrap();
        let headers_version = js
            .lines()
            .find_map(|l| {
                l.strip_prefix("const HEADERS_VERSION = \"")?
                    .strip_suffix("\";")
            })
            .unwrap()
            .to_string();
        assert_eq!(headers_version.len(), 16, "{headers_version}");
        let pages_line = js
            .lines()
            .find(|l| l.starts_with("const PAGES = new Map("))
            .unwrap();
        let page_ver = |js_text: &str, url: &str| -> String {
            let needle = format!("[\"{url}\",\"");
            let rest = js_text.split_once(&needle).unwrap().1;
            rest.split_once("\"]").unwrap().0.to_string()
        };
        let ver_a = page_ver(&js, "/docs/a/");
        let ver_b = page_ver(&js, "/docs/b/");
        assert_eq!((ver_a.len(), ver_b.len()), (16, 16));
        assert_ne!(ver_a, ver_b);
        assert!(
            js.contains(&format!("const VERSION = \"{version}\";"))
                && js.contains("const SCOPE = \"/docs/\";")
                && pages_line == format!("const PAGES = new Map([[\"/docs/a/\",\"{ver_a}\"],[\"/docs/b/\",\"{ver_b}\"]]);"),
            "{js}"
        );
        let hashed = js.lines().find(|l| l.starts_with("const HASHED")).unwrap();
        assert!(
            [
                "/static/fonts.0123456789abcdef.css",
                "/static/fonts/x.0123456789abcdef.woff2",
                "/static/img/a.0123456789abcdef.png"
            ]
            .iter()
            .all(|f| hashed.contains(f))
                && !hashed.contains("logo"),
            "{hashed}"
        );
        let fixed = js.lines().find(|l| l.starts_with("const FIXED")).unwrap();
        assert_eq!(
            fixed,
            format!(
                "const FIXED = new Map([[\"/logo.svg\",\"{}\"]]);",
                hex(&sha256(b"<svg/>"))
            )
        );
        // A file in the output under a name with a hash: kept by name only when the hash is the one of its contents
        // (the JS a render package writes with its pages; Issue #125). Any other is compared by its contents, as before
        let (out2, public2) = site("named", CSP);
        let body = "export const pages = [];";
        let named = format!("assets/index.{}.js", &hex(&sha256(body.as_bytes()))[..16]);
        fs::create_dir_all(out2.join("assets")).unwrap();
        fs::write(out2.join(&named), body).unwrap();
        fs::write(out2.join("assets/other.0123456789abcdef.js"), "x").unwrap();
        let page = out2.join("docs/a/index.html");
        fs::write(&page, fs::read_to_string(&page).unwrap().replace("</head>", &format!("<script type=\"module\" src=\"/{named}\"></script><script type=\"module\" src=\"/assets/other.0123456789abcdef.js\"></script></head>"))).unwrap();
        apply(
            &out2,
            &public2,
            &ServiceWorker::Scope("/docs/".to_string()),
            "",
        )
        .unwrap();
        let js2 = fs::read_to_string(out2.join("sw.js")).unwrap();
        let line = |start: &str| {
            js2.lines()
                .find(|l| l.starts_with(start))
                .unwrap()
                .to_string()
        };
        assert!(
            line("const HASHED").contains(&named) && !line("const HASHED").contains("other."),
            "{js2}"
        );
        assert!(
            line("const FIXED").contains("/assets/other.0123456789abcdef.js")
                && !line("const FIXED").contains(&named),
            "{js2}"
        );
        assert!(
            names_its_contents(&named, &hex(&sha256(body.as_bytes())))
                && !names_its_contents(&named, &hex(&sha256(b"y")))
                && !names_its_contents("logo.svg", "00")
        );
        // Every page registers, in the scope or not, and its rule's policy allows it
        let script = registration_script("/docs/", "");
        for file in ["index.html", "docs/a/index.html", "docs/b/index.html"] {
            assert_eq!(
                fs::read_to_string(out.join(file))
                    .unwrap()
                    .matches(&format!("<script>{script}</script></head>"))
                    .count(),
                1,
                "{file}"
            );
        }
        let headers = fs::read_to_string(out.join("_headers")).unwrap();
        let policy = format!("content-security-policy: default-src 'none'; script-src {}; require-trusted-types-for 'script'; trusted-types hermet-sw; worker-src 'self'", registration_hash("/docs/", ""));
        assert_eq!(headers.matches(&policy).count(), 3, "{headers}");
        // Per-page version headers: in the rules of the stored pages only. /sw.js has its rule
        let stored_rule = |url: &str, v: &str| {
            format!(
                "{url}\n  {policy}\n  x-content-type-options: nosniff\n  hermet-sw-version: {v}\n"
            )
        };
        assert!(
            headers.contains(&stored_rule("/docs/a/", &ver_a))
                && headers.contains(&stored_rule("/docs/b/", &ver_b))
                && headers.matches("hermet-sw-version").count() == 2,
            "{headers}"
        );
        assert!(
            headers.ends_with(&script_rule(""))
                && script_rule("").starts_with("/sw.js\n  Cache-Control: no-cache\n"),
            "{headers}"
        );

        // Changing one page's HTML changes only that page's version; the other page's version and HEADERS_VERSION stay identical
        let (out_edit, public_edit) = site("page-edit", CSP);
        let a_html = fs::read_to_string(out_edit.join("docs/a/index.html"))
            .unwrap()
            .replace("<title>a</title>", "<title>a2</title>");
        fs::write(out_edit.join("docs/a/index.html"), a_html).unwrap();
        apply(
            &out_edit,
            &public_edit,
            &ServiceWorker::Scope("/docs/".to_string()),
            "",
        )
        .unwrap();
        let js_edit = fs::read_to_string(out_edit.join("sw.js")).unwrap();
        assert_ne!(page_ver(&js_edit, "/docs/a/"), ver_a);
        assert_eq!(page_ver(&js_edit, "/docs/b/"), ver_b);
        assert!(
            js_edit.contains(&format!("const HEADERS_VERSION = \"{headers_version}\";")),
            "{js_edit}"
        );

        // Changing a non-page header rule changes HEADERS_VERSION without changing unaffected page versions
        let (out_hdr, public_hdr) = site("hdr-edit", CSP);
        fs::write(
            public_hdr.join("_headers"),
            "/static/*\n  Cache-Control: public, max-age=60\n",
        )
        .unwrap();
        apply(
            &out_hdr,
            &public_hdr,
            &ServiceWorker::Scope("/docs/".to_string()),
            "",
        )
        .unwrap();
        let js_hdr = fs::read_to_string(out_hdr.join("sw.js")).unwrap();
        assert!(
            !js_hdr.contains(&format!("const HEADERS_VERSION = \"{headers_version}\";")),
            "{js_hdr}"
        );
        assert_eq!(page_ver(&js_hdr, "/docs/a/"), ver_a);
        assert_eq!(page_ver(&js_hdr, "/docs/b/"), ver_b);

        // Changing an exact page rule changes only that page's version, not HEADERS_VERSION or other pages
        let (out_pg_hdr, public_pg_hdr) = site("page-hdr-edit", CSP);
        let h_text = fs::read_to_string(out_pg_hdr.join("_headers"))
            .unwrap()
            .replace("/docs/a/\n", "/docs/a/\n  x-custom: 1\n");
        fs::write(out_pg_hdr.join("_headers"), h_text).unwrap();
        apply(
            &out_pg_hdr,
            &public_pg_hdr,
            &ServiceWorker::Scope("/docs/".to_string()),
            "",
        )
        .unwrap();
        let js_pg_hdr = fs::read_to_string(out_pg_hdr.join("sw.js")).unwrap();
        assert_ne!(page_ver(&js_pg_hdr, "/docs/a/"), ver_a);
        assert_eq!(page_ver(&js_pg_hdr, "/docs/b/"), ver_b);
        assert!(
            js_pg_hdr.contains(&format!("const HEADERS_VERSION = \"{headers_version}\";")),
            "{js_pg_hdr}"
        );

        // The same site again is the same version; another policy, another image at the same URL or another scope is another
        let again = |name: &str, csp: &str, scope: &str, change: &dyn Fn(&Path)| {
            let (out, public) = site(name, csp);
            change(&public);
            match apply(&out, &public, &ServiceWorker::Scope(scope.to_string()), "").unwrap() {
                Applied::Stores { version, .. } => version,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(&again("same", CSP, "/docs/", &|_| {}), version);
        assert_ne!(
            &again(
                "policy",
                &format!("{CSP}; img-src 'self'"),
                "/docs/",
                &|_| {}
            ),
            version
        );
        assert_ne!(
            &again("image", CSP, "/docs/", &|public| fs::write(
                public.join("logo.svg"),
                "<svg></svg>"
            )
            .unwrap()),
            version
        );
        assert_ne!(&again("whole", CSP, "/", &|_| {}), version);

        // A page that has the script already (rendered by the site's own package, whose head carries it) is not given a second one
        let (out, public) = site("twice", CSP);
        let with = fs::read_to_string(out.join("docs/a/index.html"))
            .unwrap()
            .replace("</head>", &format!("<script>{script}</script></head>"));
        fs::write(out.join("docs/a/index.html"), &with).unwrap();
        apply(
            &out,
            &public,
            &ServiceWorker::Scope("/docs/".to_string()),
            "",
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(out.join("docs/a/index.html")).unwrap(),
            with
        );

        // A generated page with </head> in a comment of its head, and with the script's text where the browser does not
        // run it (a comment, an attribute value, a <template>, the title): the script goes before the head's own end tag, once, and
        // what the page had stays as it was. A second pass over the same output writes nothing more.
        // (2026-12-06: both were searches for the text. The script went inside the comment, or was taken as there
        // already, and the build said nothing: the page then never registered, and never created the policy)
        let (out, public) = site("structure", CSP);
        let page = |head: &str| {
            format!("<!doctype html><html><head><meta charset=\"utf-8\">{head}</head><body><p>x</p></body></html>")
        };
        let cases = [
            ("docs/a/index.html", "<!-- the head ends with </head> --><title>a</title>".to_string()),
            ("docs/b/index.html", format!("<!-- <script>{script}</script> --><meta name=\"note\" content='<script>{script}</script>'><title>b</title>")),
            ("index.html", format!("<template><script>{script}</script></head></template><title>top: </head> and <script>{script}</script></title>")),
        ];
        for (file, head) in &cases {
            fs::write(out.join(file), page(head)).unwrap();
        }
        for pass in 1..=2 {
            // (a second pass is over pages that have the script, as the ones the site's own package rendered do;
            // the /sw.js of the first pass is taken away, since a /sw.js already there stops the build)
            let _ = fs::remove_file(out.join(SCRIPT_FILE));
            apply(
                &out,
                &public,
                &ServiceWorker::Scope("/docs/".to_string()),
                "",
            )
            .unwrap();
            for (file, head) in &cases {
                assert_eq!(
                    fs::read_to_string(out.join(file)).unwrap(),
                    page(&format!("{head}<script>{script}</script>")),
                    "{file}, pass {pass}"
                );
            }
        }
    }

    #[test]
    fn the_removal_and_a_file_already_there() {
        let (out, public) = site("removed", CSP);
        let pages = fs::read_to_string(out.join("docs/a/index.html")).unwrap();
        let headers = fs::read_to_string(out.join("_headers")).unwrap();
        assert_eq!(
            apply(&out, &public, &ServiceWorker::Removed, ""),
            Ok(Applied::Removes)
        );
        // /sw.js stores nothing and has no scope; the pages and their rules are as they were
        let js = fs::read_to_string(out.join("sw.js")).unwrap();
        assert!(
            js.contains("const SCOPE = null;") && js.contains("const PAGES = new Map([]);"),
            "{js}"
        );
        assert_eq!(
            fs::read_to_string(out.join("docs/a/index.html")).unwrap(),
            pages
        );
        assert_eq!(
            fs::read_to_string(out.join("_headers")).unwrap(),
            format!("{headers}{}", script_rule(""))
        );
        // A /sw.js of the site's own stops the build, wherever it is
        let e = apply(&out, &public, &ServiceWorker::Removed, "").unwrap_err();
        assert!(
            e.contains("/sw.js is already there") && e.contains("Hermet writes /sw.js itself"),
            "{e}"
        );
        let (out, public) = site("own", CSP);
        fs::write(public.join("sw.js"), "").unwrap();
        assert!(
            apply(&out, &public, &ServiceWorker::Scope("/".to_string()), "")
                .unwrap_err()
                .contains("/sw.js is already there")
        );
        // A scope with no generated page under it (a misspelled one) stops the build, and nothing is written
        let (out, public) = site("nothing", CSP);
        let before = (
            fs::read_to_string(out.join("docs/a/index.html")).unwrap(),
            fs::read_to_string(out.join("_headers")).unwrap(),
        );
        let e = apply(
            &out,
            &public,
            &ServiceWorker::Scope("/doc/".to_string()),
            "",
        )
        .unwrap_err();
        assert!(
            e.contains("no generated page is under the scope /doc/")
                && e.contains("Config::service_worker"),
            "{e}"
        );
        assert!(!out.join("sw.js").exists());
        assert_eq!(
            (
                fs::read_to_string(out.join("docs/a/index.html")).unwrap(),
                fs::read_to_string(out.join("_headers")).unwrap()
            ),
            before
        );
    }

    #[test]
    fn the_worker_s_code() {
        let pages: Vec<(String, String)> =
            vec![("/".into(), "p1".into()), ("/a \"b\"/".into(), "p2".into())];
        let stored = Stored {
            pages: pages.iter().map(|(url, _)| url.clone()).collect(),
            hashed: vec![("/assets/x.0123456789abcdef.js".into(), "aa".into())],
            fixed: vec![("/logo.png".into(), "bb".into())],
        };
        let js = worker_js(
            "0123456789abcdef",
            "fedcba9876543210",
            Some("/"),
            &pages,
            &stored,
            "",
        );
        assert!(
            js.contains("const VERSION = \"0123456789abcdef\";")
                && js.contains("const HEADERS_VERSION = \"fedcba9876543210\";")
                && js.contains("const SCOPE = \"/\";"),
            "{js}"
        );
        assert!(
            js.contains(r#"const PAGES = new Map([["/","p1"],["/a \"b\"/","p2"]]);"#),
            "{js}"
        );
        assert!(
            js.contains(r#"const HASHED = new Map([["/assets/x.0123456789abcdef.js","aa"]]);"#)
                && js.contains(r#"const FIXED = new Map([["/logo.png","bb"]]);"#),
            "{js}"
        );
        assert!(
            !js.contains("__HERMET_SW_")
                && !js.contains("self.skipWaiting")
                && !js.contains("clients.claim"),
            "{js}"
        );
        // A complete cache of the version is left as it is; the mark is written after every page and file
        assert!(
            js.contains("match(COMPLETE))) return;")
                && js.find("await Promise.all").unwrap() < js.find("cache.put(COMPLETE").unwrap(),
            "{js}"
        );
        // A mark that cannot be written deletes the cache as a file that cannot be stored does (review of f7a6b80)
        let (mark, cleanup) = (
            js.find("cache.put(COMPLETE").unwrap(),
            js.rfind("await caches.delete(CACHE);\n    throw failure;")
                .unwrap(),
        );
        assert!(
            mark < cleanup && js[mark..cleanup].contains("failure = error;"),
            "{js}"
        );
        let removal = worker_js("removed", "removed", None, &[], &Stored::default(), "");
        assert!(
            removal.contains("const SCOPE = null;") && removal.contains("new Map([])"),
            "{removal}"
        );
    }

    /// Synthetic site with `page_count` generated pages under `/docs/` and one `_headers` rule per page
    /// (plus a shared `/static/*` rule in `public/_headers`), for benchmarking `apply` and `share_one_version`.
    fn synthetic_site(name: &str, page_count: usize) -> (std::path::PathBuf, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "hermet-sw-bench-{name}-{page_count}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let (out, public) = (root.join("out"), root.join("public"));
        fs::create_dir_all(public.join("static/fonts")).unwrap();
        fs::write(
            public.join("static/fonts.0123456789abcdef.css"),
            "@font-face{font-family:x;src:url(\"/static/fonts/x.0123456789abcdef.woff2\")}",
        )
        .unwrap();
        fs::write(public.join("static/fonts/x.0123456789abcdef.woff2"), "font").unwrap();
        fs::write(
            public.join("_headers"),
            "/static/*\n  Cache-Control: public, max-age=31536000, immutable\n",
        )
        .unwrap();

        let body_padding = "<p>Lorem ipsum dolor sit amet, consectetur adipiscing elit. Sed do eiusmod tempor incididunt.</p>\n".repeat(40);
        let mut headers = String::with_capacity(page_count * 180);
        for i in 0..page_count {
            let dir = out.join(format!("docs/p{i:04}"));
            fs::create_dir_all(&dir).unwrap();
            let html = format!(
                "<!doctype html><html><head><meta charset=\"utf-8\"><title>Page {i}</title><link rel=\"stylesheet\" href=\"/static/fonts.0123456789abcdef.css\"></head><body><h1>Page {i}</h1>{body_padding}</body></html>"
            );
            fs::write(dir.join("index.html"), html).unwrap();
            headers.push_str(&format!("/docs/p{i:04}/\n  content-security-policy: {CSP}\n  x-content-type-options: nosniff\n"));
        }
        fs::write(out.join("_headers"), headers).unwrap();
        (out, public)
    }

    /// Reproducible release benchmark for `service_worker::apply` and `share_one_version` at 50, 100, and 500 pages
    /// (covering both under and over the 100-rule `_headers` folding threshold).
    /// Run: `cargo test --release -p hermet-build service_worker_scaling_bench -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn service_worker_scaling_bench() {
        for page_count in [50usize, 100, 500] {
            let (out, public) = synthetic_site("scale", page_count);
            let t0 = std::time::Instant::now();
            let applied = apply(
                &out,
                &public,
                &ServiceWorker::Scope("/docs/".to_string()),
                "",
            )
            .unwrap();
            let apply_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let Applied::Stores { version, pages, .. } = applied else {
                panic!("expected Stores")
            };
            assert_eq!(pages, page_count);

            let staged_headers = fs::read_to_string(out.join("_headers")).unwrap();
            let sw_js = fs::read_to_string(out.join("sw.js")).unwrap();
            let sample_html = fs::read_to_string(out.join("docs/p0000/index.html")).unwrap();

            let t1 = std::time::Instant::now();
            let shared =
                share_one_version(&out, &staged_headers).expect("share_one_version should succeed");
            let share_ms = t1.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(shared.pages, page_count);

            let sw_hash = &hex(&sha256(sw_js.as_bytes()))[..16];
            let hdr_hash = &hex(&sha256(staged_headers.as_bytes()))[..16];
            let html_hash = &hex(&sha256(sample_html.as_bytes()))[..16];
            let shared_hdr_hash = &hex(&sha256(shared.headers.as_bytes()))[..16];
            let shared_sw_hash = &hex(&sha256(shared.script.as_bytes()))[..16];

            println!(
                "pages={page_count:3} | apply={apply_ms:8.2} ms | share_one_version={share_ms:7.2} ms | ver={version} sw={sw_hash} hdr={hdr_hash} html={html_hash} shared_hdr={shared_hdr_hash} shared_sw={shared_sw_hash}"
            );
            let _ = fs::remove_dir_all(out.parent().unwrap());
        }
    }
}
