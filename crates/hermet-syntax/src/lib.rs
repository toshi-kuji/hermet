//! Hermet template parsing (plan chapter 10) and SHA-256 for CSP hashes.
//!
//! A template is an HTML file, and the only interpolation is `{field}`. Interpolation is allowed only in element text
//! and in quoted attribute values (plan 10.3). Writing it anywhere else is an error.

mod anchors;
pub mod base_path;
pub mod css;
pub mod fragments;
mod html;
pub mod js;
pub mod langs_record;
pub mod markdown_layout;
pub mod prerender;
mod trusted;
// The rules of a Client Island's <script> run where a site is built, and are not in a Worker
#[cfg(not(target_arch = "wasm32"))]
pub mod client;
pub use anchors::{collect_content_ids, rewrite_content_anchors};
pub use css::{layer_of, local_class_name, scope_file, site_css, Scoped};
pub use trusted::{check_trusted_html, fragment_name_ok, trusted_href_ok, validate_trusted_html};

fn direction_control(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// One value in a human-readable diagnostic. Keep ordinary text (including backslashes) as written, even when a
/// diagnostic is shown inside another. Escape C0, DEL, C1, line and paragraph separators and direction controls.
/// Use the original value for comparisons, files and machine-readable output.
#[doc(hidden)]
pub fn display_text(value: &str) -> std::borrow::Cow<'_, str> {
    use std::{borrow::Cow, fmt::Write};
    let escape =
        |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') || direction_control(c);
    let Some(first) = value.find(escape) else {
        return Cow::Borrowed(value);
    };
    let mut out = value[..first].to_string();
    for c in value[first..].chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if escape(c) => write!(out, "\\u{:04x}", c as u32).unwrap(),
            c => out.push(c),
        }
    }
    Cow::Owned(out)
}

/// A template split into parts that are output as is and parts where a value is interpolated.
#[derive(Debug, PartialEq, Eq)]
pub enum Part {
    /// Output as is
    Lit(String),
    /// Interpolated into element text (text escaping)
    Text(String),
    /// Interpolated into a quoted attribute value (attribute escaping)
    Attr(String),
    /// The value of an attribute that takes a URL. Only accepts the validated Url type
    Url(String),
    /// The URL of one candidate of a `srcset`. Only accepts the SrcsetUrl type, which is a Url that stands as one candidate
    SrcsetUrl(String),
    /// The whole value of a `srcset`, without a descriptor: a Srcset (every candidate with its width), or one SrcsetUrl
    Srcset(String),
    /// The start of a path of the site written as text in an attribute that takes a URL (`href="/about"`): where the
    /// site's base path goes. Nothing is written there for a site without one
    BasePath,
    /// `{hermet:head}`. Where the `<script>` decided at build time goes
    Head,
    /// `{hermet:lang}`: the language tag of the page being rendered, as the value of `lang` on `<html>`
    PageLang,
    /// `{hermet:dir}`: the direction of that language (`ltr`, `rtl`), as the value of `dir` on `<html>`
    PageDir,
    /// `{hermet:lang-field}`: a hidden field with the language of the page being rendered
    /// (`<input type="hidden" name="hermet-lang" value="ja">`), once in a `<form method="post">`. A form whose handler
    /// takes the language refuses a request without it (#302, part 6)
    LangField,
}

/// Where `{hermet:lang}` and `{hermet:dir}` may be written, for the messages that refuse them anywhere else.
const PAGE_LANGUAGE_PLACE: &str = "is written only as the whole value of an attribute of <html>: <html lang=\"{hermet:lang}\" dir=\"{hermet:dir}\">";

/// Where `{hermet:lang-field}` may be written, for the messages that refuse it anywhere else.
const LANG_FIELD_PLACE: &str = "is written once as the content of a <form method=\"post\"> of the same file, where an element can be: <form method=\"post\" action=\"/contact\">{hermet:lang-field} …</form>";

/// The name of the field `{hermet:lang-field}` writes, which a form whose handler takes the language reads.
pub const LANG_FIELD: &str = "hermet-lang";

/// Whether a placeholder's content is one of Hermet's own (`{hermet:…}`), which a template does not fill.
/// The message for one of Hermet's own values written where it may not be.
fn misplaced(inner: &str) -> String {
    match inner {
        "hermet:lang-field" => format!("{{hermet:lang-field}} {LANG_FIELD_PLACE}"),
        "hermet:head" => "{hermet:head} is written only in <head>, as element content".to_string(),
        _ => format!("{{{inner}}} {PAGE_LANGUAGE_PLACE}"),
    }
}

fn is_hermet_value(inner: &str) -> bool {
    matches!(
        inner,
        "hermet:head" | "hermet:lang" | "hermet:dir" | "hermet:lang-field"
    )
}

#[derive(Debug, PartialEq, Eq)]
pub struct SyntaxError {
    pub line: usize,
    pub msg: String,
}

/// Attributes that take a URL. The whole value must be one `{field}`, and its type must be Url.
/// `xlink:href` is the old SVG form (`<svg><a xlink:href>`) and is a navigation target like href (2026-11-21, added after review).
const URL_ATTRS: &[&str] = &[
    "href",
    "xlink:href",
    "src",
    "action",
    "formaction",
    "poster",
    "cite",
    "data",
    "ping",
];

/// Attributes that take a list of URLs (`url 2x, url 640w`). `srcset` of `<img>` and `<source>` takes a value for the URL of
/// each candidate ([`srcset_list`]); nothing else here takes a value.
const URL_LIST_ATTRS: &[&str] = &["srcset", "imagesrcset"];

fn err<T>(src: &str, at: usize, msg: &str) -> Result<T, SyntaxError> {
    let line = src[..at.min(src.len())].matches('\n').count() + 1;
    Err(SyntaxError {
        line,
        msg: msg.to_string(),
    })
}

fn flush(lit: &mut String, parts: &mut Vec<Part>) {
    if !lit.is_empty() {
        parts.push(Part::Lit(std::mem::take(lit)));
    }
}

/// When `at` is `{`, if it starts `{field}`, `{hermet:head}`, `{hermet:lang}` or `{hermet:dir}`, returns the content
/// and the position after the closing brace.
/// Where the base path goes in a value written as text of the attribute `attr` ([`base_path`]).
fn base_path_places(attr: &str, value: &str, refresh: bool) -> Vec<usize> {
    if !value.contains('/') {
        Vec::new()
    } else if attr == "ping" {
        base_path::places_in_words(value)
    } else if URL_LIST_ATTRS.contains(&attr) {
        base_path::places_in_srcset(value)
    } else if URL_ATTRS.contains(&attr) {
        base_path::place_in_url(value).into_iter().collect()
    } else if refresh && attr == "content" {
        base_path::place_in_refresh(value).into_iter().collect()
    } else {
        Vec::new()
    }
}

/// Adds a value written as text, which starts at `at` in the source, with a [`Part::BasePath`] at each of `places`.
fn push_with_base_path(
    value: &str,
    at: usize,
    places: Vec<usize>,
    lit: &mut String,
    parts: &mut Vec<Part>,
    offsets: &mut Vec<usize>,
) {
    let mut from = 0;
    for place in places {
        lit.push_str(&value[from..place]);
        flush(lit, parts);
        parts.push(Part::BasePath);
        offsets.push(at + place);
        from = place;
    }
    lit.push_str(&value[from..]);
}

fn placeholder(src: &str, at: usize) -> Option<(&str, usize)> {
    let rest = &src[at..];
    if !rest.starts_with('{') {
        return None;
    }
    let close = rest.find('}')?;
    let inner = &rest[1..close];
    let mut chars = inner.chars();
    let first = chars.next()?;
    let is_ident = (first.is_ascii_lowercase() || first == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    (is_ident || is_hermet_value(inner)).then_some((inner, at + close + 1))
}

fn has_placeholder(s: &str) -> bool {
    s.char_indices()
        .any(|(i, c)| c == '{' && placeholder(s, i).is_some())
}

/// Kinds of files of the site's `assets/` (or the deprecated `static/`) that can be served (2026-11-18. plan 11.2).
/// Only images and fonts, served without authentication. Nothing that could become a document running on the same origin, such as HTML or JS.
/// SVG is allowed as an image (2026-11-23). Opened directly, it can run script, so Hermet adds an SVG CSP rule to `_headers`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaticKind {
    Font,
    Image,
}

/// Decides the kind and Content-Type from the extension of a path relative to `assets/` (or `static/`). `None` if the kind is not allowed.
pub fn static_kind(rel: &str) -> Option<(StaticKind, &'static str)> {
    let ext = rel.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "woff2" => (StaticKind::Font, "font/woff2"),
        "woff" => (StaticKind::Font, "font/woff"),
        "png" => (StaticKind::Image, "image/png"),
        "jpg" | "jpeg" => (StaticKind::Image, "image/jpeg"),
        "webp" => (StaticKind::Image, "image/webp"),
        "avif" => (StaticKind::Image, "image/avif"),
        "gif" => (StaticKind::Image, "image/gif"),
        "ico" => (StaticKind::Image, "image/x-icon"),
        // SVG is a document that can run script when opened directly. When serving it, Hermet adds an SVG CSP in _headers
        // (prerender::svg_rule. Allowed since 2026-11-23)
        "svg" => (StaticKind::Image, "image/svg+xml"),
        _ => return None,
    })
}

/// Whether this is a valid path relative to `assets/` (or `static/`) (`fonts/serif-1.woff2`). Segments use only alphanumerics and `- _ .`, and do not start with `.`.
pub fn static_rel_ok(rel: &str) -> bool {
    !rel.is_empty()
        && rel.len() <= 200
        && rel.split('/').all(|seg| {
            !seg.is_empty()
                && !seg.starts_with('.')
                && seg
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        })
}

/// The serving path. The content hash is part of the name (`/static/fonts/serif-1.3fa9c1e20b7d4a55.woff2`), so the name changes when the content changes.
pub fn static_url(rel: &str, bytes: &[u8]) -> String {
    let (stem, ext) = rel.rsplit_once('.').unwrap_or((rel, ""));
    format!(
        "/static/{stem}.{}.{}",
        &hex(&sha256(bytes))[..16],
        ext.to_ascii_lowercase()
    )
}

/// Kinds of files served under their own name (the site's `public/`). Unlike `static/`, the URL is the path in the folder (`/favicon.ico`),
/// for files whose URL is decided outside the site: icons browsers ask for, the image of `og:image`, `robots.txt`, `/.well-known/security.txt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixedKind {
    Image,
    /// A web app manifest (`.webmanifest`)
    Manifest,
    /// Plain text (`.txt`)
    Text,
    /// XML (`.xml`: a sitemap, a feed). Opened directly, XML is a document that can run script, so it is served with [`prerender::xml_rule`]
    Xml,
}

/// Decides the kind from the extension of a path relative to `public/`. `None` if the kind is not allowed: HTML, JS, CSS, JSON and
/// files without an extension (`_headers`, `_redirects`) are not. The extension is lowercase (`_headers` rule URLs are case-sensitive).
pub fn fixed_kind(rel: &str) -> Option<FixedKind> {
    Some(match rel.rsplit_once('.')?.1 {
        "png" | "jpg" | "jpeg" | "webp" | "avif" | "gif" | "ico" | "svg" => FixedKind::Image,
        "webmanifest" => FixedKind::Manifest,
        "txt" => FixedKind::Text,
        "xml" => FixedKind::Xml,
        _ => return None,
    })
}

/// Whether this is a valid path relative to `public/`. The same names as [`static_rel_ok`], and the first folder may also be `.well-known`.
/// A path under a folder Hermet uses (`assets`, `static`, `__hermet`) is not valid, and neither is one that starts with `_worker.js`
/// (a file or a folder: the upload of public files stops on any such path, as Wrangler does, so the build stops first).
pub fn fixed_rel_ok(rel: &str) -> bool {
    let (first, rest) = rel.split_once('/').unwrap_or(("", rel));
    !["assets", "static", "__hermet"].contains(&first)
        && !rel.starts_with("_worker.js")
        && if first == ".well-known" {
            static_rel_ok(rest)
        } else {
            static_rel_ok(rel)
        }
}

/// Whether the characters are allowed in an asset name (the name part of `/assets/<name>.<hash>.js`, made from the Client Island file name).
/// Lowercase letters, digits, `-`, and `_` only. Both the build (when it makes the name) and the Gate (when it serves old assets from KV) check with this function.
pub fn asset_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
}

/// Returns the Server Island placeholders (`data-island` attributes) in the rendered HTML, in order of appearance.
///
/// It reads the HTML after rendering, so it picks up placeholders written anywhere: templates, components, or the shared layout.
/// It only looks at attributes inside start tags. It ignores text outside tags (body text and interpolated values; text escaping does
/// not change `"`, so a value may contain ` data-island="x"`), comments, and the content of `<style>` and `<script>`
/// (fixed 2026-11-18. Before that it searched the string, returned 500 on body text, and missed single quotes and uppercase attributes).
/// Attribute names are case-insensitive, and values may be double-quoted, single-quoted, or unquoted (it picks up everything a browser's
/// `[data-island="…"]` matches).
pub fn data_islands(html: &str) -> Vec<&str> {
    // Do not count inside <template> (the browser's querySelector does not search there, so no fragment arrives)
    let masked = mask_html(html, false, true);
    let b = masked.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < b.len() {
        // Look at bytes (i may be in the middle of a character). A < is always at a character boundary, so the string can be sliced from there
        if b[i..].starts_with(b"<!--") {
            i = masked[i + 4..]
                .find("-->")
                .map_or(b.len(), |e| i + 4 + e + 3);
            continue;
        }
        if b[i] != b'<' || !b.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic()) {
            i += 1;
            continue;
        }
        // Skip the tag name
        i += 1;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' && b[i] != b'/' {
            i += 1;
        }
        // Read the attributes
        loop {
            while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
                i += 1;
            }
            if i >= b.len() || b[i] == b'>' {
                i += 1;
                break;
            }
            let name_start = i;
            // A leading = is part of the attribute name (HTML tokenization; same as html::start_tag)
            i += 1;
            while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'>' | b'/')
            {
                i += 1;
            }
            let name = &masked[name_start..i];
            let mut j = i;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= b.len() || b[j] != b'=' {
                continue;
            }
            j += 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            let (value_start, value_end, next) = if j < b.len() && (b[j] == b'"' || b[j] == b'\'') {
                let q = b[j];
                let end = masked[j + 1..]
                    .find(q as char)
                    .map_or(b.len(), |e| j + 1 + e);
                (j + 1, end, (end + 1).min(b.len()))
            } else {
                let mut e = j;
                while e < b.len() && !b[e].is_ascii_whitespace() && b[e] != b'>' {
                    e += 1;
                }
                (j, e, e)
            };
            if name.eq_ignore_ascii_case("data-island") {
                found.push(&html[value_start..value_end]);
            }
            i = next;
        }
    }
    found
}

/// Whether the string rendered for `{hermet:head}` (the `hermet-patch` `<script>`, etc.) appears exactly once where the browser runs it (plan 8.1).
///
/// Finding the string is not enough: inside an ordinary `<template>` or `<noscript>` the string is there but the script does not run,
/// and the Island fragments are not moved in. So check that it appears exactly once between `<head>` and `</head>`, with no unclosed
/// `<template>` or `<noscript>` before it.
pub fn check_head_placement(html: &str, head: &str) -> Result<(), String> {
    if head.is_empty() {
        return Ok(());
    }
    let positions: Vec<usize> = html.match_indices(head).map(|(i, _)| i).collect();
    let at = match positions.as_slice() {
        [] => return Err("{hermet:head} is missing. Write {hermet:head} inside <head>".into()),
        [one] => *one,
        _ => {
            return Err(format!(
                "{{hermet:head}} appears {} times. Write it exactly once inside <head>",
                positions.len()
            ))
        }
    };
    // Do not count </head> etc. inside attribute values as tags
    let lower = mask_html(html, true, false).to_ascii_lowercase();
    let start_tag = |name: &str, from: usize| find_tag(&lower, &format!("<{name}"), from);
    // End tags too must have the name end there (do not count </header> as </head>. 2026-11-18, fixed after review feedback)
    let end_tag = |name: &str, from: usize| find_tag(&lower, &format!("</{name}"), from);
    let Some(head_open) = start_tag("head", 0) else {
        return Err("<head> is missing. Write {hermet:head} inside <head>".into());
    };
    // </head> must not be omitted. If it is, the browser closes <head> where <body> etc. appears, so reading it as
    // "no </head> means <head> runs to the end" would mistake things inside <body> for things in <head> (2026-11-18, fixed after review feedback)
    let Some(head_close) = end_tag("head", head_open) else {
        return Err("</head> is missing. Close <head> with </head> before <body>".into());
    };
    if start_tag("body", head_open).is_some_and(|body| body < head_close) {
        return Err("<body> appears inside <head>. Close <head> with </head> before <body>".into());
    }
    if !(head_open < at && at < head_close) {
        return Err("{hermet:head} is outside <head>. Write it inside <head>".into());
    }
    // Whether there is an unclosed <template> or <noscript> between the start of <head> and {hermet:head}
    for name in ["template", "noscript"] {
        let opens = {
            let mut n = 0;
            let mut i = 0;
            while let Some(p) = start_tag(name, head_open + i).filter(|p| *p < at) {
                n += 1;
                i = p - head_open + 1;
            }
            n
        };
        let closes = {
            let mut n = 0;
            let mut i = head_open;
            while let Some(p) = end_tag(name, i).filter(|p| *p < at) {
                n += 1;
                i = p + 1;
            }
            n
        };
        if opens > closes {
            return Err(format!("{{hermet:head}} is inside <{name}>. Scripts do not run there, so write it directly under <head>"));
        }
    }
    Ok(())
}

/// Whether a template is a whole HTML document: `<head>…</head>` and then `<body>`, in that order. `hermet::template!` asks
/// this of every template, and only a whole document becomes a `DocumentTemplate`, the kind of view a page may return as
/// it is. A fragment (a page body meant for the site's layout) is not one.
///
/// Read with the same rules as the checks on rendered HTML: comments, the inside of `<style>`, `<script>` and `<template>`,
/// and attribute values are not counted, and the name must end there (`<header>` is not `<head>`). It is its own function
/// and not [`check_head_placement`], which passes anything when the site has no JS or CSS (the head string is empty): a site
/// with neither must still tell a document from a fragment.
pub fn is_document(html: &str) -> bool {
    let lower = mask_html(html, true, true).to_ascii_lowercase();
    let Some(head_open) = find_tag(&lower, "<head", 0) else {
        return false;
    };
    let Some(head_close) = find_tag(&lower, "</head", head_open) else {
        return false;
    };
    find_tag(&lower, "<body", head_close).is_some()
}

/// Result of [`postprocess_rendered_html_with_styles`]: the post-processed HTML and a lowercase hex bitset
/// of [`PageStyle`] entries retained in `{hermet:head}` (empty when none are retained).
pub struct PostprocessedHtml<'a> {
    pub html: std::borrow::Cow<'a, str>,
    pub styles_mask: String,
}

/// Single-pass HTML post-processing for rendered pages (SSR cache misses, 422 form responses, and static prerendering).
///
/// Replaces chaining [`check_rendered_html`], [`drop_unused_scripts`], and [`insert_canonical`] with one forward byte scan
/// (no full-document lowercasing or masking allocations) and at most one full-document output allocation.
///
/// - Cuts everything at and after the last `</body>` outside comments, `<script>`/`<style>` bodies, and attribute values.
/// - Checks `data-island` placeholders outside `<template>` against `registered`.
/// - Checks `{hermet:head}` (`head`) appears once inside `<head>…</head>`, before `<body>`, and outside unclosed `<template>`/`<noscript>`.
/// - Drops unused [`ElementScript`] tags and [`PageStyle`] links from `{hermet:head}` based on start tags across both normal markup and `<template>` bodies.
/// - When `canonical` is `Some(url)`, checks `<head>…</head>` exists outside `<template>` without an existing `<link rel="canonical">`
///   and inserts `<link rel="canonical" href="…">` right before `</head>`.
/// - Returns `Cow::Borrowed` of the cut slice directly when no edits apply.
pub fn postprocess_rendered_html<'a>(
    html: &'a str,
    registered: &[&str],
    head: &str,
    scripts: &[ElementScript],
    styles: &[PageStyle],
    canonical: Option<&str>,
) -> Result<std::borrow::Cow<'a, str>, String> {
    postprocess_rendered_html_with_lazy(html, registered, head, scripts, styles, None, canonical)
        .map(|out| out.html)
}

/// Like [`postprocess_rendered_html`], and also returns the lowercase hex bitset of [`PageStyle`] entries
/// actually retained in `{hermet:head}` (empty when none are retained) so the Gate can deduplicate
/// streamed Server Island stylesheets without a second scan of `<head>`.
pub fn postprocess_rendered_html_with_styles<'a>(
    html: &'a str,
    registered: &[&str],
    head: &str,
    scripts: &[ElementScript],
    styles: &[PageStyle],
    canonical: Option<&str>,
) -> Result<PostprocessedHtml<'a>, String> {
    postprocess_rendered_html_with_lazy(html, registered, head, scripts, styles, None, canonical)
}

/// Like [`postprocess_rendered_html_with_styles`], and also prunes unused [`LazyHead`] tags (the inline
/// lazy-island loader and, when `prunable_import_map_tag` is `Some`, `<script type="importmap">`) from
/// `{hermet:head}` when the page has no lazy custom elements, no `data-island` placeholders, and no
/// retained `<script type="module">` tags before `</body>`.
pub fn postprocess_rendered_html_with_lazy<'a>(
    html: &'a str,
    registered: &[&str],
    head: &str,
    scripts: &[ElementScript],
    styles: &[PageStyle],
    lazy_head: Option<LazyHead<'_>>,
    canonical: Option<&str>,
) -> Result<PostprocessedHtml<'a>, String> {
    use std::borrow::Cow;

    let b = html.as_bytes();
    let n = b.len();

    let mut last_body_close: Option<usize> = None;
    let mut template_depth = 0usize;

    // For check_head_placement (matches mask_html(html, true, false))
    let mut head_open_any: Option<usize> = None;
    let mut head_close_any: Option<usize> = None;
    let mut first_body_in_head_any: Option<usize> = None;
    let mut template_opens_in_head: Vec<usize> = Vec::new();
    let mut template_closes_in_head: Vec<usize> = Vec::new();
    let mut noscript_opens_in_head: Vec<usize> = Vec::new();
    let mut noscript_closes_in_head: Vec<usize> = Vec::new();

    // For insert_canonical (matches mask_html(html, true, true) + prerender::scan)
    let mut canon_head_open: Option<usize> = None;
    let mut canon_head_close: Option<usize> = None;
    let mut has_canonical_link = false;
    let mut head_raw_text_end = 0usize;

    // For check_islands (matches data_islands: mask_html(html, false, true))
    let mut islands: Vec<(usize, &'a str)> = Vec::new();

    // For drop_unused_scripts (matches start tags outside comments, attributes, and <script>/<style> bodies)
    let track_scripts = !head.is_empty() && !scripts.is_empty();
    let mut first_used_pos: Vec<usize> = if track_scripts {
        vec![usize::MAX; scripts.len()]
    } else {
        Vec::new()
    };
    let mut remaining_scripts = if track_scripts { scripts.len() } else { 0 };

    // Collect scoped style uses with the same scanner as used_class_tokens, including classes in templates.
    let track_styles = !head.is_empty() && !styles.is_empty();
    let mut style_first_used_pos: Vec<usize> = if track_styles {
        vec![usize::MAX; styles.len()]
    } else {
        Vec::new()
    };
    let mut remaining_styles = if track_styles { styles.len() } else { 0 };

    // Track whether any lazy custom element start tag, data-island placeholder, or <script type="module"> appears in the page.
    let track_lazy = !head.is_empty() && lazy_head.is_some();
    let mut lazy_first_used_pos = usize::MAX;
    let mut data_island_first_pos = usize::MAX;
    let mut module_script_positions: Vec<usize> = Vec::new();

    let mut cur_tag_start = 0usize;
    let mut want_data_island = false;
    let mut want_script_type = false;
    let mut want_canonical_link = false;
    let mut seen_rel = false;

    scan_html_inner(html, true, |ev| {
        match ev {
            HtmlEvent::EndTag {
                pos,
                name,
                ended: true,
            } => {
                if name.eq_ignore_ascii_case("body") {
                    last_body_close = Some(pos);
                } else if name.eq_ignore_ascii_case("head") {
                    if head_open_any.is_some() && head_close_any.is_none() {
                        head_close_any = Some(pos);
                    }
                    if template_depth == 0
                        && canon_head_open.is_some()
                        && canon_head_close.is_none()
                    {
                        canon_head_close = Some(pos);
                    }
                } else if name.eq_ignore_ascii_case("template") {
                    if head_open_any.is_some() && head_close_any.is_none() {
                        template_closes_in_head.push(pos);
                    }
                    template_depth = template_depth.saturating_sub(1);
                } else if name.eq_ignore_ascii_case("noscript")
                    && head_open_any.is_some()
                    && head_close_any.is_none()
                {
                    noscript_closes_in_head.push(pos);
                }
            }
            HtmlEvent::StartTag { pos, name, ended } => {
                if ended {
                    if name.eq_ignore_ascii_case("head") {
                        if head_open_any.is_none() {
                            head_open_any = Some(pos);
                        }
                        if template_depth == 0 && canon_head_open.is_none() {
                            canon_head_open = Some(pos);
                        }
                    } else if name.eq_ignore_ascii_case("body") {
                        if head_open_any.is_some()
                            && head_close_any.is_none()
                            && first_body_in_head_any.is_none()
                        {
                            first_body_in_head_any = Some(pos);
                        }
                    } else if name.eq_ignore_ascii_case("template") {
                        if head_open_any.is_some() && head_close_any.is_none() {
                            template_opens_in_head.push(pos);
                        }
                    } else if name.eq_ignore_ascii_case("noscript")
                        && head_open_any.is_some()
                        && head_close_any.is_none()
                    {
                        noscript_opens_in_head.push(pos);
                    }

                    if remaining_scripts > 0 {
                        for (idx, script) in scripts.iter().enumerate() {
                            if first_used_pos[idx] == usize::MAX
                                && script
                                    .elements
                                    .iter()
                                    .any(|el| name.eq_ignore_ascii_case(el))
                            {
                                first_used_pos[idx] = pos;
                                remaining_scripts -= 1;
                                if remaining_scripts == 0 {
                                    break;
                                }
                            }
                        }
                    }
                    if track_lazy && lazy_first_used_pos == usize::MAX {
                        if let Some(lazy) = lazy_head {
                            if lazy.elements.iter().any(|el| name.eq_ignore_ascii_case(el)) {
                                lazy_first_used_pos = pos;
                            }
                        }
                    }
                }
                cur_tag_start = pos;
                want_data_island = template_depth == 0;
                want_script_type = track_lazy
                    && ended
                    && template_depth == 0
                    && name.eq_ignore_ascii_case("script");
                want_canonical_link = canonical.is_some()
                    && !has_canonical_link
                    && template_depth == 0
                    && canon_head_open.is_some()
                    && canon_head_close.is_none()
                    && pos >= head_raw_text_end
                    && name.eq_ignore_ascii_case("link");
                seen_rel = false;
            }
            HtmlEvent::Attr { name, value } => match value {
                None => {
                    if want_data_island
                        && data_island_first_pos == usize::MAX
                        && name.eq_ignore_ascii_case("data-island")
                    {
                        data_island_first_pos = cur_tag_start;
                    }
                    if want_canonical_link && !seen_rel && name.eq_ignore_ascii_case("rel") {
                        seen_rel = true;
                    }
                }
                Some(val) => {
                    if remaining_styles > 0 && name.eq_ignore_ascii_case("class") {
                        for token in html[val.clone()].split_ascii_whitespace() {
                            for (idx, style) in styles.iter().enumerate() {
                                if style_first_used_pos[idx] == usize::MAX
                                    && style.classes.contains(&token)
                                {
                                    style_first_used_pos[idx] = cur_tag_start;
                                    remaining_styles -= 1;
                                }
                            }
                            if remaining_styles == 0 {
                                break;
                            }
                        }
                    }
                    if want_data_island && name.eq_ignore_ascii_case("data-island") {
                        if data_island_first_pos == usize::MAX {
                            data_island_first_pos = cur_tag_start;
                        }
                        islands.push((cur_tag_start, &html[val.clone()]));
                    }
                    if want_script_type
                        && name.eq_ignore_ascii_case("type")
                        && html[val.clone()].trim().eq_ignore_ascii_case("module")
                    {
                        module_script_positions.push(cur_tag_start);
                        want_script_type = false;
                    }
                    if want_canonical_link && !seen_rel && name.eq_ignore_ascii_case("rel") {
                        seen_rel = true;
                        if rel_has_token(&html[val], "canonical") {
                            has_canonical_link = true;
                        }
                    }
                }
            },
            HtmlEvent::StartTagEnd { pos, name, end } => {
                if name.eq_ignore_ascii_case("template") {
                    template_depth += 1;
                } else if canonical.is_some()
                    && !has_canonical_link
                    && template_depth == 0
                    && canon_head_open.is_some()
                    && canon_head_close.is_none()
                    && pos >= head_raw_text_end
                {
                    if let Some(raw_name) = head_raw_text_name(name) {
                        let raw_end = find_end_tag_ci_or_eof(b, raw_name, end).unwrap_or(n);
                        head_raw_text_end = head_raw_text_end.max(raw_end);
                    }
                }
            }
            HtmlEvent::Comment { .. }
            | HtmlEvent::RawText { .. }
            | HtmlEvent::EndTag { ended: false, .. } => {}
        }
        std::ops::ControlFlow::Continue(())
    });

    let cut_end = last_body_close.unwrap_or(n);
    let cut_html = &html[..cut_end];

    // 1. Check Server Island placeholders against registrations (discarding any at or after cut_end)
    let found_islands: Vec<&str> = islands
        .into_iter()
        .filter(|(pos, _)| *pos < cut_end)
        .map(|(_, v)| v)
        .collect();
    check_found_islands(&found_islands, registered)
        .map_err(|p| format!("Server Island placeholders and registrations do not match: {p}"))?;

    // 2. Check {hermet:head} placement (when head is non-empty)
    let head_pos = if head.is_empty() {
        None
    } else {
        let mut matches = cut_html.match_indices(head);
        let at = match (matches.next(), matches.next()) {
            (None, _) => {
                return Err("the Hermet head ({hermet:head}: JS and CSS) is not where it can take effect: {hermet:head} is missing. Write {hermet:head} inside <head>".into());
            }
            (Some((at, _)), None) => at,
            (Some(_), Some(_)) => {
                let count = 2 + matches.count();
                return Err(format!(
                    "the Hermet head ({{hermet:head}}: JS and CSS) is not where it can take effect: {{hermet:head}} appears {count} times. Write it exactly once inside <head>"
                ));
            }
        };
        let Some(head_open) = head_open_any.filter(|&p| p < cut_end) else {
            return Err("the Hermet head ({hermet:head}: JS and CSS) is not where it can take effect: <head> is missing. Write {hermet:head} inside <head>".into());
        };
        let Some(head_close) = head_close_any.filter(|&p| p < cut_end) else {
            return Err("the Hermet head ({hermet:head}: JS and CSS) is not where it can take effect: </head> is missing. Close <head> with </head> before <body>".into());
        };
        if first_body_in_head_any.is_some_and(|body| body < head_close) {
            return Err("the Hermet head ({hermet:head}: JS and CSS) is not where it can take effect: <body> appears inside <head>. Close <head> with </head> before <body>".into());
        }
        if !(head_open < at && at < head_close) {
            return Err("the Hermet head ({hermet:head}: JS and CSS) is not where it can take effect: {hermet:head} is outside <head>. Write it inside <head>".into());
        }
        let tmpl_opens = template_opens_in_head
            .iter()
            .filter(|&&p| p >= head_open && p < at)
            .count();
        let tmpl_closes = template_closes_in_head
            .iter()
            .filter(|&&p| p >= head_open && p < at)
            .count();
        if tmpl_opens > tmpl_closes {
            return Err("the Hermet head ({hermet:head}: JS and CSS) is not where it can take effect: {hermet:head} is inside <template>. Scripts do not run there, so write it directly under <head>".into());
        }
        let ns_opens = noscript_opens_in_head
            .iter()
            .filter(|&&p| p >= head_open && p < at)
            .count();
        let ns_closes = noscript_closes_in_head
            .iter()
            .filter(|&&p| p >= head_open && p < at)
            .count();
        if ns_opens > ns_closes {
            return Err("the Hermet head ({hermet:head}: JS and CSS) is not where it can take effect: {hermet:head} is inside <noscript>. Scripts do not run there, so write it directly under <head>".into());
        }
        Some(at)
    };

    // 3. Validate canonical placement (when canonical URL is present)
    let canon_insert = match canonical {
        Some(url) => {
            let head_pair = canon_head_open
                .filter(|&p| p < cut_end)
                .and_then(|_| canon_head_close.filter(|&p| p < cut_end));
            let Some(close) = head_pair else {
                return Err(
                    "the page has no <head>…</head> to write <link rel=\"canonical\"> in".into(),
                );
            };
            if has_canonical_link {
                return Err("the page already has <link rel=\"canonical\"> in its <head>, and the site declares its public origin, so Hermet writes one too. Take it out of the template; to name another URL for this page, use Page::canonical".into());
            }
            Some((close, url))
        }
        None => None,
    };

    // 4. Prune unused ElementScript, PageStyle, and LazyHead tags from {hermet:head} and record retained PageStyle links
    let mut pruned_head: Option<String> = None;
    let mut retained_style_bytes: Vec<u8> = Vec::new();
    if head_pos.is_some() && (track_scripts || track_styles || track_lazy) {
        if track_scripts {
            for (idx, script) in scripts.iter().enumerate() {
                if first_used_pos[idx] >= cut_end {
                    let current = pruned_head.get_or_insert_with(|| head.to_string());
                    let tag = script.head_tag();
                    if let Some(pos) = current.find(&tag) {
                        current.replace_range(pos..pos + tag.len(), "");
                    }
                }
            }
        }
        if track_styles {
            for (idx, style) in styles.iter().enumerate() {
                let tag = style.head_tag();
                if style_first_used_pos[idx] >= cut_end {
                    let current = pruned_head.get_or_insert_with(|| head.to_string());
                    if let Some(pos) = current.find(tag) {
                        current.replace_range(pos..pos + tag.len(), "");
                    }
                } else if !tag.is_empty() && head.contains(tag) {
                    if retained_style_bytes.is_empty() {
                        retained_style_bytes.resize(styles.len().div_ceil(8), 0u8);
                    }
                    retained_style_bytes[idx / 8] |= 1 << (idx % 8);
                }
            }
        }
        if let Some(lazy) = lazy_head.filter(|_| track_lazy) {
            let head_at = head_pos.unwrap();
            let head_end = head_at + head.len();
            let has_retained_module_script = module_script_positions
                .iter()
                .any(|&pos| pos < cut_end && !(head_at <= pos && pos < head_end))
                || has_module_script(pruned_head.as_deref().unwrap_or(head));
            let lazy_used = lazy_first_used_pos < cut_end
                || data_island_first_pos < cut_end
                || has_retained_module_script;
            if !lazy_used {
                if !lazy.loader_tag.is_empty() {
                    let current = pruned_head.get_or_insert_with(|| head.to_string());
                    if let Some(pos) = current.find(lazy.loader_tag) {
                        current.replace_range(pos..pos + lazy.loader_tag.len(), "");
                    }
                }
                if let Some(map_tag) = lazy.prunable_import_map_tag.filter(|t| !t.is_empty()) {
                    let current = pruned_head.get_or_insert_with(|| head.to_string());
                    if let Some(pos) = current.find(map_tag) {
                        current.replace_range(pos..pos + map_tag.len(), "");
                    }
                }
            }
        }
        if pruned_head.as_deref() == Some(head) {
            pruned_head = None;
        }
    }
    let styles_mask = if retained_style_bytes.is_empty() {
        String::new()
    } else {
        hex(&retained_style_bytes)
    };

    // 5. Single-pass output assembly (or return the cut slice directly when no edits apply)
    let html = match (head_pos.zip(pruned_head), canon_insert) {
        (None, None) => Cow::Borrowed(cut_html),
        (Some((at, page_head)), None) => {
            let mut out = String::with_capacity(cut_html.len() - head.len() + page_head.len());
            out.push_str(&cut_html[..at]);
            out.push_str(&page_head);
            out.push_str(&cut_html[at + head.len()..]);
            Cow::Owned(out)
        }
        (None, Some((close, url))) => {
            let mut out = String::with_capacity(cut_html.len() + url.len() + 40);
            out.push_str(&cut_html[..close]);
            out.push_str("<link rel=\"canonical\" href=\"");
            escape_xml(url, "&#39;", &mut out);
            out.push_str("\">");
            out.push_str(&cut_html[close..]);
            Cow::Owned(out)
        }
        (Some((at, page_head)), Some((close, url))) => {
            let mut out = String::with_capacity(
                cut_html.len() - head.len() + page_head.len() + url.len() + 40,
            );
            if at + head.len() <= close {
                out.push_str(&cut_html[..at]);
                out.push_str(&page_head);
                out.push_str(&cut_html[at + head.len()..close]);
                out.push_str("<link rel=\"canonical\" href=\"");
                escape_xml(url, "&#39;", &mut out);
                out.push_str("\">");
                out.push_str(&cut_html[close..]);
                Cow::Owned(out)
            } else {
                // Fallback if head somehow spanned across canon_head_close
                out.push_str(&cut_html[..at]);
                out.push_str(&page_head);
                out.push_str(&cut_html[at + head.len()..]);
                Cow::Owned(insert_canonical(&out, url)?)
            }
        }
    };
    Ok(PostprocessedHtml { html, styles_mask })
}

/// Finds the first `</{lower_name}` (ASCII case-insensitive) at or after `from` where the name ends (`name_ends`).
fn find_end_tag_ci(b: &[u8], lower_name: &[u8], mut i: usize) -> Option<usize> {
    let pat_len = 2 + lower_name.len();
    while i + pat_len <= b.len() {
        let rel = b[i..].iter().position(|&c| c == b'<')?;
        let pos = i + rel;
        if pos + pat_len > b.len() {
            return None;
        }
        if b[pos + 1] == b'/'
            && b[pos + 2..pos + pat_len].eq_ignore_ascii_case(lower_name)
            && name_ends(b.get(pos + pat_len))
        {
            return Some(pos);
        }
        i = pos + 1;
    }
    None
}

/// Same as [`find_end_tag_ci`], also matching at EOF (matching `prerender::scan`'s `RAW_TEXT` close check).
fn find_end_tag_ci_or_eof(b: &[u8], lower_name: &[u8], mut i: usize) -> Option<usize> {
    let pat_len = 2 + lower_name.len();
    while i + pat_len <= b.len() {
        let rel = b[i..].iter().position(|&c| c == b'<')?;
        let pos = i + rel;
        if pos + pat_len > b.len() {
            return None;
        }
        if b[pos + 1] == b'/'
            && b[pos + 2..pos + pat_len].eq_ignore_ascii_case(lower_name)
            && b.get(pos + pat_len).is_none_or(|c| name_ends(Some(c)))
        {
            return Some(pos);
        }
        i = pos + 1;
    }
    None
}

/// Non-script/style `RAW_TEXT` elements from `prerender::scan` whose content is not read as `<link>` tags inside `<head>`.
fn head_raw_text_name(tag_name: &str) -> Option<&'static [u8]> {
    if tag_name.eq_ignore_ascii_case("title") {
        Some(b"title")
    } else if tag_name.eq_ignore_ascii_case("textarea") {
        Some(b"textarea")
    } else if tag_name.eq_ignore_ascii_case("xmp") {
        Some(b"xmp")
    } else if tag_name.eq_ignore_ascii_case("iframe") {
        Some(b"iframe")
    } else if tag_name.eq_ignore_ascii_case("noembed") {
        Some(b"noembed")
    } else if tag_name.eq_ignore_ascii_case("noframes") {
        Some(b"noframes")
    } else {
        None
    }
}

/// Whether a `<link>` `rel` attribute value contains the whitespace-separated `token` (ASCII case-insensitive, decoding character references only when `&` appears).
fn rel_has_token(raw: &str, token: &str) -> bool {
    if !raw.contains('&') {
        raw.split_ascii_whitespace()
            .any(|t| t.eq_ignore_ascii_case(token))
    } else {
        prerender::decode_refs(raw)
            .split_ascii_whitespace()
            .any(|t| t.eq_ignore_ascii_case(token))
    }
}

/// Which existing `<link>` inside `<head>` [`scan_head`] should check for.
#[derive(Clone, Copy)]
enum HeadLinkCheck {
    Canonical,
    AlternateHreflang,
}

/// Result of scanning `<head>…</head>` in a single forward pass.
struct HeadScan {
    /// Byte offset of the first top-level `</head` closing tag after `<head`.
    close: usize,
    /// Whether the requested `<link>` already exists inside `<head>…</head>`.
    has_link: bool,
}

/// Scans `html` in a single zero-copy forward pass via [`scan_html`], stopping immediately at the first top-level
/// `</head>` after `<head>`.
///
/// Tracks `template_depth` and skips comments, attribute values, `<script>`/`<style>` bodies, `<template>` subtrees,
/// and non-script/style raw-text elements (via [`head_raw_text_name`] and [`find_end_tag_ci_or_eof`]).
/// Enforces first-attribute-wins semantics for duplicate `rel` attributes on `<link>`.
fn scan_head(html: &str, check: HeadLinkCheck) -> Option<HeadScan> {
    let b = html.as_bytes();
    let n = b.len();
    let mut template_depth = 0usize;
    let mut head_open = false;
    let mut head_close: Option<usize> = None;
    let mut head_raw_text_end = 0usize;
    let mut has_link = false;
    let mut inspect_link = false;
    let mut seen_rel = false;
    let mut link_has_rel = false;
    let mut link_has_hreflang = false;

    scan_html_inner(html, true, |ev| {
        match ev {
            HtmlEvent::EndTag {
                pos,
                name,
                ended: true,
            } => {
                if name.eq_ignore_ascii_case("head") {
                    if template_depth == 0 && head_open {
                        head_close = Some(pos);
                        return std::ops::ControlFlow::Break(());
                    }
                } else if name.eq_ignore_ascii_case("template") {
                    template_depth = template_depth.saturating_sub(1);
                }
            }
            HtmlEvent::StartTag { pos, name, ended } => {
                if ended && template_depth == 0 && !head_open && name.eq_ignore_ascii_case("head") {
                    head_open = true;
                }
                inspect_link = !has_link
                    && template_depth == 0
                    && head_open
                    && pos >= head_raw_text_end
                    && name.eq_ignore_ascii_case("link");
                seen_rel = false;
                link_has_rel = false;
                link_has_hreflang = false;
            }
            HtmlEvent::Attr { name, value } => {
                if inspect_link {
                    if !seen_rel && name.eq_ignore_ascii_case("rel") {
                        seen_rel = true;
                        if let Some(val) = value {
                            let token = match check {
                                HeadLinkCheck::Canonical => "canonical",
                                HeadLinkCheck::AlternateHreflang => "alternate",
                            };
                            if rel_has_token(&html[val], token) {
                                link_has_rel = true;
                            }
                        }
                    } else if matches!(check, HeadLinkCheck::AlternateHreflang)
                        && name.eq_ignore_ascii_case("hreflang")
                    {
                        link_has_hreflang = true;
                    }
                    let matched = match check {
                        HeadLinkCheck::Canonical => link_has_rel,
                        HeadLinkCheck::AlternateHreflang => link_has_rel && link_has_hreflang,
                    };
                    if matched {
                        has_link = true;
                        inspect_link = false;
                    }
                }
            }
            HtmlEvent::StartTagEnd { pos, name, end } => {
                if name.eq_ignore_ascii_case("template") {
                    template_depth += 1;
                } else if !has_link && template_depth == 0 && head_open && pos >= head_raw_text_end
                {
                    if let Some(raw_name) = head_raw_text_name(name) {
                        let raw_end = find_end_tag_ci_or_eof(b, raw_name, end).unwrap_or(n);
                        head_raw_text_end = head_raw_text_end.max(raw_end);
                    }
                }
            }
            HtmlEvent::Comment { .. }
            | HtmlEvent::RawText { .. }
            | HtmlEvent::EndTag { ended: false, .. } => {}
        }
        std::ops::ControlFlow::Continue(())
    });

    head_close.map(|close| HeadScan { close, has_link })
}

/// Checks the Shared Renderer runs before returning the rendered page (plan 8.1, 8.4). Returns what is actually sent (cut after the last `</body>`).
///
/// The Gate streams the end tags after the Island fragments (D1), so the checks run on the cut HTML (anything placed after `</body>`
/// is not sent, so it is not counted). In order: placeholders against registrations, then placement of `{hermet:head}`. If either fails, the Shared Renderer returns 500 without caching.
/// `head` is the string rendered for `{hermet:head}`. It is empty if the build produced no JS, and then placement is not checked.
pub fn check_rendered_html<'a>(
    html: &'a str,
    registered: &[&str],
    head: &str,
) -> Result<&'a str, String> {
    // Find the last </body>, including uppercase or with whitespace (</BODY>, </body >). Do not cut at text inside <style>, <script>, comments, or attribute values
    let html = match rfind_tag(&mask_html(html, true, false).to_ascii_lowercase(), "</body") {
        Some(at) => &html[..at],
        None => html,
    };
    check_islands(html, registered)
        .map_err(|p| format!("Server Island placeholders and registrations do not match: {p}"))?;
    check_head_placement(html, head).map_err(|p| {
        format!(
            "the Hermet head ({{hermet:head}}: JS and CSS) is not where it can take effect: {p}"
        )
    })?;
    Ok(html)
}

/// A Client Island's JS that is loaded only on the pages that have its element (`<script for="x-chart">`; Issue #53):
/// the custom elements it is for, and the file. The build lists them in `Generated`; the Shared Renderer and the Gate read a
/// page's HTML against the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ElementScript<'a> {
    /// Lowercase custom element names (`x-chart`)
    pub elements: &'a [&'a str],
    /// The URL the file is served at (`/assets/chart.<hash>.js`)
    pub src: &'a str,
    /// The base64 SHA-256 of the file (what follows `sha256-`)
    pub integrity: &'a str,
}

impl ElementScript<'_> {
    /// The `<script>` of this file in `{hermet:head}`: the same form as every Client Island's. The build writes the head
    /// with it and the Shared Renderer finds it there with it, so there is one place that says how it is written.
    pub fn head_tag(&self) -> String {
        module_script(self.src, self.integrity)
    }

    /// The `<script>` sent ahead of a Server Island's fragment that has one of the elements. `async`: a module script
    /// otherwise waits for the whole document, which ends only after the page's last Island.
    pub fn late_tag(&self) -> String {
        format!(
            "<script type=\"module\" async src=\"{}\" integrity=\"sha256-{}\"></script>",
            self.src, self.integrity
        )
    }
}

/// A Client Island's `<script>` in `{hermet:head}`: a module at a hashed URL, with the integrity the policy allows.
pub fn module_script(src: &str, integrity: &str) -> String {
    format!("<script type=\"module\" src=\"{src}\" integrity=\"sha256-{integrity}\"></script>")
}

/// Returns `true` if `html` contains an ended `<script type="module">` start tag outside `<template>` and comments.
fn has_module_script(html: &str) -> bool {
    let mut found = false;
    let mut template_depth = 0usize;
    let mut want_script_type = false;
    scan_html(html, |ev| {
        match ev {
            HtmlEvent::StartTag { name, ended, .. } => {
                want_script_type =
                    ended && template_depth == 0 && name.eq_ignore_ascii_case("script");
            }
            HtmlEvent::Attr {
                name,
                value: Some(val),
            } => {
                if want_script_type
                    && name.eq_ignore_ascii_case("type")
                    && html[val].trim().eq_ignore_ascii_case("module")
                {
                    found = true;
                    return std::ops::ControlFlow::Break(());
                }
            }
            HtmlEvent::StartTagEnd { name, .. } => {
                if name.eq_ignore_ascii_case("template") {
                    template_depth += 1;
                }
            }
            HtmlEvent::EndTag {
                name, ended: true, ..
            } => {
                if name.eq_ignore_ascii_case("template") {
                    template_depth = template_depth.saturating_sub(1);
                }
            }
            _ => {}
        }
        std::ops::ControlFlow::Continue(())
    });
    found
}

/// Site-wide lazy-island head metadata (`load="hover"`, `load="visible"`, `load="media …"`):
/// the custom element names that trigger lazy loading, the exact inline loader `<script>` tag,
/// and optionally the exact `<script type="importmap">…</script>` tag when it is safe to prune
/// (i.e. the site has no `src/modules/` entries).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LazyHead<'a> {
    /// Lowercase custom element names declared with `load="…"`.
    pub elements: &'a [&'a str],
    /// Exact inline loader `<script>…</script>` tag emitted into `{hermet:head}`.
    pub loader_tag: &'a str,
    /// Exact `<script type="importmap">…</script>` tag when the site has no `src/modules/` entries
    /// and the import map can therefore be omitted on pages without lazy elements, `data-island`,
    /// or a retained `<script type="module">`.
    /// `None` when the site has `src/modules/` (eager Client Islands may call `import("<name>")`).
    pub prunable_import_map_tag: Option<&'a str>,
}

/// Events emitted by [`scan_html`] during a single zero-copy forward pass over HTML.
enum HtmlEvent<'a> {
    /// Body of `<!-- ... -->`: byte range `body..end` (excluding `<!--` and `-->`).
    Comment { body: usize, end: usize },
    /// End tag `</name`: `pos` is `<`, `ended` is whether a delimiter (`name_ends`) followed.
    EndTag {
        pos: usize,
        name: &'a str,
        ended: bool,
    },
    /// Start tag `<name`: `pos` is `<`, `ended` is whether a delimiter (`name_ends`) followed.
    StartTag {
        pos: usize,
        name: &'a str,
        ended: bool,
    },
    /// Attribute on the current start tag. `value` is `Some(range)` when `=` was present.
    Attr {
        name: &'a str,
        value: Option<std::ops::Range<usize>>,
    },
    /// End of a non-`<script>`/non-`<style>` start tag (`end` is byte offset after `>`, or `html.len()`).
    StartTagEnd {
        pos: usize,
        name: &'a str,
        end: usize,
    },
    /// Body of `<script>` or `<style>` up to its matching end tag (or EOF).
    RawText { start: usize, end: usize },
}

/// Shared zero-copy HTML tag scanner backing [`mask_html`], [`postprocess_rendered_html`], and script-module pruning.
///
/// Walks `html` once in a forward pass, skipping HTML comments (`<!-- ... -->`), quoted and unquoted attribute values
/// (treating a leading `=` as part of the attribute name), and `<script>`/`<style>` bodies (via [`find_end_tag_ci`]).
/// Start tags inside `<template>` are visited normally; callers that ignore `<template>` track nesting depth via
/// `StartTagEnd` and `EndTag`.
fn scan_html<'a>(html: &'a str, on_event: impl FnMut(HtmlEvent<'a>) -> std::ops::ControlFlow<()>) {
    scan_html_inner(html, false, on_event);
}

fn scan_html_inner<'a>(
    html: &'a str,
    skip_head_text: bool,
    mut on_event: impl FnMut(HtmlEvent<'a>) -> std::ops::ControlFlow<()>,
) {
    let b = html.as_bytes();
    let n = b.len();
    let ws = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c');
    let mut i = 0;
    while i < n {
        let Some(rel) = html[i..].find('<') else {
            break;
        };
        i += rel;
        if b[i..].starts_with(b"<!--") {
            let body = i + 4;
            let end = html[body..].find("-->").map_or(n, |e| body + e);
            if on_event(HtmlEvent::Comment { body, end }).is_break() {
                return;
            }
            i = (end + 3).min(n);
            continue;
        }
        if b[i..].starts_with(b"</") {
            let name_start = i + 2;
            let mut j = name_start;
            while j < n && !ws(b[j]) && b[j] != b'>' && b[j] != b'/' {
                j += 1;
            }
            if on_event(HtmlEvent::EndTag {
                pos: i,
                name: &html[name_start..j],
                ended: j < n,
            })
            .is_break()
            {
                return;
            }
            i += 2;
            continue;
        }
        if !b.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic()) {
            i += 1;
            continue;
        }
        let tag_start = i;
        let name_start = i + 1;
        let mut j = name_start;
        while j < n && !ws(b[j]) && b[j] != b'>' && b[j] != b'/' {
            j += 1;
        }
        let tag_name = &html[name_start..j];
        if on_event(HtmlEvent::StartTag {
            pos: tag_start,
            name: tag_name,
            ended: j < n,
        })
        .is_break()
        {
            return;
        }
        loop {
            while j < n && (ws(b[j]) || b[j] == b'/') {
                j += 1;
            }
            if j >= n {
                break;
            }
            if b[j] == b'>' {
                j += 1;
                break;
            }
            let attr_start = j;
            // A leading '=' is part of the attribute name.
            j += 1;
            while j < n && !ws(b[j]) && !matches!(b[j], b'=' | b'>' | b'/') {
                j += 1;
            }
            let attr_name = &html[attr_start..j];
            let mut k = j;
            while k < n && ws(b[k]) {
                k += 1;
            }
            if k >= n || b[k] != b'=' {
                if on_event(HtmlEvent::Attr {
                    name: attr_name,
                    value: None,
                })
                .is_break()
                {
                    return;
                }
                continue;
            }
            k += 1;
            while k < n && ws(b[k]) {
                k += 1;
            }
            let (val_range, next_j) = if k < n && (b[k] == b'"' || b[k] == b'\'') {
                let q = b[k] as char;
                let end = html[k + 1..].find(q).map_or(n, |e| k + 1 + e);
                (k + 1..end, (end + 1).min(n))
            } else {
                let mut e = k;
                while e < n && !ws(b[e]) && b[e] != b'>' {
                    e += 1;
                }
                (k..e, e)
            };
            if on_event(HtmlEvent::Attr {
                name: attr_name,
                value: Some(val_range),
            })
            .is_break()
            {
                return;
            }
            j = next_j;
        }
        if tag_name.eq_ignore_ascii_case("script") {
            let end = find_end_tag_ci(b, b"script", j).unwrap_or(n);
            if on_event(HtmlEvent::RawText { start: j, end }).is_break() {
                return;
            }
            i = end.max(j);
            continue;
        }
        if tag_name.eq_ignore_ascii_case("style") {
            let end = find_end_tag_ci(b, b"style", j).unwrap_or(n);
            if on_event(HtmlEvent::RawText { start: j, end }).is_break() {
                return;
            }
            i = end.max(j);
            continue;
        }
        // A literal </head> or <template> in a title is text. Skip it before dispatching
        // structural events. Leave unclosed elements to scan_head's existing EOF handling.
        if skip_head_text {
            if let Some(end) =
                head_raw_text_name(tag_name).and_then(|name| find_end_tag_ci_or_eof(b, name, j))
            {
                i = end;
                continue;
            }
        }
        if on_event(HtmlEvent::StartTagEnd {
            pos: tag_start,
            name: tag_name,
            end: j,
        })
        .is_break()
        {
            return;
        }
        i = j.max(i + 1);
    }
}

/// Fast O(1) prefilter rejecting HTML start tags (like `<p>`, `<div>`, `<span>`) that cannot match any target
/// element name, avoiding per-script linear scans on every tag in the document.
struct TagPrefilter {
    min_len: usize,
    max_len: usize,
    first_alpha_mask: u32,
    all_have_hyphen: bool,
}

impl TagPrefilter {
    fn new() -> Self {
        Self {
            min_len: usize::MAX,
            max_len: 0,
            first_alpha_mask: 0,
            all_have_hyphen: true,
        }
    }

    fn insert(&mut self, name: &str) {
        let bytes = name.as_bytes();
        if bytes.is_empty() {
            return;
        }
        self.min_len = self.min_len.min(bytes.len());
        self.max_len = self.max_len.max(bytes.len());
        let first = bytes[0].to_ascii_lowercase();
        if first.is_ascii_lowercase() {
            self.first_alpha_mask |= 1u32 << (first - b'a');
        }
        if !bytes.contains(&b'-') {
            self.all_have_hyphen = false;
        }
    }

    #[inline]
    fn may_match(&self, tag_name: &str) -> bool {
        let bytes = tag_name.as_bytes();
        let len = bytes.len();
        len >= self.min_len
            && len <= self.max_len
            && (self.first_alpha_mask & (1u32 << (bytes[0].to_ascii_lowercase() - b'a'))) != 0
            && (!self.all_have_hyphen || bytes.contains(&b'-'))
    }
}

/// Marks which `ElementScript` entries appear as real start tags in `html` (via [`scan_html`]), returning the matched
/// slice and count. Unlike substring search on masked HTML, `<x-name` inside another tag's attributes (e.g.
/// `<div <x-chart>>` or after a missing `>`) is not treated as a start tag.
fn with_used_element_scripts<R>(
    html: &str,
    scripts: &[ElementScript],
    f: impl FnOnce(&[bool], usize) -> R,
) -> R {
    let mut inline = [false; 64];
    let mut heap = Vec::new();
    let used: &mut [bool] = if scripts.len() <= inline.len() {
        &mut inline[..scripts.len()]
    } else {
        heap.resize(scripts.len(), false);
        &mut heap
    };
    let mut prefilter = TagPrefilter::new();
    let mut remaining = 0usize;
    for script in scripts {
        if !script.elements.is_empty() {
            remaining += 1;
            for el in script.elements {
                prefilter.insert(el);
            }
        }
    }
    let total = remaining;
    if remaining > 0 {
        scan_html(html, |ev| {
            let HtmlEvent::StartTag {
                name, ended: true, ..
            } = ev
            else {
                return std::ops::ControlFlow::Continue(());
            };
            if !prefilter.may_match(name) {
                return std::ops::ControlFlow::Continue(());
            }
            for (idx, script) in scripts.iter().enumerate() {
                if !used[idx]
                    && script
                        .elements
                        .iter()
                        .any(|el| name.eq_ignore_ascii_case(el))
                {
                    used[idx] = true;
                    remaining -= 1;
                    if remaining == 0 {
                        return std::ops::ControlFlow::Break(());
                    }
                }
            }
            std::ops::ControlFlow::Continue(())
        });
    }
    f(used, total - remaining)
}

/// Takes out of a page's `<head>` the scripts of [`ElementScript`]s whose elements the page does not have.
///
/// `html` passed [`check_rendered_html`] with `head`, the string rendered for `{hermet:head}`: it is there exactly once.
/// Only that part of the page is changed. With an empty `scripts` (a site that declares none) the page is returned as it is,
/// without being read.
pub fn drop_unused_scripts(html: &str, head: &str, scripts: &[ElementScript]) -> String {
    if scripts.is_empty() || head.is_empty() {
        return html.to_string();
    }
    let Some(at) = html.find(head) else {
        return html.to_string();
    };
    with_used_element_scripts(html, scripts, |used, _| {
        let mut page_head = head.to_string();
        for (idx, script) in scripts.iter().enumerate() {
            if !used[idx] {
                let tag = script.head_tag();
                if let Some(pos) = page_head.find(&tag) {
                    page_head.replace_range(pos..pos + tag.len(), "");
                }
            }
        }
        let mut out = String::with_capacity(html.len() - head.len() + page_head.len());
        out.push_str(&html[..at]);
        out.push_str(&page_head);
        out.push_str(&html[at + head.len()..]);
        out
    })
}

/// The environment variable static generation gives the render program: the file to write the site's [`ElementScript`]s
/// to ([`page_scripts_list`]). With it set, the render program leaves every script in the pages it writes, and static
/// generation takes out the unused ones after the `assemble` step ([`drop_listed_scripts`]): an element that step puts
/// into a page counts (Issue #75). Without it (a render program run by hand), the render program takes them out itself.
pub const PAGE_SCRIPTS_ENV: &str = "HERMET_PRERENDER_SCRIPTS";

/// The [`ElementScript`]s as text, one a line: the URL, the integrity and the element names, separated by tabs (the
/// names by spaces). Read back by [`ScriptsList`] and [`drop_listed_scripts`].
pub fn page_scripts_list(scripts: &[ElementScript]) -> String {
    page_scripts_list_with_lazy(scripts, None)
}

/// Like [`page_scripts_list`], and when `lazy_head` is `Some`, appends a `lazy` line with the space-separated lazy
/// element names, the escaped inline loader tag, and the escaped prunable import map tag (empty when the import map
/// must be retained). Read back by [`ScriptsList`] and [`drop_listed_scripts`].
pub fn page_scripts_list_with_lazy(
    scripts: &[ElementScript],
    lazy_head: Option<LazyHead<'_>>,
) -> String {
    let mut out: String = scripts
        .iter()
        .map(|s| format!("{}\t{}\t{}\n", s.src, s.integrity, s.elements.join(" ")))
        .collect();
    if let Some(lazy) = lazy_head {
        let escaped_loader = escape_list_field(lazy.loader_tag);
        let escaped_map = lazy
            .prunable_import_map_tag
            .map(escape_list_field)
            .unwrap_or_default();
        out.push_str(&format!(
            "{LAZY_LINE}\t{}\t{escaped_loader}\t{escaped_map}\n",
            lazy.elements.join(" ")
        ));
    }
    out
}

/// The first field of a line of the scripts list that is for one page alone ([`page_scripts_lines`]). The lines for
/// every page start with the URL of a file (`/assets/…`), so the two cannot be taken for one another; a `hermet` from
/// before these lines reads one as a file that no page has, and leaves it.
const PAGE_LINE: &str = "page";

/// The first field of the optional site-wide lazy-island line in [`page_scripts_list`].
const LAZY_LINE: &str = "lazy";

/// The lines of the scripts list for the [`ElementScript`]s that one page has beside the site's: the JS of a folder of
/// Markdown's `layout.html` with `for` (Issue #350). One a line: the word `page`, the page's file (relative to the
/// output folder, as `prerender::output_file` names it), the URL, the integrity and the element names, separated by
/// tabs. Read back by [`ScriptsList`].
///
/// The lines are for a page and not for a file, because two folders with the same JS share the file and each says for
/// itself when its pages load it. With `for="x-menu"` in one folder and no `for` in the other, the pages of the first
/// have a line and lose the `<script>` without the element; the pages of the second have no line and keep it.
pub fn page_scripts_lines(file: &str, scripts: &[ElementScript]) -> String {
    scripts
        .iter()
        .map(|s| {
            format!(
                "{PAGE_LINE}\t{file}\t{}\t{}\t{}\n",
                s.src,
                s.integrity,
                s.elements.join(" ")
            )
        })
        .collect()
}

/// Pre-parsed entry from a scripts list: its exact `<script>` tag and space-separated custom element names.
struct ListedScript {
    tag: String,
    elements: String,
}

fn parse_listed_script(line: &str) -> Option<ListedScript> {
    let mut fields = line.split('\t');
    let (Some(src), Some(integrity), Some(elements)) =
        (fields.next(), fields.next(), fields.next())
    else {
        return None;
    };
    Some(ListedScript {
        tag: module_script(src, integrity),
        elements: elements.to_string(),
    })
}

/// Pre-parsed lazy-head entry from a scripts list.
struct ListedLazyHead {
    elements: String,
    loader_tag: String,
    prunable_import_map_tag: Option<String>,
}

fn parse_listed_lazy_head(rest: &str) -> Option<ListedLazyHead> {
    let mut fields = rest.split('\t');
    let (Some(elements), Some(escaped_loader), Some(escaped_map)) =
        (fields.next(), fields.next(), fields.next())
    else {
        return None;
    };
    let loader_tag = unescape_list_field(escaped_loader);
    let prunable_import_map_tag =
        (!escaped_map.is_empty()).then(|| unescape_list_field(escaped_map));
    if loader_tag.is_empty() && prunable_import_map_tag.is_none() {
        return None;
    }
    Some(ListedLazyHead {
        elements: elements.to_string(),
        loader_tag,
        prunable_import_map_tag,
    })
}

struct ScriptCandidate<'a> {
    tag: std::borrow::Cow<'a, str>,
    first_pos: usize,
    elements: &'a str,
    used: bool,
}

struct LazyCandidate<'a> {
    elements: &'a str,
    loader: Option<(&'a str, usize)>,
    import_map: Option<(&'a str, usize)>,
    used: bool,
}

/// Scans `html` once via [`scan_html`] for real start tags matching `candidates` (and, when `lazy` is `Some`,
/// for lazy element start tags or `data-island` attributes outside `<template>`), then removes all unused candidate
/// tags in a single allocation with non-overlapping sorted byte ranges. Returns `None` when nothing is removed.
fn drop_script_candidates(
    html: &str,
    candidates: &mut [ScriptCandidate<'_>],
    mut lazy: Option<LazyCandidate<'_>>,
) -> Option<String> {
    if candidates.is_empty() && lazy.is_none() {
        return None;
    }
    let mut prefilter = TagPrefilter::new();
    let mut remaining = 0usize;
    for candidate in candidates.iter() {
        let mut any = false;
        for name in candidate
            .elements
            .split(' ')
            .filter(|name| !name.is_empty())
        {
            prefilter.insert(name);
            any = true;
        }
        if any {
            remaining += 1;
        }
    }
    if let Some(l) = &lazy {
        for name in l.elements.split(' ').filter(|name| !name.is_empty()) {
            prefilter.insert(name);
        }
    }
    if remaining > 0 || lazy.as_ref().is_some_and(|l| !l.used) {
        let mut template_depth = 0usize;
        let mut cur_script_start: Option<usize> = None;
        scan_html(html, |ev| {
            match ev {
                HtmlEvent::StartTag { pos, name, ended } => {
                    cur_script_start = if ended
                        && template_depth == 0
                        && lazy.as_ref().is_some_and(|l| !l.used)
                        && name.eq_ignore_ascii_case("script")
                    {
                        Some(pos)
                    } else {
                        None
                    };
                    if ended && prefilter.may_match(name) {
                        if remaining > 0 {
                            for candidate in candidates.iter_mut() {
                                if !candidate.used
                                    && candidate
                                        .elements
                                        .split(' ')
                                        .any(|el| !el.is_empty() && name.eq_ignore_ascii_case(el))
                                {
                                    candidate.used = true;
                                    remaining -= 1;
                                    if let Some(l) = lazy.as_mut() {
                                        l.used = true;
                                    }
                                }
                            }
                        }
                        if let Some(l) = lazy.as_mut().filter(|l| !l.used) {
                            if l.elements
                                .split(' ')
                                .any(|el| !el.is_empty() && name.eq_ignore_ascii_case(el))
                            {
                                l.used = true;
                            }
                        }
                        if remaining == 0 && lazy.as_ref().is_none_or(|l| l.used) {
                            return std::ops::ControlFlow::Break(());
                        }
                    }
                }
                HtmlEvent::StartTagEnd { name, .. } => {
                    cur_script_start = None;
                    if name.eq_ignore_ascii_case("template") {
                        template_depth += 1;
                    }
                }
                HtmlEvent::EndTag {
                    name, ended: true, ..
                } => {
                    if name.eq_ignore_ascii_case("template") {
                        template_depth = template_depth.saturating_sub(1);
                    }
                }
                HtmlEvent::Attr { name, value } => {
                    if template_depth == 0 && name.eq_ignore_ascii_case("data-island") {
                        if let Some(l) = lazy.as_mut().filter(|l| !l.used) {
                            l.used = true;
                            if remaining == 0 {
                                return std::ops::ControlFlow::Break(());
                            }
                        }
                    }
                    if let (Some(pos), Some(val)) = (cur_script_start, value) {
                        if name.eq_ignore_ascii_case("type")
                            && html[val].trim().eq_ignore_ascii_case("module")
                        {
                            cur_script_start = None;
                            if !candidates
                                .iter()
                                .any(|c| html[pos..].starts_with(c.tag.as_ref()))
                            {
                                if let Some(l) = lazy.as_mut().filter(|l| !l.used) {
                                    l.used = true;
                                    if remaining == 0 {
                                        return std::ops::ControlFlow::Break(());
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
            std::ops::ControlFlow::Continue(())
        });
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let push_tag = |ranges: &mut Vec<(usize, usize)>, tag: &str, first_pos: usize| {
        let len = tag.len();
        let mut search_from = first_pos;
        loop {
            let pos = if search_from == first_pos {
                first_pos
            } else {
                let Some(rel) = html[search_from..].find(tag) else {
                    break;
                };
                search_from + rel
            };
            let end = pos + len;
            if let Some(&(_, overlap_end)) = ranges.iter().find(|&&(s, e)| pos < e && s < end) {
                search_from = overlap_end;
                continue;
            }
            ranges.push((pos, end));
            break;
        }
    };
    for candidate in candidates.iter().filter(|c| !c.used) {
        push_tag(&mut ranges, candidate.tag.as_ref(), candidate.first_pos);
    }
    if let Some(l) = lazy.as_ref().filter(|l| !l.used) {
        if let Some((tag, pos)) = l.loader {
            push_tag(&mut ranges, tag, pos);
        }
        if let Some((tag, pos)) = l.import_map {
            push_tag(&mut ranges, tag, pos);
        }
    }
    if ranges.is_empty() {
        return None;
    }
    ranges.sort_unstable_by_key(|&(start, _)| start);
    let removed: usize = ranges.iter().map(|&(start, end)| end - start).sum();
    let mut out = String::with_capacity(html.len() - removed);
    let mut cursor = 0;
    for (start, end) in ranges {
        out.push_str(&html[cursor..start]);
        cursor = end;
    }
    out.push_str(&html[cursor..]);
    Some(out)
}

fn lazy_candidate<'a>(html: &str, lazy: &'a ListedLazyHead) -> Option<LazyCandidate<'a>> {
    let loader = (!lazy.loader_tag.is_empty())
        .then(|| {
            html.find(&lazy.loader_tag)
                .map(|pos| (lazy.loader_tag.as_str(), pos))
        })
        .flatten();
    let import_map = lazy
        .prunable_import_map_tag
        .as_deref()
        .filter(|t| !t.is_empty())
        .and_then(|t| html.find(t).map(|pos| (t, pos)));
    if loader.is_none() && import_map.is_none() {
        return None;
    }
    Some(LazyCandidate {
        elements: &lazy.elements,
        loader,
        import_map,
        used: false,
    })
}

/// A scripts list read back: what [`page_scripts_list`] wrote for every page, and what [`page_scripts_lines`] wrote
/// for single pages.
pub struct ScriptsList {
    /// Pre-parsed entries for every page
    every: Vec<ListedScript>,
    /// Pre-parsed entries for one page, by its file
    pages: std::collections::HashMap<String, Vec<ListedScript>>,
    /// Pre-parsed site-wide lazy-head entry, if present
    lazy: Option<ListedLazyHead>,
}

impl ScriptsList {
    /// Reads `list`. A line for a page that does not have its five fields is skipped.
    pub fn read(list: &str) -> ScriptsList {
        let mut read = ScriptsList {
            every: Vec::new(),
            pages: std::collections::HashMap::new(),
            lazy: None,
        };
        for line in list.lines() {
            if let Some(rest) = line
                .strip_prefix(PAGE_LINE)
                .and_then(|rest| rest.strip_prefix('\t'))
            {
                let Some((file, script)) = rest.split_once('\t') else {
                    continue;
                };
                let Some(parsed) = parse_listed_script(script) else {
                    continue;
                };
                read.pages.entry(file.to_string()).or_default().push(parsed);
            } else if let Some(rest) = line
                .strip_prefix(LAZY_LINE)
                .and_then(|rest| rest.strip_prefix('\t'))
            {
                if let Some(parsed) = parse_listed_lazy_head(rest) {
                    read.lazy = Some(parsed);
                }
            } else if let Some(parsed) = parse_listed_script(line) {
                read.every.push(parsed);
            }
        }
        read
    }

    /// [`drop_listed_scripts`] for the finished page at `file` (relative to the output folder, with `/` between its
    /// parts): with the lines for every page, the optional lazy-head line, and the lines for this page. `None` when
    /// nothing is taken out. A page that is not at the file it was written to has no line of its own, and keeps the
    /// scripts of its folder.
    pub fn drop_unused(&self, file: &str, html: &str) -> Option<String> {
        let mut candidates: Vec<ScriptCandidate<'_>> = Vec::new();
        for entry in self
            .every
            .iter()
            .chain(self.pages.get(file).into_iter().flatten())
        {
            if let Some(first_pos) = html.find(&entry.tag) {
                candidates.push(ScriptCandidate {
                    tag: std::borrow::Cow::Borrowed(&entry.tag),
                    first_pos,
                    elements: &entry.elements,
                    used: false,
                });
            }
        }
        let lazy = self.lazy.as_ref().and_then(|l| lazy_candidate(html, l));
        drop_script_candidates(html, &mut candidates, lazy)
    }
}

/// [`drop_unused_scripts`] for a finished page and a list written by [`page_scripts_list`]: takes out the `<script>` of
/// each listed file whose elements the page does not have, and any unused site-wide lazy-head loader / prunable import
/// map. The tag is the one the build wrote into `{hermet:head}` ([`module_script`]), found by its text: it names a
/// hashed URL and the file's integrity. `None` when nothing is taken out. A line that does not have the three fields
/// is skipped. A line for one page alone ([`page_scripts_lines`]) is not read here: [`ScriptsList`] reads the two kinds.
pub fn drop_listed_scripts(html: &str, list: &str) -> Option<String> {
    let mut candidates: Vec<ScriptCandidate<'_>> = Vec::new();
    let mut lazy_owned: Option<ListedLazyHead> = None;
    for line in list.lines() {
        if line
            .strip_prefix(PAGE_LINE)
            .is_some_and(|rest| rest.starts_with('\t'))
        {
            continue;
        }
        if let Some(rest) = line
            .strip_prefix(LAZY_LINE)
            .and_then(|rest| rest.strip_prefix('\t'))
        {
            if let Some(parsed) = parse_listed_lazy_head(rest) {
                lazy_owned = Some(parsed);
            }
            continue;
        }
        let mut fields = line.split('\t');
        let (Some(src), Some(integrity), Some(elements)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let tag = module_script(src, integrity);
        if let Some(first_pos) = html.find(&tag) {
            candidates.push(ScriptCandidate {
                tag: std::borrow::Cow::Owned(tag),
                first_pos,
                elements,
                used: false,
            });
        }
    }
    let lazy = lazy_owned.as_ref().and_then(|l| lazy_candidate(html, l));
    drop_script_candidates(html, &mut candidates, lazy)
}

/// The scripts a Server Island's fragment needs: the [`ElementScript`]s whose elements are in `html`, as `<script>` tags to
/// send ahead of it. The page's `<head>` was written before the fragment existed, so it may not have them. A script the
/// page already has is loaded once all the same (a browser loads a module's URL once).
pub fn fragment_scripts(html: &str, scripts: &[ElementScript]) -> String {
    if scripts.is_empty() {
        return String::new();
    }
    with_used_element_scripts(html, scripts, |used, matched| {
        if matched == 0 {
            return String::new();
        }
        let mut out = String::new();
        for (idx, script) in scripts.iter().enumerate() {
            if used[idx] {
                out.push_str(&script.late_tag());
            }
        }
        out
    })
}

/// A scoped template stylesheet that is only needed on pages containing one of its renamed local classes.
/// Mirrors [`ElementScript`]: the Shared Renderer (or static generation after `assemble`) drops unused ones from
/// `{hermet:head}`, and the Gate prepends any needed by a streamed Server Island fragment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageStyle<'a> {
    /// Renamed local class tokens produced by [`css::local_class_name`].
    pub classes: &'a [&'a str],
    /// The exact HTML tag emitted into `{hermet:head}` (`<link rel="stylesheet" ...>` in external mode or `<style>...</style>` in inline mode).
    pub tag: &'a str,
}

impl PageStyle<'_> {
    /// The tag emitted into `{hermet:head}` (either `<link rel="stylesheet" ...>` or `<style>...</style>`).
    pub fn head_tag(&self) -> &str {
        self.tag
    }

    /// The tag prepended ahead of a Server Island fragment that uses one of this stylesheet's classes.
    pub fn late_tag(&self) -> &str {
        self.tag
    }

    /// Whether `classes` (collected from `class` attributes of some HTML) contains any of this stylesheet's local classes.
    fn used_in(&self, classes: &std::collections::HashSet<&str>) -> bool {
        self.classes.iter().any(|name| classes.contains(name))
    }
}

/// An external stylesheet `<link>` in `{hermet:head}`: a hashed URL with its SRI integrity.
pub fn stylesheet_link(href: &str, integrity: &str) -> String {
    format!("<link rel=\"stylesheet\" href=\"{href}\" integrity=\"sha256-{integrity}\">")
}

/// Collects all ASCII-whitespace-separated class tokens from `class` attributes in `html`.
/// Skips comments, `<script>` bodies, and `<style>` bodies (so inline `<style>` tags in `<head>` never match
/// their own selectors), while descending into `<template>` bodies (for Client Island templates and DSD).
fn used_class_tokens(html: &str) -> std::collections::HashSet<&str> {
    let mut tokens = std::collections::HashSet::new();
    scan_html(html, |event| {
        if let HtmlEvent::Attr {
            name,
            value: Some(value),
        } = event
        {
            if name.eq_ignore_ascii_case("class") {
                tokens.extend(html[value].split_ascii_whitespace());
            }
        }
        std::ops::ControlFlow::Continue(())
    });
    tokens
}

/// The environment variable static generation gives the render program: the file to write the site's [`PageStyle`]s
/// to ([`page_styles_list`]). With it set, the render program leaves every scoped stylesheet in the pages it writes,
/// and static generation drops the unused ones after the `assemble` step ([`drop_listed_styles`]), matching [`PAGE_SCRIPTS_ENV`].
pub const PAGE_STYLES_ENV: &str = "HERMET_PRERENDER_STYLES";

fn escape_list_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

fn unescape_list_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Serializes [`PageStyle`]s as text, one per line: space-separated renamed local classes, a tab, and the escaped tag.
/// Read back by [`StylesList`] and [`drop_listed_styles`].
pub fn page_styles_list(styles: &[PageStyle]) -> String {
    styles
        .iter()
        .map(|s| format!("{}\t{}\n", s.classes.join(" "), escape_list_field(s.tag)))
        .collect()
}

/// Pre-parsed entry from a styles list: its space-separated non-empty renamed local class names and unescaped HTML tag.
struct ListedStyle {
    classes: String,
    tag: String,
}

/// A styles list read back from [`page_styles_list`]. Pre-parses and unescapes each stylesheet entry once so
/// [`StylesList::drop_unused`] can prune many pages without re-parsing the list or copying HTML per dropped tag.
pub struct StylesList {
    styles: Vec<ListedStyle>,
}

impl StylesList {
    /// Reads `list` (written by [`page_styles_list`]). Malformed lines without a tab separator and entries with an
    /// empty tag are skipped; empty class names are filtered out.
    pub fn read(list: &str) -> StylesList {
        let mut styles = Vec::new();
        for line in list.lines() {
            let Some((raw_classes, escaped_tag)) = line.split_once('\t') else {
                continue;
            };
            let tag = unescape_list_field(escaped_tag);
            if tag.is_empty() {
                continue;
            }
            let mut classes = String::new();
            for name in raw_classes.split(' ').filter(|name| !name.is_empty()) {
                if !classes.is_empty() {
                    classes.push(' ');
                }
                classes.push_str(name);
            }
            styles.push(ListedStyle { classes, tag });
        }
        StylesList { styles }
    }

    /// Drops each listed scoped stylesheet tag whose renamed local classes do not appear in `html`, rebuilding the
    /// HTML in a single allocation using non-overlapping sorted byte ranges. Returns `None` when nothing is dropped
    /// (and avoids scanning `html` for class tokens when no listed tag is present).
    pub fn drop_unused(&self, html: &str) -> Option<String> {
        let mut used = None;
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        for entry in &self.styles {
            let Some(first_pos) = html.find(&entry.tag) else {
                continue;
            };
            let used = used.get_or_insert_with(|| used_class_tokens(html));
            if !entry.classes.is_empty() && entry.classes.split(' ').any(|name| used.contains(name))
            {
                continue;
            }
            let len = entry.tag.len();
            let mut search_from = first_pos;
            loop {
                let pos = if search_from == first_pos {
                    first_pos
                } else {
                    let Some(rel) = html[search_from..].find(&entry.tag) else {
                        break;
                    };
                    search_from + rel
                };
                let end = pos + len;
                if let Some(&(_, overlap_end)) = ranges.iter().find(|&&(s, e)| pos < e && s < end) {
                    search_from = overlap_end;
                    continue;
                }
                ranges.push((pos, end));
                break;
            }
        }
        if ranges.is_empty() {
            return None;
        }
        ranges.sort_unstable_by_key(|&(start, _)| start);
        let removed: usize = ranges.iter().map(|&(start, end)| end - start).sum();
        let mut out = String::with_capacity(html.len() - removed);
        let mut cursor = 0;
        for (start, end) in ranges {
            out.push_str(&html[cursor..start]);
            cursor = end;
        }
        out.push_str(&html[cursor..]);
        Some(out)
    }
}

/// For a finished page and a list written by [`page_styles_list`], drops each listed scoped
/// stylesheet tag whose renamed local classes do not appear in `html`. Returns `None` when nothing is dropped.
pub fn drop_listed_styles(html: &str, list: &str) -> Option<String> {
    StylesList::read(list).drop_unused(html)
}

/// The scoped stylesheets a Server Island's fragment needs: the [`PageStyle`]s whose renamed local classes appear
/// in `html`, emitted ahead of the fragment. Mirrors [`fragment_scripts`].
pub fn fragment_styles(html: &str, styles: &[PageStyle]) -> String {
    if styles.is_empty() {
        return String::new();
    }
    let used = used_class_tokens(html);
    styles
        .iter()
        .filter(|s| s.used_in(&used))
        .map(PageStyle::late_tag)
        .collect()
}

/// Decodes a hex bitset produced by [`postprocess_rendered_html_with_styles`] into a `Vec<bool>` of length `len`.
pub fn decode_styles_mask(mask: &str, len: usize) -> Vec<bool> {
    let mut out = vec![false; len];
    let b = mask.as_bytes();
    let hex_val = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    };
    for (byte_idx, pair) in b.chunks_exact(2).enumerate() {
        let (Some(hi), Some(lo)) = (hex_val(pair[0]), hex_val(pair[1])) else {
            continue;
        };
        let byte = (hi << 4) | lo;
        for bit in 0..8 {
            let idx = byte_idx * 8 + bit;
            if idx >= len {
                return out;
            }
            if (byte & (1 << bit)) != 0 {
                out[idx] = true;
            }
        }
    }
    out
}

/// Strips any leading [`PageStyle::late_tag`] tags from a Server Island patch that are already marked in `seen`,
/// and marks any newly kept stylesheet tags in `seen`. Returns `None` when nothing is stripped.
pub fn dedup_fragment_styles(
    patch: &str,
    styles: &[PageStyle],
    seen: &mut [bool],
) -> Option<String> {
    if styles.is_empty() || patch.is_empty() {
        return None;
    }
    let mut rest = patch;
    let mut start_idx = 0;
    let mut kept = String::new();
    let mut dropped = false;
    loop {
        let matched = styles[start_idx..]
            .iter()
            .enumerate()
            .find(|(_, s)| !s.late_tag().is_empty() && rest.starts_with(s.late_tag()));
        let Some((rel, style)) = matched else { break };
        let idx = start_idx + rel;
        let tag = style.late_tag();
        rest = &rest[tag.len()..];
        start_idx = idx + 1;
        if seen.get(idx).copied().unwrap_or(false) {
            dropped = true;
        } else {
            if let Some(slot) = seen.get_mut(idx) {
                *slot = true;
            }
            kept.push_str(tag);
        }
    }
    if dropped {
        kept.push_str(rest);
        Some(kept)
    } else {
        None
    }
}

/// Writes a page's canonical URL into its rendered HTML: `<link rel="canonical" href="…">` as the last thing in `<head>`.
/// `url` is the absolute URL (the site's public origin and the page's path, or the URL the page names).
///
/// Called on HTML that passed [`check_rendered_html`], with the same reading of the document (comments, the inside of
/// `<style>`, `<script>` and `<template>`, and attribute values are not tags). Refused, with the reason:
/// - a document without `<head>…</head>`: there is nowhere to write it;
/// - a `<head>` that already has a `<link rel="canonical">`: the page would name two, and a crawler may take either.
pub fn insert_canonical(html: &str, url: &str) -> Result<String, String> {
    // The inside of <template> is not part of the document: a </head> there does not end <head>, and a link there names nothing
    let Some(HeadScan { close, has_link }) = scan_head(html, HeadLinkCheck::Canonical) else {
        return Err("the page has no <head>…</head> to write <link rel=\"canonical\"> in".into());
    };
    if has_link {
        return Err("the page already has <link rel=\"canonical\"> in its <head>, and the site declares its public origin, so Hermet writes one too. Take it out of the template; to name another URL for this page, use Page::canonical".into());
    }
    let mut out = String::with_capacity(html.len() + url.len() + 40);
    out.push_str(&html[..close]);
    out.push_str("<link rel=\"canonical\" href=\"");
    escape_xml(url, "&#39;", &mut out);
    out.push_str("\">");
    out.push_str(&html[close..]);
    Ok(out)
}

/// Writes the languages a page is in into its rendered HTML: a `<link rel="alternate" hreflang="…" href="…">` for each
/// of `links` (the `hreflang` and the absolute URL), in their order, as the last things in `<head>`.
///
/// Called on HTML that passed [`check_rendered_html`], with the same reading of the document as [`insert_canonical`].
/// `Ok(None)` when the head already has a `<link rel="alternate">` with an `hreflang`: the site writes the page's
/// languages itself, and a second list beside it could say something else. `Err` for a document without `<head>…</head>`.
pub fn insert_alternates(html: &str, links: &[(&str, &str)]) -> Result<Option<String>, String> {
    let Some(HeadScan { close, has_link }) = scan_head(html, HeadLinkCheck::AlternateHreflang)
    else {
        return Err(
            "the page has no <head>…</head> to write <link rel=\"alternate\" hreflang> in".into(),
        );
    };
    if has_link {
        return Ok(None);
    }
    let mut out = String::with_capacity(
        html.len()
            + links
                .iter()
                .map(|(language, url)| language.len() + url.len() + 48)
                .sum::<usize>(),
    );
    out.push_str(&html[..close]);
    for (language, url) in links {
        out.push_str("<link rel=\"alternate\" hreflang=\"");
        escape_xml(language, "&#39;", &mut out);
        out.push_str("\" href=\"");
        escape_xml(url, "&#39;", &mut out);
        out.push_str("\">");
    }
    out.push_str(&html[close..]);
    Ok(Some(out))
}

/// Writes an inline script into a page's HTML: `<script>{script}</script>` as the last thing in `<head>`.
/// `Ok(None)` when the head already has it, as a script the browser runs.
///
/// The page may be one the site wrote itself (a generated page of a render package of its own), so it is read in a
/// single forward scan that ignores non-tag regions the way a browser does:
/// - comments (`<!-->`, `<!--->`, `<!-- … -->`), doctypes and processing instructions (`<!…>`, `<?…>`), and attribute values;
/// - the content of `<template>`, of `<noscript>` inside `<head>` (which a browser with scripting enabled reads as raw text),
///   and of the raw-text elements (`<script>`, `<style>`, `<textarea>`, `<title>`, `<xmp>`, `<iframe>`, `<noembed>`, `<noframes>`).
///
/// So a `</head>` written in a comment or in the title does not end the head, and the script's text in a comment, an
/// attribute value, a `<template>` or the title is not the script.
/// - "The head already has it": a `<script>` element of the head whose content is `script`, byte for byte, and that
///   the browser runs while it reads the head (no `src`, no `nomodule`, and no `type` or the type of JavaScript; a
///   module runs later, so it does not count).
/// - `Err`, with the reason, for a document without `<head>…</head>`: there is nowhere to write it.
pub fn insert_head_script(html: &str, script: &str) -> Result<Option<String>, String> {
    let b = html.as_bytes();
    let n = b.len();
    let ws = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c');

    let mut in_head = false;
    let mut template_depth = 0usize;
    let mut has_script = false;
    let mut close: Option<usize> = None;

    let mut i = 0;
    while i < n {
        let Some(rel) = html[i..].find('<') else {
            break;
        };
        i += rel;
        let rest = &b[i..];

        // Comment (<!--> and <!---> close immediately, matching HTML5 and prerender::scan)
        if rest.starts_with(b"<!--") {
            i = if rest.starts_with(b"<!-->") {
                i + 5
            } else if rest.starts_with(b"<!--->") {
                i + 6
            } else {
                html[i + 4..].find("-->").map_or(n, |e| i + 4 + e + 3)
            };
            continue;
        }
        // End tag: </name
        if rest.starts_with(b"</") {
            let after = &b[i + 2..];
            if in_head
                && template_depth == 0
                && after.len() >= 4
                && after[..4].eq_ignore_ascii_case(b"head")
                && name_ends(b.get(i + 6))
            {
                close = Some(i);
                break;
            }
            if after.len() >= 8
                && after[..8].eq_ignore_ascii_case(b"template")
                && name_ends(b.get(i + 10))
            {
                template_depth = template_depth.saturating_sub(1);
            }
            i = html[i + 2..].find('>').map_or(n, |e| i + 2 + e + 1);
            continue;
        }
        // Doctype or processing instruction: skip to >
        if rest.starts_with(b"<!") || rest.starts_with(b"<?") {
            i = html[i + 2..].find('>').map_or(n, |e| i + 2 + e + 1);
            continue;
        }
        if !b.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic()) {
            i += 1;
            continue;
        }

        // Start tag: <name ...>
        let name_start = i + 1;
        let mut j = name_start;
        while j < n && !ws(b[j]) && b[j] != b'>' && b[j] != b'/' {
            j += 1;
        }
        let tag_name = &html[name_start..j];
        let is_script = tag_name.eq_ignore_ascii_case("script");
        let inspect_script = is_script && in_head && template_depth == 0 && !has_script;

        let mut has_src = false;
        let mut has_nomodule = false;
        let mut script_type: Option<&str> = None;

        // Parse attributes, respecting quoted values so `>` or `</head>` inside attributes does not terminate the tag
        loop {
            while j < n && (ws(b[j]) || b[j] == b'/') {
                j += 1;
            }
            if j >= n {
                break;
            }
            if b[j] == b'>' {
                j += 1;
                break;
            }
            let attr_start = j;
            j += 1; // the first character of an attribute name may be '='
            while j < n && !ws(b[j]) && !matches!(b[j], b'/' | b'>' | b'=') {
                j += 1;
            }
            let attr_name = &html[attr_start..j];
            while j < n && ws(b[j]) {
                j += 1;
            }
            let raw_val = if j < n && b[j] == b'=' {
                j += 1;
                while j < n && ws(b[j]) {
                    j += 1;
                }
                if j < n && (b[j] == b'"' || b[j] == b'\'') {
                    let q = b[j] as char;
                    let vs = j + 1;
                    let ve = html[vs..].find(q).map_or(n, |e| vs + e);
                    j = (ve + 1).min(n);
                    &html[vs..ve]
                } else {
                    let vs = j;
                    while j < n && !ws(b[j]) && b[j] != b'>' {
                        j += 1;
                    }
                    &html[vs..j]
                }
            } else {
                ""
            };
            if inspect_script {
                if attr_name.eq_ignore_ascii_case("src") {
                    has_src = true;
                } else if attr_name.eq_ignore_ascii_case("nomodule") {
                    has_nomodule = true;
                } else if script_type.is_none() && attr_name.eq_ignore_ascii_case("type") {
                    script_type = Some(raw_val);
                }
            }
        }

        if let Some(raw_name) = raw_text_name(tag_name) {
            let body_start = j;
            let body_end = find_end_tag_ci_or_eof(b, raw_name, body_start).unwrap_or(n);
            if inspect_script
                && !has_src
                && !has_nomodule
                && script_type.is_none_or(is_classic_script_type)
                && &html[body_start..body_end] == script
            {
                has_script = true;
            }
            i = body_end;
            continue;
        }
        if tag_name.eq_ignore_ascii_case("template") {
            template_depth += 1;
        } else if in_head && template_depth == 0 && tag_name.eq_ignore_ascii_case("noscript") {
            // In <head> with scripting enabled, browsers read <noscript> as raw text until </noscript>
            i = find_end_tag_ci_or_eof(b, b"noscript", j).unwrap_or(n);
            continue;
        } else if !in_head && template_depth == 0 && tag_name.eq_ignore_ascii_case("head") {
            in_head = true;
        }
        i = j;
    }

    let Some(close) = close else {
        return Err("the page has no <head>…</head>".into());
    };
    if has_script {
        return Ok(None);
    }
    let mut out = String::with_capacity(html.len() + script.len() + 17);
    out.push_str(&html[..close]);
    out.push_str("<script>");
    out.push_str(script);
    out.push_str("</script>");
    out.push_str(&html[close..]);
    Ok(Some(out))
}

/// All 8 raw-text elements from `prerender::scan` (`RAW_TEXT`), whose content is not read as tags.
fn raw_text_name(tag_name: &str) -> Option<&'static [u8]> {
    if tag_name.eq_ignore_ascii_case("script") {
        Some(b"script")
    } else if tag_name.eq_ignore_ascii_case("style") {
        Some(b"style")
    } else {
        head_raw_text_name(tag_name)
    }
}

/// Whether a `<script type="…">` attribute value denotes a classic JavaScript script that runs while parsing `<head>`.
fn is_classic_script_type(raw: &str) -> bool {
    let check = |s: &str| {
        let t = s.trim();
        t.is_empty()
            || t.eq_ignore_ascii_case("text/javascript")
            || t.eq_ignore_ascii_case("application/javascript")
    };
    if raw.contains('&') {
        check(&prerender::decode_refs(raw))
    } else {
        check(raw)
    }
}

/// `s` with the five characters that end text or an attribute value written as references (`apos`: how `'` is written).
fn escape_xml(s: &str, apos: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str(apos),
            _ => out.push(c),
        }
    }
}

/// The exact UTF-8 byte length of what [`escape_xml`] writes for `s` and `apos`.
fn escaped_xml_len(s: &str, apos: &str) -> usize {
    // Only ASCII bytes are escaped; every byte of a multi-byte UTF-8 character is >= 0x80 and copied verbatim.
    s.bytes()
        .map(|b| match b {
            b'&' => "&amp;".len(),
            b'<' => "&lt;".len(),
            b'>' => "&gt;".len(),
            b'"' => "&quot;".len(),
            b'\'' => apos.len(),
            _ => 1,
        })
        .sum()
}

/// The most URLs one sitemap file may list (the sitemap protocol's limit). A sitemap index names at most as many files.
pub const SITEMAP_MAX_URLS: usize = 50_000;

/// The most bytes one sitemap file may have, uncompressed: 25 MiB, the most Cloudflare serves as one static file
/// (Workers Static Assets, on every plan). The sitemap protocol allows 50 MB; a larger file would be built, and then
/// refused when it is deployed. The same for an index.
pub const SITEMAP_MAX_BYTES: usize = 26_214_400;

/// The start of a sitemap file, up to its first `<url>`.
const SITEMAP_URLSET_START: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n";
/// The end of a sitemap file, after its last `<url>`.
const SITEMAP_URLSET_END: &str = "</urlset>\n";

/// A `sitemap.xml` listing `urls` (absolute URLs), in the order given, without `<lastmod>`.
pub fn sitemap_xml(urls: &[String]) -> String {
    sitemap_xml_dated(
        &urls
            .iter()
            .map(|url| (url.clone(), None))
            .collect::<Vec<_>>(),
    )
}

/// A `sitemap.xml` listing absolute URLs in the order given, each with the date its page last changed when the site
/// stated one (`<lastmod>`). Hermet never works a date out: the only date known at build time is the build's, the same
/// for every page, and a date that is not the page's is worse than none. The dates are written as given: check each
/// with [`sitemap_lastmod`] first.
pub fn sitemap_xml_dated(entries: &[(String, Option<String>)]) -> String {
    let mut out = String::from(SITEMAP_URLSET_START);
    for (url, modified) in entries {
        sitemap_url(url, modified.as_deref(), &mut out);
    }
    out.push_str(SITEMAP_URLSET_END);
    out
}

/// One `<url>` of a sitemap file, with its line end.
fn sitemap_url(url: &str, modified: Option<&str>, out: &mut String) {
    out.push_str("<url><loc>");
    escape_xml(url, "&apos;", out);
    out.push_str("</loc>");
    if let Some(date) = modified {
        out.push_str("<lastmod>");
        escape_xml(date, "&apos;", out);
        out.push_str("</lastmod>");
    }
    out.push_str("</url>\n");
}

/// The exact UTF-8 byte length of what [`sitemap_url`] writes.
fn sitemap_url_len(url: &str, modified: Option<&str>) -> usize {
    let mut len = "<url><loc>".len() + escaped_xml_len(url, "&apos;") + "</loc></url>\n".len();
    if let Some(date) = modified {
        len += "<lastmod>".len() + escaped_xml_len(date, "&apos;") + "</lastmod>".len();
    }
    len
}

/// The name of the `n`th file a sitemap index names, from 1: `sitemap-1.xml`, `sitemap-2.xml`, …
pub fn sitemap_part(n: usize) -> String {
    format!("sitemap-{n}.xml")
}

/// Whether `file` (a path relative to the output folder) has the name of a file a sitemap index names
/// ([`sitemap_part`]): `sitemap-` and a number from 1, written without a leading 0, then `.xml`.
pub fn is_sitemap_part(file: &str) -> bool {
    file.strip_prefix("sitemap-")
        .and_then(|rest| rest.strip_suffix(".xml"))
        .is_some_and(|n| {
            !n.is_empty() && !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit())
        })
}

/// A sitemap index (`<sitemapindex>`) naming the sitemap files at `urls` (absolute URLs), in the order given, without
/// `<lastmod>`.
pub fn sitemap_index_xml(urls: &[String]) -> String {
    let mut out = String::from(SITEMAP_INDEX_START);
    for url in urls {
        out.push_str("<sitemap><loc>");
        escape_xml(url, "&apos;", &mut out);
        out.push_str("</loc></sitemap>\n");
    }
    out.push_str("</sitemapindex>\n");
    out
}

/// The start of a sitemap index, up to its first `<sitemap>`.
pub const SITEMAP_INDEX_START: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<sitemapindex xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n";

/// The files of the sitemap for these absolute URLs (see [`sitemap_xml_dated`]), as (name in the output folder, XML),
/// for a site whose public origin is `origin` (`https://example.com`).
///
/// Within the limits of one sitemap file ([`SITEMAP_MAX_URLS`] URLs and [`SITEMAP_MAX_BYTES`] bytes), that is one
/// `sitemap.xml`, the same as [`sitemap_xml_dated`]. Above them, `sitemap.xml` is a sitemap index naming
/// `sitemap-1.xml`, `sitemap-2.xml`, …, and the URLs are split among those files in the order given: each file takes
/// as many as fit within both limits, as the file is written. `Err` when one URL alone makes a file larger than the
/// limit, or the index would be beyond the limits.
pub fn sitemap_files(
    origin: &str,
    entries: &[(String, Option<String>)],
) -> Result<Vec<(String, String)>, String> {
    sitemap_files_within(origin, entries, SITEMAP_MAX_URLS, SITEMAP_MAX_BYTES)
}

/// [`sitemap_files`] with the limits given, so a test can use small ones.
fn sitemap_files_within(
    origin: &str,
    entries: &[(String, Option<String>)],
    max_urls: usize,
    max_bytes: usize,
) -> Result<Vec<(String, String)>, String> {
    let wrapper = SITEMAP_URLSET_START.len() + SITEMAP_URLSET_END.len();
    let file_of = |part: &[(String, Option<String>)], bytes: usize| {
        let mut xml = String::with_capacity(bytes);
        xml.push_str(SITEMAP_URLSET_START);
        for (url, modified) in part {
            sitemap_url(url, modified.as_deref(), &mut xml);
        }
        xml.push_str(SITEMAP_URLSET_END);
        debug_assert_eq!(xml.len(), bytes);
        xml
    };
    // Partition by exact formatted byte lengths without allocating intermediate strings
    let mut parts: Vec<(std::ops::Range<usize>, usize)> = Vec::new();
    let (mut start, mut size) = (0, wrapper);
    for (i, (url, modified)) in entries.iter().enumerate() {
        let len = sitemap_url_len(url, modified.as_deref());
        if wrapper + len > max_bytes {
            return Err(format!("sitemap.xml: the URL {} alone makes a sitemap file of {} bytes, and one sitemap file may have at most {max_bytes}", url, wrapper + len));
        }
        if i - start == max_urls || size + len > max_bytes {
            parts.push((start..i, size));
            (start, size) = (i, wrapper);
        }
        size += len;
    }
    if parts.is_empty() && size <= max_bytes {
        return Ok(vec![("sitemap.xml".to_string(), file_of(entries, size))]);
    }
    parts.push((start..entries.len(), size));
    let names: Vec<String> = (1..=parts.len()).map(sitemap_part).collect();
    let index = sitemap_index_xml(
        &names
            .iter()
            .map(|name| format!("{origin}/{name}"))
            .collect::<Vec<_>>(),
    );
    if parts.len() > max_urls || index.len() > max_bytes {
        return Err(format!("sitemap.xml: the sitemap index would name {} sitemap files in {} bytes, and an index may name at most {max_urls} in {max_bytes} bytes", parts.len(), index.len()));
    }
    let mut files = Vec::with_capacity(parts.len() + 1);
    files.push(("sitemap.xml".to_string(), index));
    for (name, (part, bytes)) in names.into_iter().zip(parts) {
        let xml = file_of(&entries[part], bytes);
        debug_assert!(xml.len() <= max_bytes, "{name}: {} bytes", xml.len());
        files.push((name, xml));
    }
    Ok(files)
}

/// Whether `date` can be a sitemap's `<lastmod>`: a date (`2026-12-01`), or a date and time with its seconds and its
/// time zone (`2026-12-01T09:30:00+09:00`, `2026-12-01T00:30:00Z`; a fraction of the seconds may follow). `Err` says
/// what is wrong.
///
/// The sitemap schema types `<lastmod>` as `xsd:date` or `xsd:dateTime`, and the sitemap protocol asks for W3C
/// Datetime. What passes here is in both, so the value can be written as it is: the seconds are needed (`xsd:dateTime`
/// has no form without them), a time has its zone (W3C Datetime), an offset is at most 14:00, the year is not 0000, and
/// the date exists (no February 30).
pub fn sitemap_lastmod(date: &str) -> Result<(), String> {
    let wrong = |why: &str| {
        Err(format!("{date:?} is not a date for <lastmod>: {why}. Write a date (2026-12-01), or a date and time with its seconds and its time zone (2026-12-01T09:30:00+09:00, 2026-12-01T00:30:00Z)"))
    };
    let b = date.as_bytes();
    // Two ASCII digits at `at`, as a number
    let two = |at: usize| match (b.get(at), b.get(at + 1)) {
        (Some(h), Some(l)) if h.is_ascii_digit() && l.is_ascii_digit() => {
            Some(u32::from(h - b'0') * 10 + u32::from(l - b'0'))
        }
        _ => None,
    };
    if b.len() < 10 || !b[..4].iter().all(u8::is_ascii_digit) || b[4] != b'-' || b[7] != b'-' {
        return wrong("it does not start with a date as YYYY-MM-DD");
    }
    let year = b[..4]
        .iter()
        .fold(0u32, |n, d| n * 10 + u32::from(d - b'0'));
    if year == 0 {
        return wrong("there is no year 0000");
    }
    let (Some(month), Some(day)) = (two(5), two(8)) else {
        return wrong("it does not start with a date as YYYY-MM-DD");
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return wrong("the month is not 01 to 12"),
    };
    if day == 0 || day > days {
        return wrong("that month has no such day");
    }
    if b.len() == 10 {
        return Ok(());
    }
    // THH:MM:SS, then .fraction if written, then the zone
    if b[10] != b'T' || b.get(13) != Some(&b':') {
        return wrong("after the date comes T and a time as HH:MM:SS");
    }
    let (Some(hour), Some(minute)) = (two(11), two(14)) else {
        return wrong("after the date comes T and a time as HH:MM:SS");
    };
    if hour > 23 || minute > 59 {
        return wrong("the time is not between 00:00 and 23:59");
    }
    if b.get(16) != Some(&b':') {
        return wrong("the time has no seconds: write them, as 09:30:00");
    }
    match two(17) {
        Some(second) if second <= 59 => {}
        _ => return wrong("the seconds are not 00 to 59"),
    }
    let mut at = 19;
    if b.get(at) == Some(&b'.') {
        let digits = b[at + 1..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count();
        if digits == 0 {
            return wrong("no digit follows the point after the seconds");
        }
        at += 1 + digits;
    }
    match &b[at..] {
        b"Z" => Ok(()),
        [b'+' | b'-', _, _, b':', _, _] => match (two(at + 1), two(at + 4)) {
            // An offset is at most 14:00 (xsd:dateTime)
            (Some(h), Some(m)) if m <= 59 && (h <= 13 || (h == 14 && m == 0)) => Ok(()),
            (Some(_), Some(_)) => wrong("an offset is at most 14:00, with minutes 00 to 59"),
            _ => wrong("the time zone is not Z or an offset as +09:00"),
        },
        [] => wrong("a time needs its time zone: Z, or an offset as +09:00"),
        _ => wrong("the time zone is not Z or an offset as +09:00"),
    }
}

/// Characters allowed after a tag name (`>`, whitespace, `/`). Checked so `<header>` is not taken for `<head>`, nor `</header>` for `</head>`.
fn name_ends(b: Option<&u8>) -> bool {
    matches!(
        b,
        Some(b'>' | b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' | b'/')
    )
}

/// In `lower` (the lowercased HTML), the position of the first `<name` or `</name` (passed as `pat`) at or after `from` where the name ends.
fn find_tag(lower: &str, pat: &str, from: usize) -> Option<usize> {
    let mut i = from;
    while let Some(found) = lower.get(i..)?.find(pat) {
        let p = i + found;
        if name_ends(lower.as_bytes().get(p + pat.len())) {
            return Some(p);
        }
        i = p + pat.len();
    }
    None
}

/// Position of the last `</name` (where the name ends there).
fn rfind_tag(lower: &str, pat: &str) -> Option<usize> {
    let mut end = lower.len();
    while let Some(p) = lower[..end].rfind(pat) {
        if name_ends(lower.as_bytes().get(p + pat.len())) {
            return Some(p);
        }
        end = p;
    }
    None
}

/// A copy for the checks to count tags in. Blanked with the same number of bytes of spaces, so positions match the original HTML.
///
/// One forward pass, with the same boundaries as a browser: comments (`<!--` to `-->`) and the content of `<style>` and `<script>` are always blanked.
/// Start tags are read attribute by attribute, so a `>` inside quotes is not taken as the end of the tag.
/// - `attrs`: also blank attribute values, so the value of `<meta content="… </head> …">` is not counted as an end tag (head check and `</body>` cut)
/// - `templates`: blank the inside of `<template>`. `document.querySelector` does not search inside `<template>` (including declarative Shadow DOM),
///   so placeholder matching does not count it either (so a placeholder no fragment can reach is not accepted and cached with 200)
/// Both added 2026-11-18 after review feedback.
fn mask_html(html: &str, attrs: bool, templates: bool) -> String {
    let mut out = html.as_bytes().to_vec();
    let blank = |out: &mut [u8], from: usize, to: usize| {
        for b in &mut out[from..to.max(from)] {
            *b = b' ';
        }
    };
    let mut depth = 0usize;
    let mut template_body = 0usize;
    scan_html(html, |ev| {
        match ev {
            HtmlEvent::Comment { body, end } => blank(&mut out, body, end),
            HtmlEvent::EndTag {
                pos,
                name,
                ended: true,
            } if templates && depth > 0 && name.eq_ignore_ascii_case("template") => {
                depth -= 1;
                if depth == 0 {
                    blank(&mut out, template_body, pos);
                }
            }
            HtmlEvent::Attr {
                value: Some(range), ..
            } if attrs => blank(&mut out, range.start, range.end),
            HtmlEvent::RawText { start, end } => blank(&mut out, start, end),
            HtmlEvent::StartTagEnd { name, end, .. }
                if templates && name.eq_ignore_ascii_case("template") =>
            {
                if depth == 0 {
                    template_body = end;
                }
                depth += 1;
            }
            _ => {}
        }
        std::ops::ControlFlow::Continue(())
    });
    if templates && depth > 0 {
        blank(&mut out, template_body, html.len());
    }
    // Only bytes between ASCII delimiters were blanked, so it is still valid UTF-8
    String::from_utf8(out).unwrap_or_else(|_| html.to_string())
}

/// Where a template's Server Island placeholders sit among its elements (2026-11-27): a placeholder inside another one, and
/// the fields interpolated as element content inside a placeholder.
///
/// A placeholder's content is replaced when its Island arrives (`hermet-patch` replaces the element's children), so a
/// placeholder inside another is lost: if the inner fragment arrives first, the outer one removes what it showed; if it
/// arrives later, its element is already gone. And a field inside a placeholder is replaced the same way, so the page's own
/// HTML must not go there (the macro checks the type of each such field).
#[derive(Debug, Default, PartialEq)]
pub struct PlaceholderNesting {
    /// The first placeholder found inside another: (outer, inner, line of the inner one)
    pub nested: Option<(String, String, usize)>,
    /// The fields interpolated as element content (`{field}`) inside a placeholder, in order, without repeats
    pub fields_in_placeholders: Vec<String>,
}

/// What a template writes of its page's language on `<html>`: [`PAGE_LANGUAGE_WRITTEN`] for a `lang` or `dir` written
/// as text (`lang="en"`), [`PAGE_LANGUAGE_PLACEHOLDER`] for `{hermet:lang}` or `{hermet:dir}`, both, or 0. The first
/// `<html>` outside comments, `<script>`, `<style>` and `<template>` is the one read, as a browser reads it.
pub fn page_language(parts: &[Part]) -> u8 {
    const MARK: char = '\u{E001}';
    let mut text = String::new();
    for part in parts {
        match part {
            Part::Lit(s) => text.push_str(s),
            Part::PageLang | Part::PageDir => text.push(MARK),
            Part::Text(_) | Part::Attr(_) | Part::Url(_) | Part::SrcsetUrl(_) | Part::Srcset(_) => {
                text.push('x')
            }
            Part::Head | Part::LangField | Part::BasePath => {}
        }
    }
    let masked = mask_html(&text, false, true);
    let lower = masked.to_ascii_lowercase();
    let Some(at) = find_tag(&lower, "<html", 0) else {
        return 0;
    };
    let Some(tag) = html::start_tag(&lower, at) else {
        return 0;
    };
    let mut found = 0;
    for name in ["lang", "dir"] {
        if let Some(attr) = tag.attr(name) {
            let value = attr.value.map_or("", |(from, to)| &masked[from..to]);
            found |= if value.contains(MARK) {
                PAGE_LANGUAGE_PLACEHOLDER
            } else {
                PAGE_LANGUAGE_WRITTEN
            };
        }
    }
    found
}

/// [`page_language`]: `lang` or `dir` on `<html>` written as text.
pub const PAGE_LANGUAGE_WRITTEN: u8 = 1;
/// [`page_language`]: `{hermet:lang}` or `{hermet:dir}` on `<html>`.
pub const PAGE_LANGUAGE_PLACEHOLDER: u8 = 2;
/// [`template_language`]: the template writes `{hermet:lang-field}`, which a site without languages has no language for.
pub const PAGE_LANG_FIELD: u8 = 4;

/// What a template writes of its page's language: [`page_language`] on `<html>`, and [`PAGE_LANG_FIELD`] for
/// `{hermet:lang-field}` anywhere. The template macro gives it to the template's type.
pub fn template_language(parts: &[Part]) -> u8 {
    page_language(parts)
        | if parts.iter().any(|part| matches!(part, Part::LangField)) {
            PAGE_LANG_FIELD
        } else {
            0
        }
}

/// Reads a parsed template's elements with a stack (start and end tags; void elements, `/>`, and the end tags a browser
/// implies for `p`, `li`, `dt`, `dd`, `option`, `tr`, `td`, `th`). Comments, the content of `<script>` and `<style>`, and
/// `<template>` are not read (a placeholder inside `<template>` is not one, as for [`data_islands`]).
pub fn placeholder_nesting(parts: &[Part]) -> PlaceholderNesting {
    // The template as one string, each element-content field as one marker character (a private-use one), and the other
    // interpolations as a plain letter (they are inside attribute values)
    const MARK: char = '\u{E000}';
    let mut text = String::new();
    // Each field with the byte offset of its marker: looked up by position, not by order, since a marker inside <template>
    // is blanked with the rest of it and is not read (2026-11-27, review: by order, the fields after one inside <template>
    // were matched to the wrong markers)
    let mut fields: Vec<(usize, &str)> = Vec::new();
    for part in parts {
        match part {
            Part::Lit(s) => text.push_str(s),
            Part::Text(f) => {
                fields.push((text.len(), f));
                text.push(MARK);
            }
            Part::Attr(_)
            | Part::Url(_)
            | Part::SrcsetUrl(_)
            | Part::Srcset(_)
            | Part::PageLang
            | Part::PageDir => text.push('x'),
            Part::Head | Part::BasePath => {}
            // A void element: what it writes holds no placeholder
            Part::LangField => text.push_str("<input>"),
        }
    }
    let masked = mask_html(&text, false, true);
    let b = masked.as_bytes();
    let line = |at: usize| text[..at].matches('\n').count() + 1;
    const VOID: [&str; 13] = [
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source",
        "track", "wbr",
    ];
    // The start tags before which a browser closes an open <p> (the HTML standard's "in body" rules; 2026-11-27, review:
    // ul, li and others were missing, so a <p> placeholder followed by a <ul> one was taken for its parent)
    const CLOSES_P: [&str; 40] = [
        "address",
        "article",
        "aside",
        "blockquote",
        "center",
        "dd",
        "details",
        "dialog",
        "dir",
        "div",
        "dl",
        "dt",
        "fieldset",
        "figcaption",
        "figure",
        "footer",
        "form",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "header",
        "hgroup",
        "hr",
        "li",
        "listing",
        "main",
        "menu",
        "nav",
        "ol",
        "p",
        "plaintext",
        "pre",
        "search",
        "section",
        "summary",
        "ul",
        "xmp",
    ];
    // <table> closes it too, but not in quirks mode (2026-11-27, review): only when this template is a document that starts
    // with <!doctype html>. A fragment does not know the document it will be in, and a document without that doctype is in
    // quirks mode, so there the <p> stays open and a placeholder on the <table> is inside it. Both conditions (2026-11-27,
    // review): a fragment that starts with <!doctype html> is still a fragment; its doctype does not set the mode of the
    // document it is put in
    let table_closes_p = is_document(&text) && starts_with_html5_doctype(&text);
    // (element name, its placeholder)
    let mut stack: Vec<(String, Option<String>)> = Vec::new();
    let mut out = PlaceholderNesting::default();
    let mut i = 0;
    while i < b.len() {
        // Bytes are compared: i may be inside a character (it moves one byte at a time outside tags)
        if b[i..].starts_with(MARK.encode_utf8(&mut [0; 4]).as_bytes()) {
            let field = fields.iter().find(|(at, _)| *at == i).map(|(_, f)| *f);
            if let Some(field) = field {
                if stack.iter().any(|(_, placeholder)| placeholder.is_some())
                    && !out.fields_in_placeholders.iter().any(|f| f == field)
                {
                    out.fields_in_placeholders.push(field.to_string());
                }
            }
            i += MARK.len_utf8();
            continue;
        }
        if b[i..].starts_with(b"<!--") {
            i = masked[i + 4..]
                .find("-->")
                .map_or(b.len(), |e| i + 4 + e + 3);
            continue;
        }
        let end_tag = b[i] == b'<' && b.get(i + 1) == Some(&b'/');
        let name_at = if end_tag { i + 2 } else { i + 1 };
        if b[i] != b'<' || !b.get(name_at).is_some_and(|c| c.is_ascii_alphabetic()) {
            i += 1;
            continue;
        }
        let tag_start = i;
        let mut j = name_at;
        while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'>' && b[j] != b'/' {
            j += 1;
        }
        let name = masked[name_at..j].to_ascii_lowercase();
        // The rest of the tag: its attributes (quoted values may hold > ), up to >
        let mut placeholder = None;
        let mut self_closing = false;
        loop {
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= b.len() {
                break;
            }
            if b[j] == b'>' {
                j += 1;
                break;
            }
            if b[j] == b'/' {
                self_closing = b.get(j + 1) == Some(&b'>');
                j += 1;
                continue;
            }
            let attr_start = j;
            // A leading = is part of the attribute name (HTML tokenization; same as html::start_tag)
            j += 1;
            while j < b.len() && !b[j].is_ascii_whitespace() && !matches!(b[j], b'=' | b'>' | b'/')
            {
                j += 1;
            }
            let attr = &masked[attr_start..j];
            let mut k = j;
            while k < b.len() && b[k].is_ascii_whitespace() {
                k += 1;
            }
            if k >= b.len() || b[k] != b'=' {
                continue;
            }
            k += 1;
            while k < b.len() && b[k].is_ascii_whitespace() {
                k += 1;
            }
            let (value_start, value_end, next) = if k < b.len() && (b[k] == b'"' || b[k] == b'\'') {
                let q = b[k];
                let end = masked[k + 1..]
                    .find(q as char)
                    .map_or(b.len(), |e| k + 1 + e);
                (k + 1, end, (end + 1).min(b.len()))
            } else {
                let mut e = k;
                while e < b.len() && !b[e].is_ascii_whitespace() && b[e] != b'>' {
                    e += 1;
                }
                (k, e, e)
            };
            if attr.eq_ignore_ascii_case("data-island") {
                placeholder = Some(text[value_start..value_end].to_string());
            }
            j = next;
        }
        i = j;
        if end_tag {
            if let Some(at) = stack.iter().rposition(|(n, _)| *n == name) {
                stack.truncate(at);
            }
            continue;
        }
        // The end tags a browser implies before this start tag
        if CLOSES_P.contains(&name.as_str()) || (name == "table" && table_closes_p) {
            if let Some(at) = stack.iter().rposition(|(n, _)| n == "p") {
                stack.truncate(at);
            }
        }
        let same_kind = |n: &str| match name.as_str() {
            "li" | "option" | "tr" | "p" => n == name,
            "dt" | "dd" => n == "dt" || n == "dd",
            "td" | "th" => n == "td" || n == "th",
            _ => false,
        };
        if stack.last().is_some_and(|(n, _)| same_kind(n)) {
            stack.pop();
        }
        if let Some(inner) = &placeholder {
            if out.nested.is_none() {
                if let Some((_, Some(outer))) = stack.iter().rev().find(|(_, s)| s.is_some()) {
                    out.nested = Some((outer.clone(), inner.clone(), line(tag_start)));
                }
            }
        }
        if !self_closing && !VOID.contains(&name.as_str()) {
            stack.push((name, placeholder));
        }
    }
    out
}

/// Whether a template starts with `<!doctype html>` (any case; after whitespace and comments; `SYSTEM "about:legacy-compat"`
/// allowed): the doctype that puts a browser in no-quirks mode. Any other doctype, or none, is read as quirks mode.
fn starts_with_html5_doctype(html: &str) -> bool {
    let mut rest = html.trim_start_matches('\u{feff}');
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
        match rest.strip_prefix("<!--") {
            Some(after) => match after.find("-->") {
                Some(end) => rest = &after[end + 3..],
                None => return false,
            },
            None => break,
        }
    }
    let Some(end) = rest.find('>') else {
        return false;
    };
    let words: Vec<String> = rest[..end]
        .split_ascii_whitespace()
        .map(|w| w.to_ascii_lowercase())
        .collect();
    let legacy = |w: &[String]| {
        w.len() == 2
            && w[0] == "system"
            && (w[1] == "\"about:legacy-compat\"" || w[1] == "'about:legacy-compat'")
    };
    words.first().is_some_and(|w| w == "<!doctype")
        && words.get(1).is_some_and(|w| w == "html")
        && (words.len() == 2 || legacy(&words[2..]))
}

/// Checks that the Islands registered for the page and the placeholders in the rendered HTML match exactly one to one (plan 8.4).
/// If not, returns a message saying what is missing, extra, or duplicated.
pub fn check_islands(html: &str, registered: &[&str]) -> Result<(), String> {
    let found = data_islands(html);
    check_found_islands(&found, registered)
}

fn check_found_islands(found: &[&str], registered: &[&str]) -> Result<(), String> {
    let mut problems = Vec::new();
    for name in found {
        if !registered.contains(name) {
            problems.push(format!("placeholder data-island=\"{name}\" has no registered Island (a template whose Islands were not wired when the page was put together)"));
        }
        if found.iter().filter(|s| *s == name).count() > 1
            && !problems
                .iter()
                .any(|p| p.contains(&format!("data-island=\"{name}\" appears more than once")))
        {
            problems.push(format!(
                "placeholder data-island=\"{name}\" appears more than once"
            ));
        }
    }
    for name in registered {
        if !found.contains(name) {
            problems.push(format!("registered Island \"{name}\" has no placeholder (data-island=\"{name}\") in the HTML"));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

/// Checks how `<script>` and `<style>` are written (plan 10.3, chapter 11). Hermet finds the content of both by string search, so
/// it rejects forms that browsers read differently (2026-11-18, added after review feedback).
/// - Self-closed with `/>` (inside SVG the browser closes it in place, but Hermet skips up to the end tag as content)
/// - No end tag
/// - `<script>` inside `<template>` (it is not extracted and does not pass the build's checks)
/// End tags with whitespace (`</script >`) are also recognized.
pub fn check_scripts(src: &str) -> Result<(), SyntaxError> {
    // Read tags with html::start_tag (<script> inside an attribute value is text. The name runs to its boundary. 2026-11-18, fixed after review feedback)
    let lower = src.to_ascii_lowercase();
    let line = |at: usize| src[..at].matches('\n').count() + 1;
    let b = lower.as_bytes();
    let mut template_depth = 0usize;
    let mut i = 0;
    while i < b.len() {
        // Only look at < (i may be in the middle of a character, so if it is not <, advance one byte)
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        if b[i..].starts_with(b"<!--") {
            i = lower[i + 4..]
                .find("-->")
                .map_or(b.len(), |e| i + 4 + e + 3);
            continue;
        }
        if html::is_end_tag(&lower, i, "template") {
            template_depth = template_depth.saturating_sub(1);
            i = html::end_tag_end(&lower, i);
            continue;
        }
        let Some(tag) = html::start_tag(&lower, i) else {
            i += 1;
            continue;
        };
        match tag.name {
            "template" => template_depth += 1,
            name @ ("script" | "style") => {
                if tag.end == b.len() && !lower.ends_with('>') {
                    return Err(SyntaxError {
                        line: line(i),
                        msg: format!("the <{name}> tag is not closed"),
                    });
                }
                if tag.self_closing {
                    return Err(SyntaxError { line: line(i), msg: format!("<{name}/> is not allowed (inside SVG the browser closes it immediately, which differs from how Hermet reads it). Write <{name}>…</{name}>") });
                }
                if name == "script" && template_depth > 0 {
                    return Err(SyntaxError { line: line(i), msg: "<script> is not allowed inside <template> (it would escape extraction and the build checks). Write it at the top level of the component's file".into() });
                }
                let Some(close) = html::find_end_tag(&lower, name, tag.end) else {
                    return Err(SyntaxError {
                        line: line(i),
                        msg: format!("<{name}> has no end tag </{name}>"),
                    });
                };
                let Some(end) = html::plain_end_tag_end(&lower, close, name) else {
                    return Err(SyntaxError {
                        line: line(close),
                        msg: html::broken_end_tag(name),
                    });
                };
                i = end;
                continue;
            }
            _ => {}
        }
        i = tag.end;
    }
    Ok(())
}

/// Comments a browser ends earlier than a search for the next `-->` after `<!--` does. `rest` starts at `<!--`.
/// A browser ends `<!-->` and `<!--->` right there. Hermet's functions that skip comments (`data_islands`, `mask_html`, the
/// script and style searches) would read on to the next `-->`, so a real element after it would not be counted. Instead of
/// teaching every function the browser's rule, the forms are refused (plan 10.3, V11): one place, `check_comments` and
/// `parse_template`.
fn comment_start_mistake(rest: &str) -> Option<&'static str> {
    (rest.starts_with("<!-->") || rest.starts_with("<!--->"))
        .then_some("browsers end the comment at <!--> and <!--->. Write comments as <!-- … -->")
}

/// A browser also ends a comment at `--!>`.
const COMMENT_BANG_END: &str = "browsers end a comment at --!>. Do not write --!> inside a comment";

/// Checks that HTML comments do not contain `<script>`, `<style>`, or `<template>` tags, and that every comment ends where a browser ends it.
///
/// Hermet finds `<script>` and `<style>` by string search (extract_scripts, styles). It does not parse comments,
/// so it would pick up tags inside a comment as real. To stay consistent with how browsers read it, instead of parsing comments
/// it rejects the confusing form itself (plan 10.3, V11). Unclosed comments are rejected too.
pub fn check_comments(src: &str) -> Result<(), SyntaxError> {
    const TAGS: [&str; 6] = [
        "<script",
        "</script",
        "<style",
        "</style",
        "<template",
        "</template",
    ];
    let lower = src.to_ascii_lowercase();
    let line = |at: usize| src[..at].matches('\n').count() + 1;
    let b = lower.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        if b[i..].starts_with(b"<!--") {
            if let Some(msg) = comment_start_mistake(&lower[i..]) {
                return Err(SyntaxError {
                    line: line(i),
                    msg: msg.into(),
                });
            }
            let Some(len) = lower[i + 4..].find("-->") else {
                return Err(SyntaxError {
                    line: line(i),
                    msg: "unclosed HTML comment (no --> for <!--)".into(),
                });
            };
            let body = &lower[i + 4..i + 4 + len];
            if body.contains("--!>") {
                return Err(SyntaxError {
                    line: line(i),
                    msg: COMMENT_BANG_END.into(),
                });
            }
            if let Some(tag) = TAGS.iter().find(|t| body.contains(*t)) {
                return Err(SyntaxError { line: line(i), msg: format!("{tag}> is not allowed inside an HTML comment (it cannot be told apart from a real tag)") });
            }
            i += 4 + len + 3;
            continue;
        }
        // Skip the whole start tag, including attribute values (<!-- inside an attribute value is not a comment. 2026-11-18)
        match html::start_tag(&lower, i) {
            Some(tag) => i = tag.end,
            None => i += 1,
        }
    }
    Ok(())
}

/// Parses a template.
pub fn parse_template(src: &str) -> Result<Vec<Part>, SyntaxError> {
    parse_template_with_offsets(src).map(|(parts, _)| parts)
}

/// Parses a template, and says where each placeholder is in `src`: the byte offset of the `{` of every part that is
/// not a `Part::Lit`, in the order of the parts. A diagnostic about a `{field}` names its line with this, and not by
/// looking for the text `{field}`, which is also what a comment or a `<script>` may hold.
pub fn parse_template_with_offsets(src: &str) -> Result<(Vec<Part>, Vec<usize>), SyntaxError> {
    check_scripts(src)?;
    let mut offsets = Vec::new();
    let b = src.as_bytes();
    let lower = src.to_ascii_lowercase();
    let mut parts = Vec::new();
    let mut lit = String::new();
    // The <form> being read: whether it sends POST, and whether {hermet:lang-field} is in it
    let mut form: Option<(bool, bool)> = None;
    let mut i = 0;
    while i < b.len() {
        if src[i..].starts_with("<!--") {
            if let Some(msg) = comment_start_mistake(&src[i..]) {
                return err(src, i, msg);
            }
            let end = src[i + 4..].find("-->").map_or(b.len(), |e| i + 4 + e + 3);
            // From after the opening <!--, as check_comments does: its two dashes are not part of a --!> (<!--!> --> is one ordinary comment)
            if src[i + 4..end].contains("--!>") {
                return err(src, i, COMMENT_BANG_END);
            }
            lit.push_str(&src[i..end]);
            i = end;
            continue;
        }
        // Forms browsers read as a comment rather than as text (plan 10.3, V11). Hermet rejects them instead of parsing them
        if src[i..].starts_with("<!") && !lower[i..].starts_with("<!doctype") {
            return err(src, i, "browsers read <!…> as a comment (including <![CDATA[). Write comments as <!-- … -->");
        }
        if src[i..].starts_with("<?") {
            return err(src, i, "browsers read <?…> as a comment");
        }
        if src[i..].starts_with("</")
            && !src[i + 2..].starts_with('>')
            && !b.get(i + 2).is_some_and(|c| c.is_ascii_alphabetic())
        {
            return err(
                src,
                i,
                "browsers read </ followed by a non-letter as a comment. Write < as &lt;",
            );
        }
        if b[i] == b'<' && i + 1 < b.len() && (b[i + 1].is_ascii_alphabetic() || b[i + 1] == b'/') {
            let tag_start = i;
            let (end, name, closing) =
                parse_tag(src, &lower, i, &mut lit, &mut parts, &mut offsets)?;
            i = end;
            // The form {hermet:lang-field} is in: whether it sends POST, and whether the field is already in it. A
            // browser does not nest forms, and a <form> inside one is ignored: the outer one stays the form
            if name == "form" && closing {
                form = None;
            } else if name == "form" && form.is_none() {
                let post = html::start_tag(&lower, tag_start)
                    .and_then(|tag| {
                        tag.attr("method")
                            .and_then(|attr| attr.value)
                            .map(|(from, to)| lower[from..to].trim() == "post")
                    })
                    .unwrap_or(false);
                form = Some((post, false));
            }
            // Elements whose content browsers do not read as HTML. The escaping of an interpolated value would show as is, so they are not allowed
            // Browsers with scripting enabled do not read <noscript> content as HTML; browsers without scripting (and DOMParser) do.
            // It cannot match both, so it is not allowed (added 2026-11-18)
            if !closing
                && matches!(
                    name.as_str(),
                    "xmp" | "iframe" | "noembed" | "noframes" | "plaintext" | "noscript"
                )
            {
                return err(
                    src,
                    i,
                    &format!("<{name}> is not allowed (browsers do not parse its content as HTML)"),
                );
            }
            // Inside <title> and <textarea> (RCDATA), browsers read up to the end tag as text and do not recognize <!-- or tags.
            // Hermet reads up to there as one unit too. < is not allowed inside (write &lt;), and interpolation uses attribute escaping
            // (only attribute types are accepted, so Markup and TrustedHtml cannot be passed). 2026-11-18, added after review feedback
            if !closing && (name == "title" || name == "textarea") {
                // An end tag only counts if the name ends there (</title-x> and </titles> are not end tags, as in browsers. 2026-11-20, fixed after review)
                let Some(end) = html::find_end_tag(&lower, &name, i) else {
                    return err(src, i, &format!("<{name}> has no end tag </{name}>"));
                };
                if html::plain_end_tag_end(&lower, end, &name).is_none() {
                    return err(src, end, &html::broken_end_tag(&name));
                }
                let body = &src[i..end];
                if let Some(lt) = body.find('<') {
                    return err(src, i + lt, &format!("< is not allowed inside <{name}> (browsers read it as text, which differs from how Hermet reads it). Write &lt;"));
                }
                let mut k = 0;
                while k < body.len() {
                    if let Some((inner, after)) = placeholder(body, k) {
                        if inner == "hermet:head" {
                            return err(
                                src,
                                i + k,
                                &format!("{{hermet:head}} is not allowed inside <{name}>"),
                            );
                        }
                        if is_hermet_value(inner) {
                            return err(src, i + k, &misplaced(inner));
                        }
                        if lit.ends_with('&') {
                            return err(src, i + k, "a value cannot be interpolated directly after & (together they would form a character reference). Write & as &amp;");
                        }
                        flush(&mut lit, &mut parts);
                        parts.push(Part::Attr(inner.to_string()));
                        offsets.push(i + k);
                        k = after;
                    } else {
                        let ch = body[k..].chars().next().unwrap();
                        lit.push(ch);
                        k += ch.len_utf8();
                    }
                }
                i = end;
                continue;
            }
            // The content of <script> and <style> is output as is. Interpolation syntax is not interpreted (check_scripts rejects ones without an end tag)
            if !closing && (name == "script" || name == "style") {
                let end = html::find_end_tag(&lower, &name, i).unwrap_or(b.len());
                if end < b.len() && html::plain_end_tag_end(&lower, end, &name).is_none() {
                    return err(src, end, &html::broken_end_tag(&name));
                }
                lit.push_str(&src[i..end]);
                i = end;
            }
            continue;
        }
        if b[i] == b'{' {
            if let Some((inner, end)) = placeholder(src, i) {
                // Right after <, the interpolated value would become a tag name or attribute. Right after &, it would join the value into a character reference
                if lit.ends_with('<') {
                    return err(src, i, "a value cannot be interpolated directly after < (it would become a tag name)");
                }
                if lit.ends_with('&') {
                    return err(src, i, "a value cannot be interpolated directly after & (together they would form a character reference). Write & as &amp;");
                }
                if inner == "hermet:lang" || inner == "hermet:dir" {
                    return err(src, i, &format!("{{{inner}}} {PAGE_LANGUAGE_PLACE}"));
                }
                if inner == "hermet:lang-field" {
                    match &mut form {
                        Some((true, written @ false)) => *written = true,
                        Some((true, true)) => return err(src, i, &format!("{{hermet:lang-field}} is written twice in one form: a request with the field twice is refused. {{hermet:lang-field}} {LANG_FIELD_PLACE}")),
                        Some((false, _)) => return err(src, i, &format!("{{hermet:lang-field}} is in a form that does not send POST (method=\"post\", written as text): a form of Hermet is sent by POST. {{hermet:lang-field}} {LANG_FIELD_PLACE}")),
                        None => return err(src, i, &format!("{{hermet:lang-field}} is outside a <form>. {{hermet:lang-field}} {LANG_FIELD_PLACE}")),
                    }
                    flush(&mut lit, &mut parts);
                    parts.push(Part::LangField);
                    offsets.push(i);
                    i = end;
                    continue;
                }
                flush(&mut lit, &mut parts);
                parts.push(if inner == "hermet:head" {
                    Part::Head
                } else {
                    Part::Text(inner.to_string())
                });
                offsets.push(i);
                i = end;
                continue;
            }
        }
        let ch = src[i..].chars().next().unwrap();
        lit.push(ch);
        i += ch.len_utf8();
    }
    flush(&mut lit, &mut parts);
    Ok((parts, offsets))
}

/// Reads the value of a `srcset` that takes values: candidates separated by commas, each one `{field}` and then an optional
/// descriptor written as text (`2x`, `640w`). Returns each field with where its placeholder starts and ends in `value`, or
/// where the list is wrong and why. The list is one that a browser reads as it is written here, whatever the URLs are, as
/// long as a URL holds no ASCII whitespace and no comma (the SrcsetUrl type).
fn srcset_list(value: &str) -> Result<Vec<(usize, &str, usize)>, (usize, String)> {
    let blank = |from: usize| {
        from + value[from..].len()
            - value[from..]
                .trim_start_matches(|c: char| c.is_ascii_whitespace())
                .len()
    };
    let mut fields = Vec::new();
    // The number and the unit of each descriptor, as a browser reads them: no descriptor is 1x, and 1.0x is 1x
    let mut descriptors: Vec<(f64, char)> = Vec::new();
    let mut at = blank(0);
    loop {
        let Some((field, end)) = placeholder(value, at) else {
            return Err((at, "in a srcset that takes a value, each candidate is one {field} (of type SrcsetUrl) and then an optional descriptor, separated by commas: srcset=\"{small} 640w, {large} 1280w\"".to_string()));
        };
        if is_hermet_value(field) {
            return Err((at, misplaced(field)));
        }
        let from = blank(end);
        let stop = value[from..]
            .find(|c: char| c == ',' || c.is_ascii_whitespace())
            .map_or(value.len(), |n| from + n);
        let written = &value[from..stop];
        if !written.is_empty() && from == end {
            return Err((end, format!("write a space between {{{field}}} and what follows it in srcset: the whole URL of a candidate is one {{field}}")));
        }
        let descriptor = if written.is_empty() {
            (1.0, 'x')
        } else {
            srcset_descriptor(written).ok_or_else(|| (from, format!("{written:?} is not a descriptor of srcset. After {{{field}}}, write a width (640w) or a pixel density (2x, 1.5x) above 0 as text, or nothing (the same as 1x)")))?
        };
        if descriptors
            .first()
            .is_some_and(|first| first.1 != descriptor.1)
        {
            return Err((at, "a srcset has widths (640w) or pixel densities (2x), not both. A candidate without a descriptor is 1x".to_string()));
        }
        if descriptors.contains(&descriptor) {
            return Err((at, format!("two candidates of this srcset have the descriptor {}{}: a browser never uses the second. A candidate without a descriptor is 1x", descriptor.0, descriptor.1)));
        }
        descriptors.push(descriptor);
        fields.push((at, field, end));
        let comma = blank(stop);
        if comma == value.len() {
            return Ok(fields);
        }
        if !value[comma..].starts_with(',') {
            return Err((
                comma,
                format!(
                    "a candidate of srcset has one descriptor. Write a comma after {written:?}"
                ),
            ));
        }
        at = blank(comma + 1);
        // Without the space, a browser reads the comma and what follows it as more of the URL
        if comma == end && at == comma + 1 {
            return Err((comma, format!("write a space after the comma that follows {{{field}}} in srcset: without it, a browser reads the next URL as part of this one")));
        }
    }
}

/// A descriptor of `srcset`: digits and `w`, or digits with an optional fraction and `x`. `None` for anything else, for 0,
/// and for a number a browser does not hold.
fn srcset_descriptor(written: &str) -> Option<(f64, char)> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (number, unit) = if let Some(width) = written.strip_suffix('w') {
        (
            f64::from(digits(width).then(|| width.parse::<i32>().ok())??),
            'w',
        )
    } else {
        let density = written.strip_suffix('x')?;
        let (whole, fraction) = density.split_once('.').unwrap_or((density, "0"));
        (
            (digits(whole) && digits(fraction)).then(|| density.parse::<f64>().ok())??,
            'x',
        )
    };
    (number > 0.0 && number.is_finite()).then_some((number, unit))
}

/// Reads from `<` to `>`. Returns the next position, the lowercase tag name, and whether it is an end tag.
/// `offsets` gets the position in `src` of each placeholder it adds to `parts`.
fn parse_tag(
    src: &str,
    lower: &str,
    start: usize,
    lit: &mut String,
    parts: &mut Vec<Part>,
    offsets: &mut Vec<usize>,
) -> Result<(usize, String, bool), SyntaxError> {
    let b = src.as_bytes();
    let mut i = start + 1;
    let closing = b[i] == b'/';
    if closing {
        i += 1;
    }
    let name_start = i;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'-') {
        i += 1;
    }
    if i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'/' | b'>') {
        return err(
            src,
            i,
            "a tag name may contain only ASCII letters, digits, and -",
        );
    }
    let name = src[name_start..i].to_ascii_lowercase();
    // For <meta> with http-equiv, content controls page behavior (refresh target, CSP, cookies, etc.), so no attribute can take an interpolated value.
    // The content of a <meta> with name (description, etc.) can still be interpolated as before (2026-11-21, added after review)
    // Read the lowercased full text directly (do not copy the rest of the text for each tag)
    let meta_equiv = !closing
        && name == "meta"
        && html::start_tag(lower, start).is_some_and(|t| t.attr("http-equiv").is_some());
    let refresh = meta_equiv
        && html::start_tag(lower, start)
            .and_then(|t| t.attr("http-equiv").and_then(|a| a.value))
            .is_some_and(|(from, to)| lower[from..to].trim() == "refresh");
    // SVG animation elements can change the values of other attributes, including the link target (href). Both the target (attributeName) and the values (to, values, etc.)
    // are attributes, so these 4 elements cannot take an interpolated value in any attribute. Animations with fixed values are allowed (2026-11-21, added after review)
    let svg_animation = !closing
        && matches!(
            name.as_str(),
            "set" | "animate" | "animatemotion" | "animatetransform"
        );
    lit.push_str(&src[start..i]);
    loop {
        let ws = i;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        lit.push_str(&src[ws..i]);
        if i >= b.len() {
            return err(src, start, "the tag is not closed");
        }
        if b[i] == b'>' {
            lit.push('>');
            return Ok((i + 1, name, closing));
        }
        if b[i] == b'/' {
            lit.push('/');
            i += 1;
            continue;
        }
        if closing {
            return err(
                src,
                i,
                "attributes are not allowed on end tags (browsers discard them)",
            );
        }
        if b[i] == b'=' {
            return err(src, i, "an attribute name cannot start with =");
        }
        let attr_start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'>' | b'/') {
            i += 1;
        }
        let attr = &src[attr_start..i];
        if attr.contains('{') {
            return err(
                src,
                attr_start,
                "a value cannot be interpolated into an attribute name",
            );
        }
        let attr_lower = attr.to_ascii_lowercase();
        if attr_lower.starts_with("on") {
            return err(
                src,
                attr_start,
                "event-handler attributes (on…) are not allowed",
            );
        }
        if attr_lower == "style" {
            return err(
                src,
                attr_start,
                "the style attribute is not allowed. Use <style>",
            );
        }
        // Island placeholders are limited to one form so that matching and hermet-patch agree (plan 8.4. 2026-11-18)
        if attr_lower == "data-island" {
            let rest = &src[i..];
            let ok = attr == "data-island"
                && rest.starts_with("=\"")
                && rest[2..]
                    .find('"')
                    .is_some_and(|e| !has_placeholder(&rest[2..2 + e]) && e > 0);
            if !ok {
                return err(src, attr_start, "data-island must be lowercase with a double-quoted name (no interpolation): data-island=\"name\"");
            }
        }
        lit.push_str(attr);
        let mut j = i;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= b.len() || b[j] != b'=' {
            continue; // attribute with no value
        }
        j += 1;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        lit.push_str(&src[i..j]);
        i = j;
        if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
            let quote = b[i] as char;
            let value_start = i + 1;
            let Some(len) = src[value_start..].find(quote) else {
                return err(src, i, "the attribute value quote is not closed");
            };
            let value = &src[value_start..value_start + len];
            lit.push(quote);
            if URL_LIST_ATTRS.contains(&attr_lower.as_str()) && has_placeholder(value) {
                if attr_lower != "srcset" || !matches!(name.as_str(), "img" | "source") {
                    return err(src, value_start, &format!("a value cannot be interpolated into {attr_lower} of <{name}>. Only srcset of <img> and <source> takes values, one {{field}} (of type SrcsetUrl) for the URL of each candidate"));
                }
                let fields = srcset_list(value).map_err(|(at, msg)| SyntaxError {
                    line: src[..value_start + at].matches('\n').count() + 1,
                    msg,
                })?;
                // One field and nothing else may hold the whole list. With a descriptor after it, it is one URL
                let whole = matches!(fields[..], [(at, _, end)] if at + value[at..].trim_end().len() == end);
                let mut from = 0;
                for (at, field, end) in fields {
                    lit.push_str(&value[from..at]);
                    flush(lit, parts);
                    parts.push(if whole {
                        Part::Srcset(field.to_string())
                    } else {
                        Part::SrcsetUrl(field.to_string())
                    });
                    offsets.push(value_start + at);
                    from = end;
                }
                lit.push_str(&value[from..]);
                lit.push(quote);
                i = value_start + len + 1;
                continue;
            }
            if svg_animation && has_placeholder(value) {
                return err(src, value_start, &format!("a value cannot be interpolated into <{name}> (an SVG animation element; it could change attributes such as link targets without the Url check)"));
            }
            if (meta_equiv || attr_lower == "http-equiv") && has_placeholder(value) {
                return err(src, value_start, "a value cannot be interpolated into a <meta> with http-equiv (content could become a redirect target or a CSP)");
            }
            if URL_ATTRS.contains(&attr_lower.as_str()) {
                match placeholder(value, 0) {
                    Some((inner, _))
                        if inner == "hermet:lang"
                            || inner == "hermet:dir"
                            || inner == "hermet:lang-field" =>
                    {
                        return err(src, value_start, &misplaced(inner));
                    }
                    Some((inner, end)) if end == value.len() && !is_hermet_value(inner) => {
                        flush(lit, parts);
                        parts.push(Part::Url(inner.to_string()));
                        offsets.push(value_start);
                    }
                    _ if has_placeholder(value) => {
                        return err(src, value_start, "for an attribute that takes a URL, the whole value must be a single {field} (of type Url)");
                    }
                    _ => {
                        let places = base_path_places(&attr_lower, value, false);
                        push_with_base_path(value, value_start, places, lit, parts, offsets);
                    }
                }
            } else if refresh || URL_LIST_ATTRS.contains(&attr_lower.as_str()) {
                // No value is interpolated here (refused above, or read as the candidates of a srcset)
                let places = base_path_places(&attr_lower, value, refresh);
                push_with_base_path(value, value_start, places, lit, parts, offsets);
            } else {
                let mut k = 0;
                while k < value.len() {
                    if let Some((inner, end)) = placeholder(value, k) {
                        if inner == "hermet:head" {
                            return err(
                                src,
                                value_start,
                                "{hermet:head} is not allowed in an attribute value",
                            );
                        }
                        if inner == "hermet:lang-field" {
                            return err(src, value_start, &misplaced(inner));
                        }
                        if inner == "hermet:lang" || inner == "hermet:dir" {
                            let wanted = if inner == "hermet:lang" {
                                "lang"
                            } else {
                                "dir"
                            };
                            if name != "html"
                                || attr_lower != wanted
                                || k != 0
                                || end != value.len()
                            {
                                return err(
                                    src,
                                    value_start,
                                    &format!("{{{inner}}} {PAGE_LANGUAGE_PLACE}"),
                                );
                            }
                            flush(lit, parts);
                            parts.push(if inner == "hermet:lang" {
                                Part::PageLang
                            } else {
                                Part::PageDir
                            });
                            offsets.push(value_start);
                            k = end;
                            continue;
                        }
                        if value[..k].ends_with('&') {
                            return err(src, value_start, "a value cannot be interpolated directly after & (together they would form a character reference). Write & as &amp;");
                        }
                        flush(lit, parts);
                        parts.push(Part::Attr(inner.to_string()));
                        offsets.push(value_start + k);
                        k = end;
                    } else {
                        let ch = value[k..].chars().next().unwrap();
                        lit.push(ch);
                        k += ch.len_utf8();
                    }
                }
            }
            lit.push(quote);
            i = value_start + len + 1;
        } else {
            let value_start = i;
            while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                i += 1;
            }
            if has_placeholder(&src[value_start..i]) {
                return err(
                    src,
                    value_start,
                    "a value cannot be interpolated into an unquoted attribute value",
                );
            }
            let value = &src[value_start..i];
            let places = base_path_places(&attr_lower, value, refresh);
            push_with_base_path(value, value_start, places, lit, parts, offsets);
        }
    }
}

/// Extracts `<script>` elements outside `<template>`. Returns the HTML with them removed, and the script contents.
pub fn extract_scripts(src: &str) -> (String, Vec<String>) {
    let e = extract_scripts_mapped(src);
    (e.html, e.scripts)
}

/// The result of extracting `<script>`, plus where they were removed. Removing them shifts lines up, so this maps line numbers of
/// errors found in the stripped HTML back to line numbers in the original file (`original_line`. 2026-11-18).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extracted {
    pub html: String,
    pub scripts: Vec<String>,
    /// The attributes of each script's start tag, in the order of `scripts`: the name in lowercase, and the value as
    /// written (`None` for an attribute without one). The build reads what a Client Island's `<script>` declares from
    /// them (`for`, `load`); they never reach a browser, because the build takes the element out
    pub attrs: Vec<Vec<(String, Option<String>)>>,
    /// Where each removal happened (position in the stripped HTML) and how many newlines were removed there
    removed: Vec<(usize, usize)>,
}

impl Extracted {
    /// Maps a line number (from 1) in the stripped HTML back to the line number in the original file.
    /// An error in the part that follows `</script>` on the same line cannot be told apart from the part before `<script>`, so it is counted as before.
    pub fn original_line(&self, line: usize) -> usize {
        let shift: usize = self
            .removed
            .iter()
            .filter(|(at, _)| 1 + self.html[..*at].matches('\n').count() < line)
            .map(|(_, n)| n)
            .sum();
        line + shift
    }
}

/// Same as `extract_scripts`, but also returns where things were removed.
pub fn extract_scripts_mapped(src: &str) -> Extracted {
    // Read tags with html::start_tag (<script> or <template> inside an attribute value is text. <script-loader> is not <script>. 2026-11-18)
    let lower = src.to_ascii_lowercase();
    let b = lower.as_bytes();
    let mut out = String::new();
    let mut scripts = Vec::new();
    let mut attrs = Vec::new();
    let mut removed = Vec::new();
    let mut depth = 0usize;
    let mut last = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        if b[i..].starts_with(b"<!--") {
            i = lower[i + 4..]
                .find("-->")
                .map_or(b.len(), |e| i + 4 + e + 3);
            continue;
        }
        if html::is_end_tag(&lower, i, "template") {
            depth = depth.saturating_sub(1);
            i = html::end_tag_end(&lower, i);
            continue;
        }
        let Some(tag) = html::start_tag(&lower, i) else {
            i += 1;
            continue;
        };
        match tag.name {
            "template" => depth += 1,
            "script" if depth == 0 => {
                // The end tag can be </script> or </script > with whitespace
                if let Some(close) = html::find_end_tag(&lower, "script", tag.end) {
                    out.push_str(&src[last..i]);
                    scripts.push(src[tag.end..close].to_string());
                    attrs.push(
                        tag.attrs
                            .iter()
                            .map(|a| {
                                (
                                    a.name.to_string(),
                                    a.value.map(|(from, to)| src[from..to].to_string()),
                                )
                            })
                            .collect(),
                    );
                    let end = html::end_tag_end(&lower, close);
                    removed.push((out.len(), src[i..end].matches('\n').count()));
                    i = end;
                    last = i;
                    continue;
                }
            }
            _ => {}
        }
        i = tag.end;
    }
    out.push_str(&src[last..]);
    Extracted {
        html: out,
        scripts,
        attrs,
        removed,
    }
}

/// The content of every `<style>` (including inside `<template>`). These are hashed for CSP.
pub fn styles(src: &str) -> Vec<String> {
    let lower = src.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut i = 0;
    while let Some(open) = lower[i..].find("<style") {
        let open = i + open;
        // Skip elements with other names like <style-x>. End tags too only count where the name ends (2026-11-20, fixed after review)
        let Some(tag) = html::start_tag(&lower, open).filter(|t| t.name == "style") else {
            i = open + 1;
            continue;
        };
        let body = tag.end;
        let Some(close) = html::find_end_tag(&lower, "style", body) else {
            break;
        };
        found.push(src[body..close].to_string());
        i = close;
    }
    found
}

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// The binding every Worker gets from Hermet's configuration: Cloudflare's version metadata, from which the Gate and the
/// Shared Renderer read the ID of the version they run as (`hermet-config` writes it under the same name, and refuses a site's
/// binding of that name; a test of `hermet-build` compares the two).
pub const WORKER_VERSION_BINDING: &str = "HERMET_WORKER_VERSION";

/// The binding the Gate, the handlers and the record of a member's connections reach the rooms of the WebSocket
/// routes through. `hermet-config` writes it under the same name for a mode whose Worker exports the two classes
/// (the routes on, or stopped with their data kept), and for no other; a test of `hermet-build` compares the two.
/// That the binding is there does not say that the routes are on: [`WEBSOCKET_STATE_BINDING`] says.
pub const WEBSOCKET_ROOM_BINDING: &str = "HERMET_WEBSOCKET_ROOM";

/// The binding the Gate, the rooms and the handlers reach the record of a member's WebSocket connections through.
/// Written by `hermet-config` as the room's is; a test of `hermet-build` compares the two.
pub const WEBSOCKET_REGISTRY_BINDING: &str = "HERMET_WEBSOCKET_REGISTRY";

/// The text variable that says which state the mode has the WebSocket routes in, in the words of
/// `hermet_config::WebSockets::as_str`. `hermet-config` writes it beside the two bindings. The routes are on where it
/// says [`WEBSOCKET_STATE_ENABLED`]; with any other value, or none, the Gate and the rooms pass nothing on, while the
/// end of a session still reaches the record and the rooms.
pub const WEBSOCKET_STATE_BINDING: &str = "HERMET_WEBSOCKET_STATE";

/// What [`WEBSOCKET_STATE_BINDING`] says where the routes are on.
pub const WEBSOCKET_STATE_ENABLED: &str = "enabled";

/// What the names of Hermet's bindings to its two classes for WebSocket routes begin with: the site's code is given
/// neither.
pub const WEBSOCKET_BINDING_PREFIX: &str = "HERMET_WEBSOCKET_";

/// The custom section of a built Worker's Wasm that holds the IDs of the WebSocket routes the site's code registers:
/// one entry for each place that registers a route (`hermet::websocket_route!`), the length of the ID in one byte and
/// then the ID. The runtime's macro writes it under this name, and `hermet build` reads it there.
pub const WEBSOCKET_ROUTES_SECTION: &str = "hermet_websocket_routes";

/// The Shared Renderer's internal path that `hermet build` asks once, in the `workerd` it starts for the Worker it has just
/// built, to know that the Worker completes its manifest (#398). The Shared Renderer is a named entry point: nothing outside
/// the Worker reaches this path. The number at the end is the version of what is asked and answered.
pub const MANIFEST_CHECK_PATH: &str = "/__hermet/manifest-check/2";

/// The text binding whose value the Shared Renderer answers [`MANIFEST_CHECK_PATH`] with: a random value that `hermet build`
/// makes for each check and gives only to the `workerd` it starts, never in the request. Without the binding (every
/// Worker that `hermet build` did not start for the check), the path is what any other path without a route is.
pub const MANIFEST_CHECK_BINDING: &str = "HERMET_MANIFEST_CHECK";

/// The header of the answer to [`MANIFEST_CHECK_PATH`] that names the applications of Cloudflare Access the manifest uses
/// (`<team>/<AUD tag>, …`), once for each place that names one, in the order written: what the stand-in of `hermet dev`
/// signs for. Neither part is a secret.
pub const MANIFEST_CHECK_ACCESS_HEADER: &str = "x-hermet-access-app";

/// Whether the completed manifest declares sessions. Only an explicit "0" lets a deploy skip the first session
/// key: earlier Workers answer the same check without this header.
pub const MANIFEST_CHECK_SESSIONS_HEADER: &str = "x-hermet-sessions";

/// The header of the answer to [`MANIFEST_CHECK_PATH`] that lists the pages the Worker renders, as they are written in the
/// manifest (`/docs/{slug}`), separated by spaces: what `hermet deploy` compares the Worker's routes with. On a site with
/// languages, each is there once for each language it is in, at its URL in that language. A page generated at build time
/// is not in it: its file is. Always there, and empty when the Worker renders no page: a Worker without it was built
/// with a Hermet older than the list, which `hermet build` tells apart.
pub const MANIFEST_CHECK_PAGES_HEADER: &str = "x-hermet-pages";

/// The header of the answer to [`MANIFEST_CHECK_PATH`] that lists what else the manifest has at a path, separated by
/// spaces, each with the method it is asked for with (`GET:/api/users`, `POST:/contact`): forms, APIs, shared and
/// members' files, webhooks, program APIs and WebSocket routes. As with [`MANIFEST_CHECK_PAGES_HEADER`], always there, and
/// a path that is not ASCII is left out.
pub const MANIFEST_CHECK_ENDPOINTS_HEADER: &str = "x-hermet-endpoints";

/// The custom section of a built Worker's Wasm that says the Worker answers [`MANIFEST_CHECK_PATH`]: one byte, the
/// version of the check. The runtime writes it beside the Shared Renderer, and `hermet build` reads it before it starts
/// `workerd`, so that a Worker built with a Hermet older than the check is told apart from one whose check failed.
pub const MANIFEST_CHECK_SECTION: &str = "hermet_manifest_check";

/// The custom section of a built Worker's Wasm that names the JavaScript and CSS files its build wrote to the public
/// directory: one URL per line (`/assets/cart.60db8f7648e9d30d.js`). `hermet::generated!()` writes it, and the commands that
/// build or send the Worker compare it with the public directory (Issue #495).
pub const PUBLIC_FILES_SECTION: &str = "hermet_public_files";

/// The custom section of a built Worker's Wasm that says what the site names in `assets/` (Issue #730). The commands that
/// build the site read it after the compiler, and publish those files and no other. One line each:
/// - `rust <rel>\t<url>`: written by each `hermet::asset_url!` where it is expanded, so the compiler decides which there
///   are (an alias, `cfg`, a call from another macro). One in a function that is never called is there too
/// - `css <rel>\t<url>`: a `url(…)` of the site's CSS, from the build script (`hermet::generated!()` writes it)
/// - `policy <bytes> <images> <fonts>`: the length of the Content-Security-Policy the build script wrote, before the
///   references were known, and the bytes that images and fonts add to it ([`csp_with_files`])
/// - `serves`: the configuration serves the public directory
/// - `key <html_key>`: the value the build script gave `Generated::html_key`, before the references were known
///
/// Empty, so not there, on a site that does not use `assets/`.
pub const ASSETS_SECTION: &str = "hermet_assets";

/// Where a built Worker reads which kinds of files `asset_url!` names, in the data of its Wasm: this text, then `0` or `1`
/// for images, a space, and `0` or `1` for fonts. The commands that build the site write the digits after the compiler
/// ([`ASSETS_SECTION`]), and the Worker adds what they say to its policy ([`csp_with_files`]).
pub const ASSETS_POLICY_MARK: &str = "hermet asset_url! names images, fonts: ";

/// The Content-Security-Policy with the images or the fonts of the same site allowed, for the files that `asset_url!`
/// names. A directive that is there already is left as it is.
pub fn csp_with_files(csp: &str, images: bool, fonts: bool) -> String {
    let mut parts: Vec<&str> = csp.split("; ").collect();
    let name = |part: &str| part.split(' ').next().unwrap_or("").to_ascii_lowercase();
    // Where the build writes them: after connect-src, images first
    for (add, directive, policy, after) in [
        (images, "img-src", "img-src 'self'", &["connect-src"][..]),
        (
            fonts,
            "font-src",
            "font-src 'self'",
            &["img-src", "connect-src"][..],
        ),
    ] {
        if add && !parts.iter().any(|part| name(part) == directive) {
            let at = after
                .iter()
                .find_map(|before| parts.iter().position(|part| name(part) == *before));
            parts.insert(at.map_or(parts.len(), |at| at + 1), policy);
        }
    }
    parts.join("; ")
}

/// The environment variable with the file in which the render program of static generation writes the files of `assets/`
/// it named (`hermet::asset_url!`), one line each: the package's folder, the path in `assets/`, and the URL, separated
/// by tabs. Code compiled only for the build machine is not in the Worker's Wasm ([`ASSETS_SECTION`]).
pub const PRERENDER_ASSETS_ENV: &str = "HERMET_PRERENDER_ASSETS";

/// The environment variable with the file in which the render program of static generation writes where the site's image
/// routes are (`App::images`), one line for each width (`/photos/400/`, without the base path): a page generated at build
/// time names URLs there, and no file is there.
pub const PRERENDER_IMAGES_ENV: &str = "HERMET_PRERENDER_IMAGES";

/// The version of the check that [`MANIFEST_CHECK_PATH`] and [`MANIFEST_CHECK_SECTION`] are for. Version 1 was asked of
/// the entry point when it was named `Renderer` (Issue #318): a Worker that answers it has no `SharedRenderer` to ask.
pub const MANIFEST_CHECK_VERSION: u8 = 2;

/// Streaming SHA-256 (FIPS 180-4) using a fixed 64-byte internal block buffer and zero heap allocations.
#[derive(Clone)]
pub struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    /// Creates a new SHA-256 hasher initialized with the FIPS 180-4 initial hash value.
    pub fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = *state;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [
                t1.wrapping_add(t2),
                v[0],
                v[1],
                v[2],
                v[3].wrapping_add(t1),
                v[4],
                v[5],
                v[6],
            ];
        }
        for i in 0..8 {
            state[i] = state[i].wrapping_add(v[i]);
        }
    }

    /// Feeds `data` into the hasher without allocating.
    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = data.len().min(64 - self.buf_len);
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                Self::compress(&mut self.state, &self.buf);
                self.buf_len = 0;
            }
        }
        let chunks = data.chunks_exact(64);
        let remainder = chunks.remainder();
        for chunk in chunks {
            let block: &[u8; 64] = chunk.try_into().expect("chunks_exact(64) yields 64 bytes");
            Self::compress(&mut self.state, block);
        }
        if !remainder.is_empty() {
            self.buf[..remainder.len()].copy_from_slice(remainder);
            self.buf_len = remainder.len();
        }
    }

    /// Finishes the hash and returns the 32-byte SHA-256 digest.
    pub fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            self.buf[self.buf_len..64].fill(0);
            Self::compress(&mut self.state, &self.buf);
            self.buf_len = 0;
        }
        self.buf[self.buf_len..56].fill(0);
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        Self::compress(&mut self.state, &self.buf);
        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

/// SHA-256 (FIPS 180-4) computed in-place with zero heap allocations.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize()
}

/// Computes the SHA-256 digest of a reader using a fixed 32 KiB stack buffer.
pub fn sha256_reader<R: std::io::Read>(mut reader: R) -> std::io::Result<[u8; 32]> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 32 * 1024];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => return Ok(hasher.finalize()),
            Ok(n) => hasher.update(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

/// base64url without padding (RFC 4648, section 5): the form of a session ID, of a session key and of a cookie's MAC.
pub fn base64url(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(T[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(T[n as usize & 63] as char);
        }
    }
    out
}

/// HMAC-SHA256 (RFC 2104). The Gate makes and checks the MAC of a session cookie with it.
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&sha256(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0u8; 64];
    let mut opad = [0u8; 64];
    for i in 0..64 {
        ipad[i] = block[i] ^ 0x36;
        opad[i] = block[i] ^ 0x5c;
    }
    let mut inner = Sha256::new();
    inner.update(&ipad);
    inner.update(data);
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(&opad);
    outer.update(&inner_digest);
    outer.finalize()
}

/// What the names of the secrets that hold a site's session keys begin with: `HERMET_SESSION_KEY_<number>`. A
/// session cookie carries a MAC made with one of them and the number of that key. `hermet deploy` makes the first
/// key, and `hermet session-key` adds and removes keys; the site's configuration and `hermet secret put` are given
/// no name that begins so.
pub const SESSION_KEY_PREFIX: &str = "HERMET_SESSION_KEY_";

/// The largest number of a session key.
pub const SESSION_KEY_NUMBER_MAX: u32 = 9999;

/// The name of the secret that holds the session key of this number.
pub fn session_key_name(number: u32) -> String {
    format!("{SESSION_KEY_PREFIX}{number}")
}

/// The number in the name of a session key's secret: 1 to [`SESSION_KEY_NUMBER_MAX`], written without a sign and
/// without leading zeros (one name per number). `None` for any other name.
pub fn session_key_number(name: &str) -> Option<u32> {
    session_key_digits(name.strip_prefix(SESSION_KEY_PREFIX)?)
}

/// A key number as a cookie and a secret's name write it. `None` when the text is not the one form of a number.
pub fn session_key_digits(digits: &str) -> Option<u32> {
    if digits.is_empty()
        || digits.len() > 4
        || digits.starts_with('0')
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    digits
        .parse()
        .ok()
        .filter(|n| (1..=SESSION_KEY_NUMBER_MAX).contains(n))
}

/// A session key as the secret holds it: 32 random bytes as base64url (43 characters).
pub fn session_key_value(bytes: &[u8; 32]) -> String {
    base64url(bytes)
}

/// Whether a secret's value has the form of a session key ([`session_key_value`]). The Gate uses no other value as
/// a key: a short or empty one would make cookies that can be forged.
pub fn session_key_value_ok(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// The largest Content-Security-Policy header Hermet writes, in bytes.
pub const CSP_LIMIT: usize = 8 * 1024;

/// A module the render program made at build time, as the import map names it (Issue #125).
pub struct BuiltModule<'a> {
    /// The name a Client Island loads it by: `import("name")`
    pub name: &'a str,
    /// Its URL: `/assets/<name>.<hash>.js`
    pub path: &'a str,
    /// The base64 SHA-256 of its body
    pub integrity: &'a str,
}

/// The URL and the integrity of a module with this name and body, formed as the build forms them for a file in
/// `src/modules/`: `/assets/<name>.<first 16 hex digits of the SHA-256>.js`, and the base64 of the SHA-256.
pub fn module_asset(name: &str, body: &str) -> (String, String) {
    let digest = sha256(body.as_bytes());
    (
        format!("/assets/{name}.{}.js", &hex(&digest)[..16]),
        base64(&digest),
    )
}

/// The opening of the import map in a `<head>` the build wrote.
const IMPORT_MAP_OPEN: &str = "<script type=\"importmap\">";

/// `head` and `csp` as the build wrote them, with `modules` added to the import map (name → URL, and the URL's
/// integrity) and their hashes, and the new import map's, allowed in `script-src`. A head without an import map gets
/// one, before its first module script (a browser reads no import map after a module has started to load).
///
/// The import map is read in the one form the build writes (`{"imports":{…},"integrity":{…}}`); an error says so if it is not.
pub fn add_modules(
    head: &str,
    csp: &str,
    modules: &[BuiltModule],
) -> Result<(String, String), String> {
    if modules.is_empty() {
        return Ok((head.to_string(), csp.to_string()));
    }
    let imports: Vec<String> = modules
        .iter()
        .map(|m| format!("{:?}:{:?}", m.name, m.path))
        .collect();
    let integrity: Vec<String> = modules
        .iter()
        .map(|m| format!("{:?}:\"sha256-{}\"", m.path, m.integrity))
        .collect();
    let tokens: Vec<String> = modules
        .iter()
        .map(|m| format!("'sha256-{}'", m.integrity))
        .collect();
    extend_import_map(
        head,
        csp,
        &imports.join(","),
        &integrity.join(","),
        tokens,
        "",
        "the modules",
    )
}

/// [`add_modules`] and [`add_folder_script`]: `imports` and `integrity` (entries as the import map writes them, joined
/// with commas; `imports` can be empty) join the import map of `head`, or a new one. `after` is written right after
/// the import map. `script-src` loses the old import map's hash and gets the new one's and `tokens`.
fn extend_import_map(
    head: &str,
    csp: &str,
    imports: &str,
    integrity: &str,
    mut tokens: Vec<String>,
    after: &str,
    what: &str,
) -> Result<(String, String), String> {
    let allow = |map: &str| format!("'sha256-{}'", base64(&sha256(map.as_bytes())));
    let (head, old) = match head.find(IMPORT_MAP_OPEN) {
        Some(at) => {
            let from = at + IMPORT_MAP_OPEN.len();
            let end = from
                + head[from..]
                    .find("</script>")
                    .ok_or("the import map in the <head> is not closed")?;
            let map = &head[from..end];
            let odd = || {
                format!("the import map in the <head> is not in the form the build writes: {map}")
            };
            let rest = map.strip_prefix("{\"imports\":{").ok_or_else(odd)?;
            let middle = "},\"integrity\":{";
            let cut = rest.find(middle).ok_or_else(odd)?;
            let (had_imports, had_integrity) = (
                &rest[..cut],
                rest[cut + middle.len()..]
                    .strip_suffix("}}")
                    .ok_or_else(odd)?,
            );
            let both = |new: &str, had: &str| match (new.is_empty(), had.is_empty()) {
                (true, _) => had.to_string(),
                (false, true) => new.to_string(),
                (false, false) => format!("{had},{new}"),
            };
            let new = format!(
                "{{\"imports\":{{{}}},\"integrity\":{{{}}}}}",
                both(imports, had_imports),
                both(integrity, had_integrity)
            );
            tokens.insert(0, allow(&new));
            let close = end + "</script>".len();
            (
                format!("{}{new}</script>{after}{}", &head[..from], &head[close..]),
                Some(allow(map)),
            )
        }
        None => {
            let new = format!("{{\"imports\":{{{imports}}},\"integrity\":{{{integrity}}}}}");
            tokens.insert(0, allow(&new));
            let at = head.find("<script type=\"module\"").unwrap_or(head.len());
            (
                format!(
                    "{}{IMPORT_MAP_OPEN}{new}</script>{after}{}",
                    &head[..at],
                    &head[at..]
                ),
                None,
            )
        }
    };
    // script-src: the old import map's hash goes, the new one's and the modules' come
    Ok((head, allow_scripts(csp, &tokens, old.as_deref(), what)?))
}

/// `csp` with `tokens` added to `script-src`, and `'none'` and `drop` taken out of it. No other directive changes.
fn allow_scripts(
    csp: &str,
    tokens: &[String],
    drop: Option<&str>,
    what: &str,
) -> Result<String, String> {
    let mut found = false;
    let directives: Vec<String> = csp
        .split(';')
        .map(|d| {
            let mut words: Vec<&str> = d.split_ascii_whitespace().collect();
            if words.first() != Some(&"script-src") {
                return d.trim().to_string();
            }
            found = true;
            words.retain(|w| *w != "'none'" && Some(*w) != drop);
            words.extend(tokens.iter().map(String::as_str));
            words.join(" ")
        })
        .collect();
    if !found {
        return Err(format!(
            "the Content-Security-Policy has no script-src to allow {what} in"
        ));
    }
    Ok(directives.join("; "))
}

/// The URL and the integrity of the file the JS of a folder's `layout.html` is served as: `/assets/hermet/markdown.<hash>.js`,
/// named by its contents, so two folders with the same `<script>` share one file. `/assets/hermet/` holds what Hermet
/// names itself: no file of a site is written there, so a Client Island or a module of the site can be named `markdown`.
pub fn folder_script_asset(js: &str) -> (String, String) {
    let digest = sha256(js.as_bytes());
    (
        format!("/assets/hermet/markdown.{}.js", &hex(&digest)[..16]),
        base64(&digest),
    )
}

/// `head` and `csp` as the build wrote them, for the pages of one folder whose `layout.html` has a `<script>`: the JS
/// is a file (`path`, with its `integrity`: [`folder_script_asset`]), and the policy allows it by its hash. Nothing
/// else of the policy changes: `script-src` gets hashes alone.
/// - `loader` is `None` for JS that is loaded with the page: its `<script type="module">` is the last element of the
///   head, in the one form of a Client Island's ([`module_script`]), so [`drop_unused_scripts`] finds it.
/// - `loader` is the inline script that loads the JS later (`load`; `client::loader`, with this file alone). The file's
///   integrity joins the import map of the page, as for a Client Island of the site that is loaded later: the page
///   still has one import map, the site's one with one more entry, or a new one. The loader is written right after
///   it, beside the site's own loader if the site has one: each loader holds its own files and elements, and an
///   element is named by one `<script>` on a page, so neither loads the other's file.
pub fn add_folder_script(
    head: &str,
    csp: &str,
    path: &str,
    integrity: &str,
    loader: Option<&str>,
) -> Result<(String, String), String> {
    let file = format!("'sha256-{integrity}'");
    match loader {
        None => Ok((
            format!("{head}{}", module_script(path, integrity)),
            allow_scripts(csp, &[file], None, "the JS")?,
        )),
        Some(loader) => {
            if loader.contains("</") {
                return Err(
                    "the loader holds the text </, which cannot be written inside <script>"
                        .to_string(),
                );
            }
            let tokens = vec![
                file,
                format!("'sha256-{}'", base64(&sha256(loader.as_bytes()))),
            ];
            extend_import_map(
                head,
                csp,
                "",
                &format!("{path:?}:\"sha256-{integrity}\""),
                tokens,
                &format!("<script>{loader}</script>"),
                "the JS",
            )
        }
    }
}

/// Where the CSS of one folder of pages goes in a `<head>` the build wrote: before the site's own CSS (its `<style>`, or
/// the `<link>` of its CSS file or of its font CSS), so that the order of layers the folder's CSS declares is the first
/// one a browser reads. In a head without CSS, the start.
fn folder_css_position(head: &str) -> usize {
    let mut at = 0;
    while at < head.len() {
        let rest = &head[at..];
        if rest.starts_with("<style") {
            return at;
        }
        // The elements a head of the build holds, each skipped whole: what is inside a <script> is not read as tags
        let skip = if rest.starts_with("<script") {
            rest.find("</script>").map(|end| end + "</script>".len())
        } else if rest.starts_with("<noscript>") {
            rest.find("</noscript>")
                .map(|end| end + "</noscript>".len())
        } else if rest.starts_with("<link ") {
            let end = rest.find('>').map(|end| end + 1);
            let tag = &rest[..end.unwrap_or(rest.len())];
            if tag.contains("rel=\"stylesheet\"") || tag.contains("as=\"style\"") {
                return at;
            }
            end
        } else {
            None
        };
        match skip {
            Some(len) => at += len,
            None => return 0,
        }
    }
    0
}

/// Whether the site's own CSS is a file the pages link to (`css = "external"` in the site's Cargo.toml, on a site that
/// has CSS), read from a `<head>` the build wrote: the `<link>` of `/assets/site.<hash>.css`, with its integrity.
/// `style-src` then has `'self'`.
pub fn site_css_is_file(head: &str, base_path: &str) -> bool {
    head.match_indices(&format!(
        "<link rel=\"stylesheet\" href=\"{base_path}/assets/site."
    ))
    .any(|(at, _)| {
        head[at..]
            .find('>')
            .is_some_and(|end| head[at..at + end].contains(" integrity=\"sha256-"))
    })
}

/// The URL and the integrity of the file the CSS of one folder of pages is served as, on a site whose own CSS is a
/// file ([`site_css_is_file`]): `/assets/markdown.<hash>.css`, named by its contents.
pub fn folder_css_asset(css: &str) -> (String, String) {
    let digest = sha256(css.as_bytes());
    (
        format!("/assets/markdown.{}.css", &hex(&digest)[..16]),
        base64(&digest),
    )
}

/// `head` and `csp` as the build wrote them, for the pages of one folder that has CSS of its own (`css`): the CSS is
/// added to the head before the site's own CSS, and the policy allows it. Nothing else of the policy changes, and
/// `style-src` gets no `'self'` it did not have.
/// - On a site whose own CSS is a file ([`site_css_is_file`]), the folder's CSS is a file too: a `<link>` with its
///   integrity, allowed by the `'self'` that is there. The last value says so, with the path to write the file at (without
///   `base_path`, the site's, which the `<link>` has).
/// - On every other site it is a `<style>`, and its hash is added to `style-src`.
pub fn add_folder_css(
    head: &str,
    csp: &str,
    css: &str,
    base_path: &str,
) -> Result<(String, String, Option<String>), String> {
    if css.to_ascii_lowercase().contains("</style") {
        return Err(
            "the CSS holds the text </style, which cannot be written inside <style>".to_string(),
        );
    }
    let at = folder_css_position(head);
    let style_src = csp
        .split(';')
        .map(|d| d.split_ascii_whitespace().collect::<Vec<&str>>())
        .find(|words| words.first() == Some(&"style-src"));
    if site_css_is_file(head, base_path)
        && style_src
            .as_ref()
            .is_some_and(|words| words.contains(&"'self'"))
    {
        let (path, integrity) = folder_css_asset(css);
        let head = format!(
            "{}<link rel=\"stylesheet\" href=\"{base_path}{path}\" integrity=\"sha256-{integrity}\">{}",
            &head[..at],
            &head[at..]
        );
        return Ok((head, csp.to_string(), Some(path)));
    }
    let head = format!("{}<style>{css}</style>{}", &head[..at], &head[at..]);
    let token = format!("'sha256-{}'", base64(&sha256(css.as_bytes())));
    let mut found = false;
    let directives: Vec<String> = csp
        .split(';')
        .map(|d| {
            let mut words: Vec<&str> = d.split_ascii_whitespace().collect();
            if words.first() != Some(&"style-src") {
                return d.trim().to_string();
            }
            found = true;
            words.retain(|w| *w != "'none'");
            if !words.contains(&token.as_str()) {
                words.push(&token);
            }
            words.join(" ")
        })
        .collect();
    if !found {
        return Err("the Content-Security-Policy has no style-src to allow the CSS in".to_string());
    }
    Ok((head, directives.join("; "), None))
}

#[cfg(test)]
mod tests {
    /// The CSS of one folder of pages joins the head before the site's own CSS, and the policy allows it without
    /// gaining 'self' (Issue #347)
    #[test]
    fn the_css_of_a_folder_joins_the_head_and_the_policy() {
        use super::{add_folder_css, base64, folder_css_asset, sha256};
        let css = "@layer markdown {\nh1{color:green}\n}\n";
        let hash = format!("'sha256-{}'", base64(&sha256(css.as_bytes())));
        let rest = "default-src 'none'; script-src 'sha256-P='";
        // A site with CSS in its pages: before the site's <style>, after the script that comes first
        let head = "<script>patch('<style>')</script><style>@layer global, layout, components, pages;</style><script type=\"module\" src=\"/assets/a.1.js\" integrity=\"sha256-A=\"></script>";
        let (new, csp, file) = add_folder_css(
            head,
            &format!("{rest}; style-src 'sha256-S='; base-uri 'none'"),
            css,
            "",
        )
        .unwrap();
        assert_eq!(
            new,
            head.replacen(
                "</script><style>",
                &format!("</script><style>{css}</style><style>"),
                1
            )
        );
        assert_eq!(
            csp,
            format!("{rest}; style-src 'sha256-S=' {hash}; base-uri 'none'")
        );
        assert_eq!(file, None);
        // A site without CSS: at the start, and 'none' goes
        let (new, csp, _) = add_folder_css(
            "<script>patch()</script>",
            &format!("{rest}; style-src 'none'"),
            css,
            "",
        )
        .unwrap();
        assert_eq!(new, format!("<style>{css}</style><script>patch()</script>"));
        assert_eq!(csp, format!("{rest}; style-src {hash}"));
        let (new, csp, _) =
            add_folder_css("", "default-src 'none'; style-src 'none'", css, "").unwrap();
        assert_eq!(
            (new, csp),
            (
                format!("<style>{css}</style>"),
                format!("default-src 'none'; style-src {hash}")
            )
        );
        // The font CSS in a file of its own (style-src has 'self') with the site's CSS in the pages: a <style> still,
        // before the font's <link>
        let fonts = "<link rel=\"stylesheet\" href=\"/assets/fonts.1.css\"><style>a{}</style>";
        let (new, csp, file) =
            add_folder_css(fonts, "style-src 'self' 'sha256-S='", css, "").unwrap();
        assert_eq!(
            (new, csp, file),
            (
                format!("<style>{css}</style>{fonts}"),
                format!("style-src 'self' 'sha256-S=' {hash}"),
                None
            )
        );
        // The site's CSS in a file (css = "external"): the folder's CSS is a file too, and the policy stays as it is
        let external = "<script>patch()</script><link rel=\"stylesheet\" href=\"/assets/site.0123456789abcdef.css\" integrity=\"sha256-S=\">";
        let (path, integrity) = folder_css_asset(css);
        assert!(
            path.starts_with("/assets/markdown.")
                && path.ends_with(".css")
                && path.len() == "/assets/markdown..css".len() + 16,
            "{path}"
        );
        let (new, csp, file) = add_folder_css(external, "style-src 'self'", css, "").unwrap();
        assert_eq!(new, external.replacen("<link", &format!("<link rel=\"stylesheet\" href=\"{path}\" integrity=\"sha256-{integrity}\"><link"), 1));
        assert_eq!((csp.as_str(), file), ("style-src 'self'", Some(path)));
        // Without 'self' in the policy, never a file
        assert_eq!(
            add_folder_css(external, "style-src 'sha256-S='", css, "")
                .unwrap()
                .2,
            None
        );
        // What cannot be written, and a policy with nowhere to allow it
        assert!(add_folder_css("", "style-src 'none'", "a{} </STYLE>", "")
            .unwrap_err()
            .contains("</style"));
        assert!(add_folder_css("", "default-src 'none'", css, "")
            .unwrap_err()
            .contains("no style-src"));
    }

    /// The JS of a folder's layout.html joins the head and the policy of that folder's pages (Issue #350): with the
    /// page, a module script and its hash; later (load), the site's import map with one more integrity, a loader of its
    /// own beside the site's, and their hashes. Nothing else of the policy changes
    #[test]
    fn the_script_of_a_folder_joins_the_head_and_the_policy() {
        use super::{
            add_folder_script, base64, drop_unused_scripts, folder_script_asset, module_script,
            sha256, ElementScript,
        };
        let hash = |text: &str| format!("'sha256-{}'", base64(&sha256(text.as_bytes())));
        let js = "customElements.define(\"x-fold\", class extends HTMLElement {});\n";
        let (path, integrity) = folder_script_asset(js);
        assert!(
            path.starts_with("/assets/hermet/markdown.")
                && path.ends_with(".js")
                && path.len() == "/assets/hermet/markdown..js".len() + 16,
            "{path}"
        );
        assert_eq!(integrity, base64(&sha256(js.as_bytes())));
        // The same JS is the same file, and other JS is another
        assert_eq!(folder_script_asset(js).0, path);
        assert_ne!(folder_script_asset("other()").0, path);
        let rest = "default-src 'none'; style-src 'sha256-S='; trusted-types 'none'";

        // Loaded with the page, on a site without JS: 'none' goes, the hash of the file comes
        let (head, csp) = add_folder_script(
            "<style>a{}</style>",
            &format!("script-src 'none'; {rest}"),
            &path,
            &integrity,
            None,
        )
        .unwrap();
        assert_eq!(
            head,
            format!("<style>a{{}}</style>{}", module_script(&path, &integrity))
        );
        assert_eq!(csp, format!("script-src 'sha256-{integrity}'; {rest}"));
        // On a site with JS: after the site's scripts, and the site's hashes stay. The tag is the one a page without
        // the element loses (for)
        let site = "<script type=\"importmap\">{\"imports\":{\"chart\":\"/assets/chart.1.js\"},\"integrity\":{\"/assets/chart.1.js\":\"sha256-CCC=\"}}</script><script type=\"module\" src=\"/assets/menu.2.js\" integrity=\"sha256-MMM=\"></script>";
        let map = &site["<script type=\"importmap\">".len()..site.find("</script>").unwrap()];
        let policy = format!(
            "script-src {} 'sha256-CCC=' 'sha256-MMM='; {rest}",
            hash(map)
        );
        let (head, csp) = add_folder_script(site, &policy, &path, &integrity, None).unwrap();
        assert_eq!(head, format!("{site}{}", module_script(&path, &integrity)));
        assert_eq!(
            csp,
            format!(
                "script-src {} 'sha256-CCC=' 'sha256-MMM=' 'sha256-{integrity}'; {rest}",
                hash(map)
            )
        );
        let page = format!("<html><head>{head}</head><body><p>no element</p></body></html>");
        let scripts = [ElementScript {
            elements: &["x-fold"],
            src: &path,
            integrity: &integrity,
        }];
        assert_eq!(
            drop_unused_scripts(&page, &head, &scripts),
            format!("<html><head>{site}</head><body><p>no element</p></body></html>")
        );

        // Loaded later: the site's import map gets the file's integrity (one import map), the loader is right after
        // it, and the policy has the new map's hash in place of the old one's, the file's and the loader's
        let loader = "(()=>{/* the loader of the folder */})()";
        let (head, csp) =
            add_folder_script(site, &policy, &path, &integrity, Some(loader)).unwrap();
        let new_map = format!("{{\"imports\":{{\"chart\":\"/assets/chart.1.js\"}},\"integrity\":{{\"/assets/chart.1.js\":\"sha256-CCC=\",\"{path}\":\"sha256-{integrity}\"}}}}");
        assert_eq!(head, format!("<script type=\"importmap\">{new_map}</script><script>{loader}</script><script type=\"module\" src=\"/assets/menu.2.js\" integrity=\"sha256-MMM=\"></script>"));
        assert_eq!(head.matches("importmap").count(), 1);
        assert_eq!(
            csp,
            format!(
                "script-src 'sha256-CCC=' 'sha256-MMM=' {} 'sha256-{integrity}' {}; {rest}",
                hash(&new_map),
                hash(loader)
            )
        );
        assert!(!head.contains(&module_script(&path, &integrity)));
        // A site with a loader of its own keeps it, after the folder's
        let with_loader = site.replacen(
            "</script>",
            "</script><script>(()=>{/* the site's */})()</script>",
            1,
        );
        let (head, _) =
            add_folder_script(&with_loader, &policy, &path, &integrity, Some(loader)).unwrap();
        assert!(head.contains(&format!("</script><script>{loader}</script><script>(()=>{{/* the site's */}})()</script><script type=\"module\"")), "{head}");
        // A site without an import map gets one, before its first module script, or at the end of a head without one
        let (head, csp) = add_folder_script(
            "<style>a{}</style><script type=\"module\" src=\"/assets/x.js\"></script>",
            &format!("script-src 'sha256-X='; {rest}"),
            &path,
            &integrity,
            Some(loader),
        )
        .unwrap();
        let only =
            format!("{{\"imports\":{{}},\"integrity\":{{\"{path}\":\"sha256-{integrity}\"}}}}");
        assert_eq!(head, format!("<style>a{{}}</style><script type=\"importmap\">{only}</script><script>{loader}</script><script type=\"module\" src=\"/assets/x.js\"></script>"));
        assert_eq!(
            csp,
            format!(
                "script-src 'sha256-X=' {} 'sha256-{integrity}' {}; {rest}",
                hash(&only),
                hash(loader)
            )
        );
        let (head, csp) = add_folder_script(
            "",
            &format!("script-src 'none'; {rest}"),
            &path,
            &integrity,
            Some(loader),
        )
        .unwrap();
        assert_eq!(
            head,
            format!("<script type=\"importmap\">{only}</script><script>{loader}</script>")
        );
        assert_eq!(
            csp,
            format!(
                "script-src {} 'sha256-{integrity}' {}; {rest}",
                hash(&only),
                hash(loader)
            )
        );

        assert!(
            add_folder_script("", "default-src 'none'", &path, &integrity, None)
                .unwrap_err()
                .contains("no script-src")
        );
        assert!(add_folder_script(
            "",
            "script-src 'none'",
            &path,
            &integrity,
            Some("a</script>")
        )
        .unwrap_err()
        .contains("</"));
    }

    /// Modules made at build time join the import map and the policy the build wrote (Issue #125)
    /// Every placeholder comes with the position of its `{` in the source, in the order of the parts: text, an
    /// attribute value, a URL attribute, the content of `<title>`, and `{hermet:head}`. The same text in a comment or in
    /// a `<script>` is not a placeholder, and has no position.
    #[test]
    fn placeholders_come_with_their_position_in_the_source() {
        let src = "<!-- {text} -->\n<head><title>T {title}</title>{hermet:head}<script>const a = `{text}`;</script></head>\n<a href=\"{url}\" class=\"x {kind}\">{text}</a >\n<p>{text}</p>";
        let (parts, offsets) = parse_template_with_offsets(src).unwrap();
        let named: Vec<&str> = parts
            .iter()
            .filter_map(|part| match part {
                Part::Text(f)
                | Part::Attr(f)
                | Part::Url(f)
                | Part::SrcsetUrl(f)
                | Part::Srcset(f) => Some(f.as_str()),
                Part::Head => Some("hermet:head"),
                Part::BasePath => Some("(base path)"),
                Part::PageLang => Some("hermet:lang"),
                Part::PageDir => Some("hermet:dir"),
                Part::LangField => Some("hermet:lang-field"),
                Part::Lit(_) => None,
            })
            .collect();
        assert_eq!(
            named,
            ["title", "hermet:head", "url", "kind", "text", "text"]
        );
        assert_eq!(offsets.len(), named.len());
        for (name, at) in named.iter().zip(&offsets) {
            assert!(
                src[*at..].starts_with(&format!("{{{name}}}")),
                "{name} at {at}"
            );
        }
        // The two {text} are the ones in <a> and <p>: neither is the comment's on line 1 or the script's on line 2
        let lines: Vec<usize> = offsets
            .iter()
            .map(|at| src[..*at].matches('\n').count() + 1)
            .collect();
        assert_eq!(lines, [2, 2, 3, 3, 3, 4]);
        assert_eq!(parse_template(src).unwrap(), parts);
    }

    #[test]
    fn built_modules_join_the_import_map_and_the_policy() {
        use super::{add_modules, base64, module_asset, sha256, BuiltModule};
        let allow = |s: &str| format!("'sha256-{}'", base64(&sha256(s.as_bytes())));
        let (path, integrity) = module_asset("search-index", "export const pages = [];");
        assert!(
            path.starts_with("/assets/search-index.")
                && path.ends_with(".js")
                && path.len() == "/assets/search-index..js".len() + 16,
            "{path}"
        );
        let m = [BuiltModule {
            name: "search-index",
            path: &path,
            integrity: &integrity,
        }];
        let policy = |script: &str| {
            format!(
                "default-src 'none'; script-src {script}; style-src 'none'; trusted-types 'none'"
            )
        };
        // A head with an import map: the entries are added after the ones it has, and the map's hash is exchanged
        let old = "{\"imports\":{\"uplot\":\"/assets/uplot.0123456789abcdef.js\"},\"integrity\":{\"/assets/uplot.0123456789abcdef.js\":\"sha256-AAAA\"}}";
        let head = format!("<style>a{{}}</style><script type=\"importmap\">{old}</script><script type=\"module\" src=\"/assets/x.js\"></script>");
        let (new_head, csp) = add_modules(
            &head,
            &policy(&format!("{} 'sha256-AAAA' 'sha256-X'", allow(old))),
            &m,
        )
        .unwrap();
        let new = format!("{{\"imports\":{{\"uplot\":\"/assets/uplot.0123456789abcdef.js\",\"search-index\":\"{path}\"}},\"integrity\":{{\"/assets/uplot.0123456789abcdef.js\":\"sha256-AAAA\",\"{path}\":\"sha256-{integrity}\"}}}}");
        assert_eq!(new_head, format!("<style>a{{}}</style><script type=\"importmap\">{new}</script><script type=\"module\" src=\"/assets/x.js\"></script>"));
        assert_eq!(
            csp,
            policy(&format!(
                "'sha256-AAAA' 'sha256-X' {} 'sha256-{integrity}'",
                allow(&new)
            ))
        );
        // An import map with Client Island JS loaded later only (no imports yet)
        let later = "{\"imports\":{},\"integrity\":{\"/assets/c.js\":\"sha256-C\"}}";
        let (h, _) = add_modules(
            &format!("<script type=\"importmap\">{later}</script>"),
            &policy(&allow(later)),
            &m,
        )
        .unwrap();
        assert!(h.contains(&format!("{{\"imports\":{{\"search-index\":\"{path}\"}},\"integrity\":{{\"/assets/c.js\":\"sha256-C\",\"{path}\"")), "{h}");
        // No import map: one is written before the first module script; without any script, at the end ('none' goes)
        let only = format!("{{\"imports\":{{\"search-index\":\"{path}\"}},\"integrity\":{{\"{path}\":\"sha256-{integrity}\"}}}}");
        let (h, csp) = add_modules(
            "<style>a{}</style><script type=\"module\" src=\"/assets/x.js\"></script>",
            &policy("'sha256-X'"),
            &m,
        )
        .unwrap();
        assert_eq!(h, format!("<style>a{{}}</style><script type=\"importmap\">{only}</script><script type=\"module\" src=\"/assets/x.js\"></script>"));
        assert_eq!(
            csp,
            policy(&format!("'sha256-X' {} 'sha256-{integrity}'", allow(&only)))
        );
        let (h, csp) = add_modules("<style>a{}</style>", &policy("'none'"), &m).unwrap();
        assert_eq!(
            h,
            format!("<style>a{{}}</style><script type=\"importmap\">{only}</script>")
        );
        assert_eq!(
            csp,
            policy(&format!("{} 'sha256-{integrity}'", allow(&only)))
        );
        // Nothing to add: unchanged. A map in another form, or a policy without script-src, is an error
        assert_eq!(
            add_modules("<b>", "x", &[]).unwrap(),
            ("<b>".to_string(), "x".to_string())
        );
        assert!(add_modules(
            "<script type=\"importmap\">{}</script>",
            &policy("'none'"),
            &m
        )
        .unwrap_err()
        .contains("not in the form"));
        assert!(add_modules("", "default-src 'none'", &m)
            .unwrap_err()
            .contains("no script-src"));
    }

    /// The languages of a page are written at the end of `<head>`, in the order given, with their values escaped; a head
    /// that lists them already is left alone, and a link that only looks like one (a feed, a comment, a template) is not one
    #[test]
    fn the_languages_of_a_page_are_written_once() {
        use super::insert_alternates;
        let links = [
            ("en", "https://example.com/a&b"),
            ("x-default", "https://example.com/\""),
        ];
        let written = "<link rel=\"alternate\" hreflang=\"en\" href=\"https://example.com/a&amp;b\"><link rel=\"alternate\" hreflang=\"x-default\" href=\"https://example.com/&quot;\">";
        for head in [
            "",
            "<link rel=\"alternate\" type=\"application/rss+xml\" href=\"/feed.xml\">",
            "<!-- <link rel=\"alternate\" hreflang=\"fr\" href=\"/fr\"> </head> -->",
            "<link rel=\"license\" hreflang=\"fr\" href=\"/fr\">",
        ] {
            assert_eq!(
                insert_alternates(
                    &format!("<html><head>{head}</head><body></body></html>"),
                    &links
                ),
                Ok(Some(format!(
                    "<html><head>{head}{written}</head><body></body></html>"
                )))
            );
        }
        for own in [
            "<link rel=\"alternate\" hreflang=\"fr\" href=\"/fr\">",
            "<LINK HREFLANG=fr REL='nofollow Alternate' href=/fr>",
        ] {
            assert_eq!(
                insert_alternates(
                    &format!("<html><head>{own}</head><body></body></html>"),
                    &links
                ),
                Ok(None),
                "{own}"
            );
        }
        // A link in the body is not in the head
        assert!(insert_alternates("<html><head></head><body><a hreflang=\"fr\" rel=\"alternate\" href=\"/fr\">fr</a></body></html>", &links).unwrap().is_some());
        assert!(insert_alternates("<html><body></body></html>", &links)
            .unwrap_err()
            .contains("no <head>"));
    }

    /// A JSON-LD data block (`Markup::json_ld` in hermet; Issue #145) in a rendered page: what the Shared Renderer does to a
    /// page before it returns it leaves the block as it is, in the head and in the body, and what the block says is
    /// not read as the page's own tags.
    #[test]
    fn a_json_ld_data_block_stays_as_written_in_a_rendered_page() {
        use super::{
            check_rendered_html, drop_unused_scripts, insert_canonical, module_script,
            ElementScript,
        };
        let chart = ElementScript {
            elements: &["x-chart"],
            src: "/assets/chart.1.js",
            integrity: "AAA=",
        };
        let head = format!(
            "{}{}",
            module_script("/assets/always.3.js", "CCC="),
            chart.head_tag()
        );
        // As Markup::json_ld writes it: < > & are \uXXXX. The values name a placeholder, an element with a script, a
        // link and the ends of the head and of the body
        let block = r#"<script type="application/ld+json">{"name":"\u003cx-chart\u003e \u003c/head\u003e \u003c/body\u003e \u003clink rel=\"canonical\"\u003e data-island=\"cart\""}</script>"#;
        let page = format!("<!doctype html><html><head><title>t</title>{head}{block}</head><body><p>a</p>{block}<p data-island=\"who\">b</p></body></html>");
        // Placeholders and the Hermet head are read from the page, not from the block
        let cut = check_rendered_html(&page, &["who"], &head).unwrap();
        assert!(cut.ends_with("<p data-island=\"who\">b</p>"), "{cut}");
        // The page has no <x-chart> (the block's text is not one): its script is taken out, and both blocks stay
        let trimmed = drop_unused_scripts(cut, &head, &[chart]);
        assert!(
            !trimmed.contains("/assets/chart.1.js") && trimmed.matches(block).count() == 2,
            "{trimmed}"
        );
        // The canonical link is written at the head's own end, and the link the block names is not the page's
        let out = insert_canonical(&trimmed, "https://example.com/a").unwrap();
        assert!(
            out.contains(&format!(
                "{block}<link rel=\"canonical\" href=\"https://example.com/a\"></head><body>"
            )) && out.matches(block).count() == 2,
            "{out}"
        );
    }

    /// A page's <head> keeps the scripts of the elements the page has, and loses the others (Issue #53)
    #[test]
    fn scripts_follow_the_elements_of_the_page() {
        use super::{
            check_rendered_html, drop_unused_scripts, fragment_scripts, module_script,
            ElementScript,
        };
        let chart = ElementScript {
            elements: &["x-chart"],
            src: "/assets/chart.1.js",
            integrity: "AAA=",
        };
        let menu = ElementScript {
            elements: &["x-menu", "x-menu-item"],
            src: "/assets/menu.2.js",
            integrity: "BBB=",
        };
        let always = module_script("/assets/always.3.js", "CCC=");
        let head = format!(
            "<style>p{{}}</style>{always}{}{}",
            chart.head_tag(),
            menu.head_tag()
        );
        let page = |body: &str| {
            format!("<!doctype html><html><head><title>x-chart</title>{head}</head><body>{body}")
        };
        let scripts = [chart, menu];
        let trimmed = |body: &str| {
            let html = page(body);
            let out = drop_unused_scripts(&html, &head, &scripts);
            // Only the head changed, and what is left of it is where the full head was
            assert!(
                out.starts_with(
                    "<!doctype html><html><head><title>x-chart</title><style>p{}</style>"
                ) && out.ends_with(&format!("</head><body>{body}")),
                "{out}"
            );
            // The script that names no element stays on every page
            assert!(out.contains(&always), "{out}");
            (
                out.contains("/assets/chart.1.js"),
                out.contains("/assets/menu.2.js"),
            )
        };
        assert_eq!(trimmed("<p>plain</p>"), (false, false));
        assert_eq!(trimmed("<x-chart data-x=\"1\"></x-chart>"), (true, false));
        assert_eq!(trimmed("<X-Chart></X-Chart>"), (true, false));
        assert_eq!(
            trimmed("<ul><x-menu-item>a</x-menu-item></ul>"),
            (false, true)
        );
        assert_eq!(
            trimmed("<x-chart></x-chart><x-menu></x-menu>"),
            (true, true)
        );
        // In a <template> (cloned by a Client Island, or a declarative shadow root): the page has it
        assert_eq!(
            trimmed("<template><x-chart></x-chart></template>"),
            (true, false)
        );
        assert_eq!(
            trimmed(
                "<x-card><template shadowrootmode=\"open\"><x-menu></x-menu></template></x-card>"
            ),
            (false, true)
        );
        // Not elements: a longer name, text, an attribute value, a comment, the title in <head>
        assert_eq!(
            trimmed("<x-chart-legend></x-chart-legend><x-menus></x-menus>"),
            (false, false)
        );
        assert_eq!(
            trimmed("<p>&lt;x-chart&gt; <a title=\"<x-menu>\">x</a></p><!-- <x-chart> -->"),
            (false, false)
        );
        // The trimmed page still passes the Shared Renderer's check with the head it now has
        let html = page("<x-chart></x-chart>");
        let out = drop_unused_scripts(&html, &head, &scripts);
        let now = head.replacen(&menu.head_tag(), "", 1);
        assert!(check_rendered_html(&out, &[], &now).is_ok());
        // A site that declares none: the page as it is
        assert_eq!(drop_unused_scripts(&html, &head, &[]), html);

        // The same choice for a finished page, from the list static generation is given (Issue #75): the same result as
        // drop_unused_scripts for every body above, and None when nothing is taken out
        use super::{drop_listed_scripts, page_scripts_list};
        let list = page_scripts_list(&scripts);
        assert_eq!(
            list,
            "/assets/chart.1.js\tAAA=\tx-chart\n/assets/menu.2.js\tBBB=\tx-menu x-menu-item\n"
        );
        for body in [
            "<p>plain</p>",
            "<x-chart data-x=\"1\"></x-chart>",
            "<ul><x-menu-item>a</x-menu-item></ul>",
            "<template><x-chart></x-chart></template>",
            "<p>&lt;x-chart&gt;</p><!-- <x-menu> -->",
        ] {
            let html = page(body);
            assert_eq!(
                drop_listed_scripts(&html, &list).unwrap(),
                drop_unused_scripts(&html, &head, &scripts),
                "{body}"
            );
        }
        let both = page("<x-chart></x-chart><x-menu></x-menu>");
        assert_eq!(drop_listed_scripts(&both, &list), None);
        assert_eq!(drop_listed_scripts(&both, ""), None);
        // A page whose head no longer has the tag (taken out before) is left as it is; a line that is not three fields is skipped
        let trimmed_once = drop_listed_scripts(&page("<p>plain</p>"), &list).unwrap();
        assert_eq!(drop_listed_scripts(&trimmed_once, &list), None);
        assert_eq!(drop_listed_scripts(&both, "broken line\n"), None);

        // A page of a folder of Markdown can have a script beside the site's (Issue #350): its line is for that page
        use super::{page_scripts_lines, ScriptsList};
        let fold = ElementScript {
            elements: &["x-fold", "x-more"],
            src: "/assets/hermet/markdown.3.js",
            integrity: "CCC=",
        };
        assert_eq!(
            page_scripts_lines("blog/a/index.html", &[fold]),
            "page\tblog/a/index.html\t/assets/hermet/markdown.3.js\tCCC=\tx-fold x-more\n"
        );
        assert_eq!(page_scripts_lines("blog/a/index.html", &[]), "");
        let folder_head = format!("{head}{}", fold.head_tag());
        let folder_page = |body: &str| {
            format!("<!doctype html><html><head>{folder_head}</head><body>{body}</body></html>")
        };
        // Two folders with the same JS share the file. The pages of blog/ load it for an element (for="x-fold"); the
        // pages of docs/ load it always (no for), and have no line. The lines are in the order the pages were written:
        // either order gives the same pages
        let blog = page_scripts_lines("blog/a/index.html", &[fold]);
        for listed in [format!("{list}{blog}"), format!("{blog}{list}")] {
            let read = ScriptsList::read(&listed);
            // With its element, a page of blog/ keeps the folder's script (and loses the site's, whose elements it does not have)
            let kept = read
                .drop_unused("blog/a/index.html", &folder_page("<x-more></x-more>"))
                .unwrap();
            assert!(
                kept.contains(&fold.head_tag()) && !kept.contains("/assets/chart.1.js"),
                "{kept}"
            );
            // Without it, the page of blog/ loses the script, and the page of docs/ keeps it
            let plain = folder_page("<p>plain</p>");
            assert!(!read
                .drop_unused("blog/a/index.html", &plain)
                .unwrap()
                .contains("/assets/hermet/"));
            let docs = read.drop_unused("docs/index.html", &plain).unwrap();
            assert!(
                docs.contains(&fold.head_tag())
                    && !docs.contains("/assets/chart.1.js")
                    && !docs.contains("/assets/menu.2.js"),
                "{docs}"
            );
            // A page of the site is read as before these lines
            assert_eq!(
                read.drop_unused("index.html", &page("<p>plain</p>")),
                drop_listed_scripts(&page("<p>plain</p>"), &list)
            );
            assert_eq!(read.drop_unused("index.html", &both), None);
        }
        // A list without lines for the site: the folder's page alone has something to lose
        let read = ScriptsList::read(&blog);
        assert_eq!(
            read.drop_unused("docs/index.html", &folder_page("<p>plain</p>")),
            None
        );
        assert!(read
            .drop_unused("blog/a/index.html", &folder_page("<p>plain</p>"))
            .unwrap()
            .contains("/assets/chart.1.js"));
        // A line for a page is not a line for every page, and one without its fields is skipped
        assert_eq!(
            drop_listed_scripts(&folder_page("<p>plain</p>"), &blog),
            None
        );
        assert_eq!(
            ScriptsList::read("page\tblog/a/index.html\n")
                .drop_unused("blog/a/index.html", &folder_page("<p>plain</p>")),
            None
        );

        // A Server Island's fragment brings the scripts of its elements, async
        assert_eq!(fragment_scripts("<p>3 items</p>", &scripts), "");
        assert_eq!(fragment_scripts("<x-menu><a href=\"/\">x</a></x-menu>", &scripts), "<script type=\"module\" async src=\"/assets/menu.2.js\" integrity=\"sha256-BBB=\"></script>");
        assert_eq!(
            fragment_scripts("<x-menu></x-menu><x-chart></x-chart>", &scripts),
            format!("{}{}", chart.late_tag(), menu.late_tag())
        );
        assert_eq!(fragment_scripts("<x-menu></x-menu>", &[]), "");

        // Edge cases: mixed-case tags, <script>/<style> bodies, quoted & unquoted attributes, comments,
        // <template> shadow roots, EOF-truncated tags, multiple dropped scripts, and duplicate script lines
        let extra = ElementScript {
            elements: &["x-modal", "x-dialog"],
            src: "/assets/modal.4.js",
            integrity: "DDD=",
        };
        let three_scripts = [chart, menu, extra];
        let three_head = format!(
            "<style>p{{}}</style>{always}{}{}{}",
            extra.head_tag(),
            chart.head_tag(),
            menu.head_tag()
        );
        let three_list = page_scripts_list(&three_scripts);
        let three_scripts_list = ScriptsList::read(&three_list);
        let three_page =
            |body: &str| format!("<!doctype html><html><head>{three_head}</head><body>{body}");

        let edge_bodies = [
            // Mixed-case start tags and multi-element scripts
            "<X-CHART></X-CHART>",
            "<x-MENU-Item data-a=1></x-MENU-Item>",
            "<X-Dialog/><X-Chart>",
            // <script> and <style> bodies (including mixed-case tags and unclosed bodies)
            "<script>const s = '<x-chart></x-chart><x-menu>';</script><p>ok</p>",
            "<SCRIPT type=\"text/javascript\">var a = '<x-modal>';</SCRIPT><x-chart></x-chart>",
            "<style>.a::before { content: '<x-chart>'; } /* <x-menu> */</style><p>ok</p>",
            "<STYLE>/* <x-modal> */</STYLE><x-menu></x-menu>",
            "<script>unclosed <x-chart></x-chart>",
            "<style>unclosed <x-menu></x-menu>",
            // Quoted (double & single, with '>' inside) and unquoted attribute values
            "<div title=\"<x-chart>\" data-a='<x-menu>' data-b=\"> <x-modal>\">text</div>",
            "<div data-x=<x-chart> data-y=<x-menu>>text</div>",
            "<div =attr=\"<x-chart>\" data-ok=1><x-modal></x-modal></div>",
            // Comments (closed and unclosed)
            "<!-- <x-chart><x-menu><x-modal> --><p>ok</p>",
            "<!-- unclosed comment <x-chart>",
            // <template> and declarative shadow roots (must be visible)
            "<TEMPLATE><x-chart></x-chart></TEMPLATE>",
            "<x-card><template shadowrootmode=\"open\"><template><X-Modal></X-Modal></template></template></x-card>",
            // EOF-truncated tags (must NOT match without a delimiter after the name)
            "<x-chart",
            "<x-menu-item",
            "<p>ok</p><x-modal",
            // Tag name ended by space, slash, or '>' before EOF (must match)
            "<x-chart ",
            "<x-menu/",
            "<x-modal>",
            // Reverse order in HTML: fragment_scripts must preserve exact `scripts` slice order
            "<x-modal></x-modal><x-menu></x-menu><x-chart></x-chart>",
        ];
        for body in edge_bodies {
            let html = three_page(body);
            let expected_frag = legacy_fragment_scripts(body, &three_scripts);
            assert_eq!(
                fragment_scripts(body, &three_scripts),
                expected_frag,
                "fragment_scripts mismatch on {body:?}"
            );

            let expected_drop = legacy_drop_unused_scripts(&html, &three_head, &three_scripts);
            assert_eq!(
                drop_unused_scripts(&html, &three_head, &three_scripts),
                expected_drop,
                "drop_unused_scripts mismatch on {body:?}"
            );

            let expected_listed = legacy_drop_listed_scripts(&html, &three_list);
            assert_eq!(
                drop_listed_scripts(&html, &three_list),
                expected_listed,
                "drop_listed_scripts mismatch on {body:?}"
            );
            assert_eq!(
                three_scripts_list.drop_unused("index.html", &html),
                expected_listed,
                "ScriptsList::drop_unused mismatch on {body:?}"
            );
        }

        // Malformed HTML where `<x-name` appears inside another tag (as an attribute name or part of another tag name,
        // e.g. a forgotten `>`): `scan_html` requires a real start tag, so it drops/omits the script (unlike the old
        // substring search on masked text, which matched `<x-chart` inside another tag and kept the script).
        for malformed in [
            "<div <x-chart>>",
            "<div class=\"a\" <x-chart></x-chart>",
            "<x-foo<x-chart>>",
        ] {
            let html = three_page(malformed);
            assert_eq!(
                fragment_scripts(malformed, &three_scripts),
                "",
                "malformed {malformed:?} should not match"
            );
            let dropped = drop_unused_scripts(&html, &three_head, &three_scripts);
            assert!(
                !dropped.contains("/assets/chart.1.js"),
                "malformed {malformed:?} should drop chart script: {dropped}"
            );
            assert_eq!(
                drop_listed_scripts(&html, &three_list).as_deref(),
                Some(dropped.as_str()),
                "malformed {malformed:?}"
            );
            assert_eq!(
                three_scripts_list
                    .drop_unused("index.html", &html)
                    .as_deref(),
                Some(dropped.as_str()),
                "malformed {malformed:?}"
            );
            // Confirm this is where the old substring-on-masked-text scanner differed (old kept the script).
            assert_eq!(
                legacy_fragment_scripts(malformed, &three_scripts),
                chart.late_tag(),
                "legacy kept script on {malformed:?}"
            );
        }

        // Duplicate script lines: single tag in HTML (removed once, no overlapping-range panic)
        let dup_list = format!("{three_list}{three_list}malformed\tline\n");
        let plain_three = three_page("<p>plain</p>");
        assert_eq!(
            drop_listed_scripts(&plain_three, &dup_list),
            legacy_drop_listed_scripts(&plain_three, &dup_list)
        );
        assert_eq!(
            ScriptsList::read(&dup_list).drop_unused("index.html", &plain_three),
            legacy_drop_listed_scripts(&plain_three, &dup_list)
        );

        // Duplicate script lines: tag appears twice in HTML (both occurrences removed)
        let double_tag_html = format!(
            "<!doctype html><html><head>{}{}{}</head><body><p>plain</p></body></html>",
            chart.head_tag(),
            menu.head_tag(),
            chart.head_tag()
        );
        assert_eq!(
            drop_listed_scripts(&double_tag_html, &dup_list),
            legacy_drop_listed_scripts(&double_tag_html, &dup_list)
        );
        assert_eq!(
            ScriptsList::read(&dup_list).drop_unused("index.html", &double_tag_html),
            legacy_drop_listed_scripts(&double_tag_html, &dup_list)
        );

        // Duplicate script lines where one line's element is used and the other line's element is unused
        let conflicting_dup =
            "/assets/chart.1.js\tAAA=\tx-chart\n/assets/chart.1.js\tAAA=\tx-unused\n";
        let with_chart = three_page("<x-chart></x-chart>");
        assert_eq!(
            drop_listed_scripts(&with_chart, conflicting_dup),
            legacy_drop_listed_scripts(&with_chart, conflicting_dup)
        );
        assert_eq!(
            ScriptsList::read(conflicting_dup).drop_unused("index.html", &with_chart),
            legacy_drop_listed_scripts(&with_chart, conflicting_dup)
        );
    }

    #[test]
    fn lazy_head_is_pruned_per_page_in_postprocess_and_scripts_list() {
        use super::{
            drop_listed_scripts, module_script, page_scripts_list_with_lazy,
            postprocess_rendered_html_with_lazy, ElementScript, LazyHead, ScriptsList,
        };

        let eager = module_script("/assets/theme.0.js", "THEME=");
        let for_chart = ElementScript {
            elements: &["x-chart"],
            src: "/assets/chart.1.js",
            integrity: "CHART=",
        };
        let import_map_empty_modules = "<script type=\"importmap\">{\"imports\":{},\"integrity\":{\"/assets/stage.2.js\":\"sha256-STAGE=\"}}</script>";
        let import_map_with_modules = "<script type=\"importmap\">{\"imports\":{\"util\":\"/assets/util.3.js\"},\"integrity\":{\"/assets/util.3.js\":\"sha256-UTIL=\",\"/assets/stage.2.js\":\"sha256-STAGE=\"}}</script>";
        let loader_tag = "<script>(()=>{/*loader*/})()</script>";

        let lazy_no_modules = LazyHead {
            elements: &["x-stage", "x-outline"],
            loader_tag,
            prunable_import_map_tag: Some(import_map_empty_modules),
        };
        let lazy_with_modules = LazyHead {
            elements: &["x-stage", "x-outline"],
            loader_tag,
            prunable_import_map_tag: None,
        };

        let head_no_modules = format!(
            "<style>body{{}}</style>{import_map_empty_modules}{loader_tag}{}",
            for_chart.head_tag()
        );
        let head_with_modules = format!(
            "<style>body{{}}</style>{import_map_with_modules}{loader_tag}{}",
            for_chart.head_tag()
        );
        let head_with_eager = format!(
            "<style>body{{}}</style>{import_map_empty_modules}{loader_tag}{eager}{}",
            for_chart.head_tag()
        );
        let doc = |head: &str, body: &str| {
            format!("<!doctype html><html><head>{head}</head><body>{body}</body></html>")
        };

        // 1. Static page (no lazy elements, no data-island, no retained module scripts) with empty modules drops both loader and import map (and unused for_chart)
        let plain_no_mod = doc(
            &head_no_modules,
            "<p>static docs</p><!-- <x-stage></x-stage><script type=\"module\"></script> --><template><script type=\"module\"></script></template><script>const s = '<x-outline>';</script>",
        );
        let res = postprocess_rendered_html_with_lazy(
            &plain_no_mod,
            &[],
            &head_no_modules,
            &[for_chart],
            &[],
            Some(lazy_no_modules),
            None,
        )
        .unwrap();
        assert!(!res.html.contains(loader_tag), "{}", res.html);
        assert!(!res.html.contains(import_map_empty_modules), "{}", res.html);
        assert!(!res.html.contains(&for_chart.head_tag()), "{}", res.html);

        // 2. Static page with non-empty modules drops only loader and retains import map
        let plain_with_mod = doc(&head_with_modules, "<p>static docs</p>");
        let res_mod = postprocess_rendered_html_with_lazy(
            &plain_with_mod,
            &[],
            &head_with_modules,
            &[for_chart],
            &[],
            Some(lazy_with_modules),
            None,
        )
        .unwrap();
        assert!(!res_mod.html.contains(loader_tag), "{}", res_mod.html);
        assert!(
            res_mod.html.contains(import_map_with_modules),
            "{}",
            res_mod.html
        );
        assert!(
            !res_mod.html.contains(&for_chart.head_tag()),
            "{}",
            res_mod.html
        );

        // 3. Page with a retained ElementScript (<x-chart>) or an always-on <script type="module"> retains loader and import map
        //    (an eager module script may dynamically insert a lazy custom element into the DOM or a shadow root)
        let chart_page = doc(&head_no_modules, "<x-chart></x-chart>");
        let res_chart = postprocess_rendered_html_with_lazy(
            &chart_page,
            &[],
            &head_no_modules,
            &[for_chart],
            &[],
            Some(lazy_no_modules),
            None,
        )
        .unwrap();
        assert!(matches!(res_chart.html, std::borrow::Cow::Borrowed(_)));
        assert!(
            res_chart.html.contains(loader_tag)
                && res_chart.html.contains(import_map_empty_modules),
            "{}",
            res_chart.html
        );

        let eager_page = doc(&head_with_eager, "<p>has eager theme script</p>");
        let res_eager = postprocess_rendered_html_with_lazy(
            &eager_page,
            &[],
            &head_with_eager,
            &[for_chart],
            &[],
            Some(lazy_no_modules),
            None,
        )
        .unwrap();
        assert!(
            res_eager.html.contains(loader_tag)
                && res_eager.html.contains(import_map_empty_modules)
                && res_eager.html.contains(&eager)
                && !res_eager.html.contains(&for_chart.head_tag()),
            "{}",
            res_eager.html
        );

        let body_module_page = doc(
            &head_no_modules,
            "<p>inline</p><script type=\"module\">console.log(1)</script>",
        );
        let res_body_mod = postprocess_rendered_html_with_lazy(
            &body_module_page,
            &[],
            &head_no_modules,
            &[for_chart],
            &[],
            Some(lazy_no_modules),
            None,
        )
        .unwrap();
        assert!(
            res_body_mod.html.contains(loader_tag)
                && res_body_mod.html.contains(import_map_empty_modules)
                && !res_body_mod.html.contains(&for_chart.head_tag()),
            "{}",
            res_body_mod.html
        );

        // 4. Page with data-island placeholder retains both loader and import map
        let with_island = doc(
            &head_no_modules,
            "<div data-island=\"cart\">loading</div><x-chart></x-chart>",
        );
        let res_island = postprocess_rendered_html_with_lazy(
            &with_island,
            &["cart"],
            &head_no_modules,
            &[for_chart],
            &[],
            Some(lazy_no_modules),
            None,
        )
        .unwrap();
        assert!(matches!(res_island.html, std::borrow::Cow::Borrowed(_)));
        assert!(
            res_island.html.contains(loader_tag)
                && res_island.html.contains(import_map_empty_modules),
            "{}",
            res_island.html
        );

        // 5. Page with a lazy custom element (normal, mixed-case, or inside <template>) retains both tags
        for body in [
            "<x-stage></x-stage><x-chart></x-chart>",
            "<X-Outline></X-Outline><x-chart></x-chart>",
            "<template><x-stage></x-stage></template><x-chart></x-chart>",
        ] {
            let page = doc(&head_no_modules, body);
            let res_lazy = postprocess_rendered_html_with_lazy(
                &page,
                &[],
                &head_no_modules,
                &[for_chart],
                &[],
                Some(lazy_no_modules),
                None,
            )
            .unwrap();
            assert!(
                matches!(res_lazy.html, std::borrow::Cow::Borrowed(_)),
                "{body}"
            );
            assert!(
                res_lazy.html.contains(loader_tag)
                    && res_lazy.html.contains(import_map_empty_modules),
                "{body}: {}",
                res_lazy.html
            );
        }

        // Lazy element or module script only after </body> (cut tail) must NOT retain loader or import map
        let trailing_lazy = format!("<!doctype html><html><head>{head_no_modules}</head><body><p>plain</p></body><x-stage></x-stage><script type=\"module\"></script></html>");
        let res_trailing = postprocess_rendered_html_with_lazy(
            &trailing_lazy,
            &[],
            &head_no_modules,
            &[for_chart],
            &[],
            Some(lazy_no_modules),
            None,
        )
        .unwrap();
        assert!(
            !res_trailing.html.contains(loader_tag)
                && !res_trailing.html.contains(import_map_empty_modules),
            "{}",
            res_trailing.html
        );

        // 6. Same cases via page_scripts_list_with_lazy + ScriptsList + drop_listed_scripts (including when ElementScript list is empty)
        let list_no_mod = page_scripts_list_with_lazy(&[for_chart], Some(lazy_no_modules));
        let parsed_no_mod = ScriptsList::read(&list_no_mod);
        let dropped = parsed_no_mod
            .drop_unused("guide.html", &plain_no_mod)
            .unwrap();
        assert!(
            !dropped.contains(loader_tag)
                && !dropped.contains(import_map_empty_modules)
                && !dropped.contains(&for_chart.head_tag()),
            "{dropped}"
        );
        assert_eq!(
            drop_listed_scripts(&plain_no_mod, &list_no_mod).as_deref(),
            Some(dropped.as_str())
        );

        let list_with_mod = page_scripts_list_with_lazy(&[for_chart], Some(lazy_with_modules));
        let parsed_with_mod = ScriptsList::read(&list_with_mod);
        let dropped_mod = parsed_with_mod
            .drop_unused("guide.html", &plain_with_mod)
            .unwrap();
        assert!(
            !dropped_mod.contains(loader_tag)
                && dropped_mod.contains(import_map_with_modules)
                && !dropped_mod.contains(&for_chart.head_tag()),
            "{dropped_mod}"
        );
        assert_eq!(
            drop_listed_scripts(&plain_with_mod, &list_with_mod).as_deref(),
            Some(dropped_mod.as_str())
        );

        // Retained ElementScript (<x-chart>) keeps loader & import map in ScriptsList path too
        assert_eq!(parsed_no_mod.drop_unused("chart.html", &chart_page), None);
        assert_eq!(drop_listed_scripts(&chart_page, &list_no_mod), None);

        // Always-on eager <script type="module"> drops unused for_chart but keeps loader & import map
        let dropped_eager = parsed_no_mod
            .drop_unused("eager.html", &eager_page)
            .unwrap();
        assert!(
            dropped_eager.contains(loader_tag)
                && dropped_eager.contains(import_map_empty_modules)
                && dropped_eager.contains(&eager)
                && !dropped_eager.contains(&for_chart.head_tag()),
            "{dropped_eager}"
        );

        assert_eq!(parsed_no_mod.drop_unused("island.html", &with_island), None);
        assert_eq!(drop_listed_scripts(&with_island, &list_no_mod), None);
        let with_lazy = doc(&head_no_modules, "<x-stage></x-stage><x-chart></x-chart>");
        assert_eq!(parsed_no_mod.drop_unused("index.html", &with_lazy), None);
        assert_eq!(drop_listed_scripts(&with_lazy, &list_no_mod), None);

        // Lazy-only list (no ElementScript entries at all) still prunes on static pages without module scripts
        let head_lazy_only =
            format!("<style>body{{}}</style>{import_map_empty_modules}{loader_tag}");
        let plain_lazy_only = doc(&head_lazy_only, "<p>static docs</p>");
        let lazy_only_list = page_scripts_list_with_lazy(&[], Some(lazy_no_modules));
        let parsed_lazy_only = ScriptsList::read(&lazy_only_list);
        let dropped_lazy_only = parsed_lazy_only
            .drop_unused("faq.html", &plain_lazy_only)
            .unwrap();
        assert!(
            !dropped_lazy_only.contains(loader_tag)
                && !dropped_lazy_only.contains(import_map_empty_modules),
            "{dropped_lazy_only}"
        );
    }

    #[test]
    fn scoped_stylesheets_are_pruned_per_page_and_injected_for_fragments() {
        use super::{
            decode_styles_mask, dedup_fragment_styles, drop_listed_styles, fragment_styles,
            page_styles_list, postprocess_rendered_html_with_styles, stylesheet_link, PageStyle,
        };

        let base = stylesheet_link("/assets/site.0000000000000000.css", "BASE=");
        let card_tag = stylesheet_link(
            "/assets/style-components-card.1111111111111111.css",
            "CARD=",
        );
        let hero_tag = stylesheet_link("/assets/style-pages-hero.2222222222222222.css", "HERO=");
        let card = PageStyle {
            classes: &["card_123456", "card_title_789abc"],
            tag: &card_tag,
        };
        let hero = PageStyle {
            classes: &["hero_abcdef"],
            tag: &hero_tag,
        };
        let styles = [card, hero];
        let head = format!("{base}{card_tag}{hero_tag}");
        let page = |body: &str| {
            format!("<!doctype html><html><head>{head}</head><body>{body}</body></html>")
        };

        // Plain page keeps only base stylesheet
        let plain = page("<p>plain hero_abcdef</p><!-- <div class=\"card_123456\"> --><script>const c = 'class=\"hero_abcdef\"';</script>");
        let res_plain =
            postprocess_rendered_html_with_styles(&plain, &[], &head, &[], &styles, None).unwrap();
        let pruned_plain = res_plain.html;
        assert!(pruned_plain.contains(&base), "{pruned_plain}");
        assert!(!pruned_plain.contains(&card_tag), "{pruned_plain}");
        assert!(!pruned_plain.contains(&hero_tag), "{pruned_plain}");
        assert_eq!(res_plain.styles_mask, "");

        // Page using card class (even inside <template>) keeps base + card, drops hero
        let with_card = page("<template><div class=\"wrap card_title_789abc\"></div></template>");
        let res_card =
            postprocess_rendered_html_with_styles(&with_card, &[], &head, &[], &styles, None)
                .unwrap();
        let pruned_card = res_card.html;
        assert!(
            pruned_card.contains(&base)
                && pruned_card.contains(&card_tag)
                && !pruned_card.contains(&hero_tag),
            "{pruned_card}"
        );
        let mask_card = res_card.styles_mask;
        assert_eq!(
            decode_styles_mask(&mask_card, styles.len()),
            vec![true, false]
        );

        // Page using both returns Cow::Borrowed on zero-edit fast path
        let with_both = page("<div class=\"card_123456\"><h1 class='hero_abcdef'>Hi</h1></div>");
        let res_both =
            postprocess_rendered_html_with_styles(&with_both, &[], &head, &[], &styles, None)
                .unwrap();
        let kept_both = res_both.html;
        assert!(matches!(kept_both, std::borrow::Cow::Borrowed(_)));
        assert!(
            kept_both.contains(&base)
                && kept_both.contains(&card_tag)
                && kept_both.contains(&hero_tag)
        );
        assert_eq!(
            decode_styles_mask(&res_both.styles_mask, styles.len()),
            vec![true, true]
        );

        // Commented </head> before {hermet:head} must not stop detection of real links retained in <head>
        let commented_head_close = format!("<!doctype html><html><head><!-- </head> -->{head}</head><body><div class=\"card_123456\"></div></body></html>");
        let res_comment_close = postprocess_rendered_html_with_styles(
            &commented_head_close,
            &[],
            &head,
            &[],
            &styles,
            None,
        )
        .unwrap();
        assert!(
            res_comment_close.html.contains(&card_tag)
                && !res_comment_close.html.contains(&hero_tag)
        );
        assert_eq!(
            decode_styles_mask(&res_comment_close.styles_mask, styles.len()),
            vec![true, false]
        );

        // Commented stylesheet <link> in <head> must not be counted as present when pruned from {hermet:head}
        let commented_link = format!("<!doctype html><html><head><!-- {hero_tag} -->{head}</head><body><div class=\"card_123456\"></div></body></html>");
        let res_comment_link =
            postprocess_rendered_html_with_styles(&commented_link, &[], &head, &[], &styles, None)
                .unwrap();
        assert_eq!(
            decode_styles_mask(&res_comment_link.styles_mask, styles.len()),
            vec![true, false]
        );

        // Deferred prerender list round-trips
        let list = page_styles_list(&styles);
        assert_eq!(
            drop_listed_styles(&plain, &list).unwrap(),
            format!("{pruned_plain}</body></html>")
        );
        assert_eq!(
            drop_listed_styles(&with_card, &list).unwrap(),
            format!("{pruned_card}</body></html>")
        );
        assert_eq!(drop_listed_styles(&with_both, &list), None);

        // Server Island fragment injection and deduplication against <head> + earlier fragments
        assert_eq!(fragment_styles("<p>plain</p>", &styles), "");
        assert_eq!(
            fragment_styles("<section class=\"card_123456\">x</section>", &styles),
            card_tag
        );
        let both_tags = fragment_styles(
            "<div class=\"hero_abcdef\"><span class=\"card_title_789abc\"></span></div>",
            &styles,
        );
        assert_eq!(both_tags, format!("{card_tag}{hero_tag}"));

        // If <head> already has card_tag, dedup_fragment_styles strips card_tag and keeps only hero_tag
        let mut seen = decode_styles_mask(&mask_card, styles.len());
        let patch1 = format!("{both_tags}<hermet-patch for=\"a\"></hermet-patch>");
        assert_eq!(
            dedup_fragment_styles(&patch1, &styles, &mut seen),
            Some(format!("{hero_tag}<hermet-patch for=\"a\"></hermet-patch>"))
        );
        // A second fragment needing hero_tag also skips it now that seen[1] is true
        let patch2 = format!("{hero_tag}<hermet-patch for=\"b\"></hermet-patch>");
        assert_eq!(
            dedup_fragment_styles(&patch2, &styles, &mut seen),
            Some("<hermet-patch for=\"b\"></hermet-patch>".to_string())
        );
        // Zero-copy fast path when nothing is already seen
        let mut fresh = vec![false; styles.len()];
        assert_eq!(dedup_fragment_styles(&patch2, &styles, &mut fresh), None);
        assert_eq!(fresh, vec![false, true]);
    }

    #[test]
    fn styles_list_handles_edge_cases_and_matches_drop_listed_styles() {
        use super::{
            drop_listed_styles, page_styles_list, stylesheet_link, unescape_list_field,
            used_class_tokens, PageStyle, StylesList,
        };

        // Reference implementation matching the original per-line unescape + replacen behavior
        let legacy_drop_listed_styles = |html: &str, list: &str| -> Option<String> {
            let mut used = None;
            let mut page = None::<String>;
            for line in list.lines() {
                let Some((classes, escaped_tag)) = line.split_once('\t') else {
                    continue;
                };
                let tag = unescape_list_field(escaped_tag);
                if tag.is_empty() || !page.as_deref().unwrap_or(html).contains(&tag) {
                    continue;
                }
                let used = used.get_or_insert_with(|| used_class_tokens(html));
                if !classes
                    .split(' ')
                    .any(|name| !name.is_empty() && used.contains(name))
                {
                    page = Some(page.as_deref().unwrap_or(html).replacen(&tag, "", 1));
                }
            }
            page
        };

        let base = stylesheet_link("/assets/site.0000000000000000.css", "BASE=");
        let card_tag = stylesheet_link("/assets/card.1111111111111111.css", "CARD=");
        let inline_tag = "<style>@layer pages {\n\t.hero_abcdef{content:\"a\\\\b\"}\r\n}\n</style>";
        let footer_tag = stylesheet_link("/assets/footer.3333333333333333.css", "FOOT=");

        let styles = [
            PageStyle {
                classes: &["card_123456", "card_title_789abc"],
                tag: &card_tag,
            },
            PageStyle {
                classes: &["hero_abcdef"],
                tag: inline_tag,
            },
            PageStyle {
                classes: &["footer_fedcba"],
                tag: &footer_tag,
            },
        ];
        // Include malformed lines, empty tags, empty classes, extra spaces
        let raw_list = format!(
            "{}malformed_no_tab\nempty_tag_class\t\n  card_123456   \t\n\t<style>.no-classes{{}}</style>\n",
            page_styles_list(&styles),
        );
        let parsed = StylesList::read(&raw_list);

        let head =
            format!("{base}{card_tag}{inline_tag}{footer_tag}<style>.no-classes{{}}</style>");
        let page = |body: &str| {
            format!("<!doctype html><html><head>{head}</head><body>{body}</body></html>")
        };

        let bodies = [
            "<p>plain</p>",
            "<div class=\"card_123456\"></div>",
            "<div class=\"card_title_789abc hero_abcdef\"></div>",
            "<template><span class='footer_fedcba'></span></template>",
            "<div class=\"card_123456 hero_abcdef footer_fedcba\"></div>",
            "<!-- <div class=\"card_123456\"> --><script>const s = 'class=\"hero_abcdef\"';</script>",
        ];
        for body in bodies {
            let html = page(body);
            let expected = legacy_drop_listed_styles(&html, &raw_list);
            assert_eq!(
                parsed.drop_unused(&html),
                expected,
                "StylesList::drop_unused mismatch on {body:?}"
            );
            assert_eq!(
                drop_listed_styles(&html, &raw_list),
                expected,
                "drop_listed_styles mismatch on {body:?}"
            );
        }

        // No listed stylesheet tag present in HTML returns None without dropping anything
        let no_tags =
            "<!doctype html><html><head><title>x</title></head><body><p>hi</p></body></html>";
        assert_eq!(parsed.drop_unused(no_tags), None);
        assert_eq!(drop_listed_styles(no_tags, &raw_list), None);

        // Empty list returns None
        assert_eq!(
            StylesList::read("").drop_unused(&page("<p>plain</p>")),
            None
        );

        // Duplicate lines in list: single tag in HTML (removed once, no overlap panic)
        let dup_list = format!("{0}{0}", page_styles_list(&styles));
        let plain = page("<p>plain</p>");
        assert_eq!(
            StylesList::read(&dup_list).drop_unused(&plain),
            legacy_drop_listed_styles(&plain, &dup_list)
        );
        assert_eq!(
            drop_listed_styles(&plain, &dup_list),
            legacy_drop_listed_styles(&plain, &dup_list)
        );

        // Duplicate lines in list: tag appears twice in HTML (both occurrences removed)
        let double_tag_html = format!("<!doctype html><html><head>{card_tag}{inline_tag}{card_tag}</head><body><p>plain</p></body></html>");
        assert_eq!(
            StylesList::read(&dup_list).drop_unused(&double_tag_html),
            legacy_drop_listed_styles(&double_tag_html, &dup_list)
        );

        // Duplicate lines where one line's class is used and the other line's class is unused
        let conflicting_dup = format!("card_123456\t{card_tag}\nunused_cls\t{card_tag}\n");
        let with_card = page("<div class=\"card_123456\"></div>");
        assert_eq!(
            StylesList::read(&conflicting_dup).drop_unused(&with_card),
            legacy_drop_listed_styles(&with_card, &conflicting_dup)
        );

        // Overlapping tags (one tag is a substring of another): safely skips overlapping range without panicking
        let overlap_list = "a_cls\t<style>.outer{color:red}</style>\nb_cls\t.outer{color:red}\n";
        let overlap_html = "<!doctype html><html><head><style>.outer{color:red}</style></head><body><p>plain</p></body></html>";
        let overlap_out = StylesList::read(overlap_list)
            .drop_unused(overlap_html)
            .unwrap();
        assert_eq!(
            overlap_out,
            "<!doctype html><html><head></head><body><p>plain</p></body></html>"
        );
        assert_eq!(
            overlap_out,
            legacy_drop_listed_styles(overlap_html, overlap_list).unwrap()
        );
    }

    #[test]
    fn canonical_goes_last_in_head_once() {
        let page = "<!doctype html><html><head><title>a</title></head><body><p>x</p>";
        assert_eq!(insert_canonical(page, "https://example.com/a?b=1&c=\"2\"").unwrap(), "<!doctype html><html><head><title>a</title><link rel=\"canonical\" href=\"https://example.com/a?b=1&amp;c=&quot;2&quot;\"></head><body><p>x</p>");
        // </head> in a comment, a script or an attribute value is not the end of <head>; <header> is not <head>
        let tricky = "<html><HEAD><!-- </head> --><script>var a = '</head>';</script><meta content=\"</head>\"></HEAD><body><header></header>";
        let out = insert_canonical(tricky, "https://example.com/").unwrap();
        assert!(out.ends_with("<meta content=\"</head>\"><link rel=\"canonical\" href=\"https://example.com/\"></HEAD><body><header></header>"), "{out}");
        // A page that writes its own stops: two would be named
        for own in [
            "<link rel=\"canonical\" href=\"/x\">",
            "<LINK REL=Canonical href=/x>",
            "<link rel=\"alternate canonical\" href=\"/x\">",
        ] {
            let e = insert_canonical(
                &format!("<html><head>{own}</head><body>"),
                "https://example.com/",
            )
            .unwrap_err();
            assert!(e.contains("already has <link rel=\"canonical\">"), "{e}");
        }
        // Other links, and the word in a comment or outside <head>, are not one
        for other in [
            "<link rel=\"stylesheet\" href=\"/canonical.css\">",
            "<!-- <link rel=\"canonical\" href=\"/x\"> -->",
        ] {
            assert!(
                insert_canonical(
                    &format!("<html><head>{other}</head><body>"),
                    "https://example.com/"
                )
                .is_ok(),
                "{other}"
            );
        }
        assert!(insert_canonical(
            "<html><head></head><body><link rel=\"canonical\" href=\"/x\">",
            "https://example.com/"
        )
        .is_ok());
        assert!(
            insert_canonical("<p>a fragment</p>", "https://example.com/")
                .unwrap_err()
                .contains("no <head>")
        );
        // The inside of <template> is not the document's: its link is not a canonical, and its </head> does not end <head>
        let inert = "<html><head><template><link rel='canonical' href='/sample'></head></template><title>a</title></head><body>";
        let out = insert_canonical(inert, "https://example.com/").unwrap();
        assert!(out.ends_with("<title>a</title><link rel=\"canonical\" href=\"https://example.com/\"></head><body>"), "{out}");
        // A link after the template is the document's
        assert!(insert_canonical(
            "<html><head><template><p>x</p></template><link rel=canonical href=/x></head><body>",
            "https://example.com/"
        )
        .is_err());
    }

    #[test]
    fn a_head_script_goes_last_in_head_once() {
        const JS: &str = "{const u=\"/sw.js\";go(u)}";
        let tag = format!("<script>{JS}</script>");
        let once = |html: &str| {
            insert_head_script(html, JS)
                .unwrap()
                .unwrap_or_else(|| panic!("already there: {html}"))
        };
        // Written twice, the second pass changes nothing; the first one wrote it once, before the head's own end tag
        let twice = |html: &str, expected: &str| {
            let out = once(html);
            assert_eq!(out, expected, "{html}");
            assert_eq!(insert_head_script(&out, JS), Ok(None), "{html}");
        };
        twice(
            "<!doctype html><html><head><title>a</title></HEAD><body><p>x</p>",
            &format!("<!doctype html><html><head><title>a</title>{tag}</HEAD><body><p>x</p>"),
        );
        // </head> in a comment, a script, a style, an attribute value or a <template> is not the end of <head>
        // (2026-12-06: the search was one for the text, and a page with it in a comment got the script inside the comment)
        for inert in [
            "<!-- </head> -->",
            "<script>var a = '</head>';</script>",
            "<style>a::after{content:'</head>'}</style>",
            "<meta name=\"description\" content=\"</head>\">",
            "<template></head></template>",
        ] {
            twice(
                &format!("<html><head>{inert}<title>a</title></head><body><header></header>"),
                &format!("<html><head>{inert}<title>a</title>{tag}</head><body><header></header>"),
            );
        }
        // The script's text where the browser does not run it is not the script: the page still gets one that runs,
        // once, and what it had is left as it was
        let not_run = [
            format!("<!-- {tag} -->"),
            format!(
                "<meta name=\"description\" content=\"{}\">",
                tag.replace('"', "&quot;")
            ),
            format!("<meta name=description content='{tag}'>"),
            format!("<template>{tag}</template>"),
            format!("<script type=\"text/plain\">{JS}</script>"),
            format!("<script type=\"module\">{JS}</script>"),
            format!("<script nomodule>{JS}</script>"),
            format!("<script src=\"/a.js\">{JS}</script>"),
            format!("<script>{JS};</script>"),
            format!("<script> {JS}</script>"),
            format!("<style>{tag}</style>"),
        ];
        for inert in &not_run {
            twice(
                &format!("<html><head>{inert}</head><body>"),
                &format!("<html><head>{inert}{tag}</head><body>"),
            );
        }
        // What a browser reads as text: the content of <title> and <textarea>, and in a head, of <noscript>. A </head>
        // there does not end the head, and the script's text there is not the script
        for text in [
            "<title>about </head></title>",
            "<title>a</title><noscript><link rel=\"stylesheet\" href=\"/a.css\"></head></noscript>",
        ] {
            twice(
                &format!("<html><head>{text}<meta name=\"a\" content=\"b\"></head><body>"),
                &format!("<html><head>{text}<meta name=\"a\" content=\"b\">{tag}</head><body>"),
            );
        }
        for text in [
            format!("<title>{tag}</title>"),
            format!("<title>a</title><textarea>{tag}</textarea>"),
            format!("<noscript>{tag}</noscript>"),
        ] {
            twice(
                &format!("<html><head>{text}</head><body>"),
                &format!("<html><head>{text}{tag}</head><body>"),
            );
        }
        // In <body> it runs too late to count
        twice(
            &format!("<html><head></head><body>{tag}"),
            &format!("<html><head>{tag}</head><body>{tag}"),
        );
        // The forms the browser runs while it reads the head
        for runs in [
            tag.clone(),
            format!("<SCRIPT>{JS}</SCRIPT>"),
            format!("<script type=\"text/javascript\">{JS}</script>"),
            format!("<script type=''>{JS}</script >"),
            format!("<script nonce=\"abc\" >{JS}</script>"),
        ] {
            for around in [
                "{}",
                "<!-- </head> -->{}<title>a</title>",
                "<template>x</template>{}",
                "<script>a()</script>{}<script>b()</script>",
            ] {
                let page = format!("<html><head>{}</head><body>", around.replace("{}", &runs));
                assert_eq!(insert_head_script(&page, JS), Ok(None), "{page}");
            }
        }
        assert!(insert_head_script("<p>a fragment</p>", JS)
            .unwrap_err()
            .contains("no <head>"));
        for no_end in [
            "<html><head><!-- </head> --><body>",
            "<html><head><title></head></title><body>",
        ] {
            assert!(
                insert_head_script(no_end, JS)
                    .unwrap_err()
                    .contains("no <head>"),
                "{no_end}"
            );
        }
    }

    #[test]
    fn head_script_single_pass_edge_cases() {
        const JS: &str = "{const u=\"/sw.js\";go(u)}";
        let tag = format!("<script>{JS}</script>");
        let once = |html: &str| {
            insert_head_script(html, JS)
                .unwrap()
                .unwrap_or_else(|| panic!("expected insertion: {html}"))
        };

        // </head> and <script>{JS}</script> inside every raw-text element (all 8 RAW_TEXT tags) are ignored
        for raw in [
            "script", "style", "textarea", "title", "xmp", "iframe", "noembed", "noframes",
        ] {
            let html = format!(
                "<html><head><{raw}>before </head> {tag} after</{raw}></head><body></body></html>"
            );
            let expected = format!("<html><head><{raw}>before </head> {tag} after</{raw}>{tag}</head><body></body></html>");
            assert_eq!(once(&html), expected, "raw-text <{raw}>");
            assert_eq!(
                insert_head_script(&expected, JS),
                Ok(None),
                "idempotent raw-text <{raw}>"
            );
        }

        // Nested <template> and <noscript> inside <template> do not end <head> or swallow </template>
        let nested_tpl = format!("<html><head><template><template></head>{tag}</template><noscript></template></head><body></body></html>");
        assert_eq!(
            once(&nested_tpl),
            format!("<html><head><template><template></head>{tag}</template><noscript></template>{tag}</head><body></body></html>")
        );

        // Self-closing comments <!--> and <!---> close immediately so the following </head> is real
        for comment in ["<!-->", "<!--->"] {
            let html = format!("<html><head>{comment}</head><body></body></html>");
            assert_eq!(
                once(&html),
                format!("<html><head>{comment}{tag}</head><body></body></html>"),
                "{comment}"
            );
        }

        // Quoted and unquoted attributes containing </head> or >
        for attr_tag in [
            "<meta data-a=\"</head>\">",
            "<meta data-a='</head>'>",
            "<meta data-a=</head>>",
            "<meta data-a=\"a>b</head>\">",
        ] {
            let html = format!("<html><head>{attr_tag}</head><body></body></html>");
            assert_eq!(
                once(&html),
                format!("<html><head>{attr_tag}{tag}</head><body></body></html>"),
                "{attr_tag}"
            );
        }

        // <head> inside a comment, <template>, or <title> before the real <head> is skipped
        for prefix in [
            "<!-- <head></head> -->",
            "<template><head></head></template>",
            "<title><head></head></title>",
        ] {
            let html = format!("<!doctype html><html>{prefix}<head><meta charset=\"utf-8\"></head><body></body></html>");
            assert_eq!(
                once(&html),
                format!("<!doctype html><html>{prefix}<head><meta charset=\"utf-8\">{tag}</head><body></body></html>"),
                "{prefix}"
            );
        }

        // Existing classic scripts that run in <head> return Ok(None)
        for existing in [
            format!("<script>{JS}</script>"),
            format!("<script type=\"application/javascript\">{JS}</script>"),
            format!("<script type=\" TEXT/JAVASCRIPT \">{JS}</script>"),
            format!("<script type=\"text&#x2f;javascript\">{JS}</script>"),
            format!("<script type=\"text/javascript\" type=\"module\">{JS}</script>"),
            format!("<script data-x=\">\" >{JS}</script>"),
        ] {
            let html = format!("<html><head>{existing}</head><body></body></html>");
            assert_eq!(insert_head_script(&html, JS), Ok(None), "{existing}");
        }

        // Non-classic, external, or nomodule scripts do NOT count as already present
        for non_running in [
            format!("<script type=\"module\">{JS}</script>"),
            format!("<script type=\"module\" type=\"text/javascript\">{JS}</script>"),
            format!("<script src=\"/sw.js\">{JS}</script>"),
            format!("<script src>{JS}</script>"),
            format!("<script nomodule>{JS}</script>"),
            format!("<script NOMODULE=\"\">{JS}</script>"),
            format!("<script type=\"application/json\">{JS}</script>"),
        ] {
            let html = format!("<html><head>{non_running}</head><body></body></html>");
            assert_eq!(
                once(&html),
                format!("<html><head>{non_running}{tag}</head><body></body></html>"),
                "{non_running}"
            );
        }

        // Missing </head> still errors even when the registration script is present or <noscript> is unclosed
        for missing_close in [
            format!("<html><head>{tag}<body></body></html>"),
            "<html><head><noscript></head><body></body></html>".to_string(),
            "<html><head><template></head><body></body></html>".to_string(),
        ] {
            assert_eq!(
                insert_head_script(&missing_close, JS),
                Err("the page has no <head>…</head>".into()),
                "{missing_close}"
            );
        }

        // Malformed inputs where the old two-reader scan disagreed and returned Err, while the single tokenizer
        // follows browser parsing and inserts before </head>
        for malformed in [
            "<head><title><template></title></head>",
            "<head><title><noscript></title></head>",
            "<head><title><!--</title></head>",
            "<head><title><script></title></head>",
            "<head><textarea><template></textarea></head>",
            "<head><noscript><template></noscript></head>",
            "<head><noscript><!--</noscript></head>",
            "<head><?xml <template>?></head>",
            "<head><!bogus <template>></head>",
        ] {
            let expected = malformed.replace("</head>", &format!("{tag}</head>"));
            assert_eq!(once(malformed), expected, "malformed: {malformed}");
            assert_eq!(
                insert_head_script(&expected, JS),
                Ok(None),
                "idempotent malformed: {malformed}"
            );
        }
    }

    #[test]
    fn sitemap_lists_the_urls_escaped() {
        let xml = sitemap_xml(&[
            "https://example.com/".to_string(),
            "https://example.com/a?b=1&c=2".to_string(),
        ]);
        assert_eq!(xml, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n<url><loc>https://example.com/</loc></url>\n<url><loc>https://example.com/a?b=1&amp;c=2</loc></url>\n</urlset>\n");
    }

    /// A URL with a date has <lastmod>, one without has none, and a list with no date is the sitemap of before
    #[test]
    fn sitemap_writes_lastmod_only_for_a_url_with_a_date() {
        let xml = sitemap_xml_dated(&[
            (
                "https://example.com/a".to_string(),
                Some("2026-12-01".to_string()),
            ),
            ("https://example.com/b".to_string(), None),
            (
                "https://example.com/c".to_string(),
                Some("2026-12-01T09:30:00+09:00".to_string()),
            ),
        ]);
        assert_eq!(xml, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n<url><loc>https://example.com/a</loc><lastmod>2026-12-01</lastmod></url>\n<url><loc>https://example.com/b</loc></url>\n<url><loc>https://example.com/c</loc><lastmod>2026-12-01T09:30:00+09:00</lastmod></url>\n</urlset>\n");
        let urls = [
            "https://example.com/".to_string(),
            "https://example.com/a?b=1&c=2".to_string(),
        ];
        assert_eq!(
            sitemap_xml_dated(&urls.iter().map(|u| (u.clone(), None)).collect::<Vec<_>>()),
            sitemap_xml(&urls)
        );
    }

    /// Within both limits of one sitemap file, the one sitemap.xml of before; above either, an index and numbered files
    /// that hold every URL once, in the order given, each within both limits (#383)
    #[test]
    fn sitemap_files_split_by_count_and_by_bytes() {
        let entries = |n: usize| {
            (1..=n)
                .map(|i| {
                    (
                        format!("https://example.com/{i}"),
                        (i % 2 == 0).then(|| "2026-12-01".to_string()),
                    )
                })
                .collect::<Vec<_>>()
        };
        let names = |files: &[(String, String)]| {
            files
                .iter()
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>()
        };
        // The URLs of each numbered file, read back from the file
        let urls_in = |xml: &str| {
            xml.split("<loc>")
                .skip(1)
                .map(|rest| rest.split("</loc>").next().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        let index_of = |n: usize| {
            sitemap_index_xml(
                &(1..=n)
                    .map(|i| format!("https://example.com/sitemap-{i}.xml"))
                    .collect::<Vec<_>>(),
            )
        };
        // Checks a split: the index names exactly the files after it, each is within both limits, and the URLs are all there once, in order
        let check = |files: &[(String, String)],
                     all: &[(String, Option<String>)],
                     max_urls: usize,
                     max_bytes: usize| {
            assert_eq!(files[0].0, "sitemap.xml");
            assert_eq!(files[0].1, index_of(files.len() - 1));
            let mut seen = Vec::new();
            for (i, (name, xml)) in files[1..].iter().enumerate() {
                assert_eq!(name, &sitemap_part(i + 1));
                assert!(xml.len() <= max_bytes, "{name}: {}", xml.len());
                let urls = urls_in(xml);
                assert!(
                    !urls.is_empty() && urls.len() <= max_urls,
                    "{name}: {}",
                    urls.len()
                );
                assert_eq!(
                    xml,
                    &sitemap_xml_dated(&all[seen.len()..seen.len() + urls.len()])
                );
                seen.extend(urls);
            }
            assert_eq!(
                seen,
                all.iter().map(|(url, _)| url.clone()).collect::<Vec<_>>()
            );
        };
        // Within the limits: sitemap.xml as sitemap_xml_dated writes it, and nothing else. Exactly at either limit too
        for n in [1, 3] {
            assert_eq!(
                sitemap_files_within("https://example.com", &entries(n), 3, usize::MAX),
                Ok(vec![(
                    "sitemap.xml".to_string(),
                    sitemap_xml_dated(&entries(n))
                )])
            );
        }
        let exact = sitemap_xml_dated(&entries(5)).len();
        assert_eq!(
            sitemap_files_within("https://example.com", &entries(5), 100, exact),
            Ok(vec![(
                "sitemap.xml".to_string(),
                sitemap_xml_dated(&entries(5))
            )])
        );
        // One over the count: two files, the second with the URL that did not fit
        let files =
            sitemap_files_within("https://example.com", &entries(4), 3, usize::MAX).unwrap();
        assert_eq!(
            names(&files),
            ["sitemap.xml", "sitemap-1.xml", "sitemap-2.xml"]
        );
        assert_eq!(urls_in(&files[2].1), ["https://example.com/4"]);
        check(&files, &entries(4), 3, usize::MAX);
        let files =
            sitemap_files_within("https://example.com", &entries(9), 3, usize::MAX).unwrap();
        assert_eq!(
            names(&files),
            [
                "sitemap.xml",
                "sitemap-1.xml",
                "sitemap-2.xml",
                "sitemap-3.xml"
            ]
        );
        check(&files, &entries(9), 3, usize::MAX);
        // One byte over: split by the bytes, though the count is within its limit. A file exactly at the limit is kept whole
        let files =
            sitemap_files_within("https://example.com", &entries(5), 100, exact - 1).unwrap();
        assert_eq!(
            names(&files),
            ["sitemap.xml", "sitemap-1.xml", "sitemap-2.xml"]
        );
        check(&files, &entries(5), 100, exact - 1);
        let first_four = sitemap_xml_dated(&entries(4)).len();
        assert_eq!(files[1].1.len(), first_four);
        let files =
            sitemap_files_within("https://example.com", &entries(9), 100, first_four).unwrap();
        assert_eq!(files[1].1, sitemap_xml_dated(&entries(4)));
        check(&files, &entries(9), 100, first_four);
        // Both limits at once: whichever comes first ends a file
        let files =
            sitemap_files_within("https://example.com", &entries(9), 5, first_four).unwrap();
        assert_eq!(
            files[1..]
                .iter()
                .map(|(_, xml)| urls_in(xml).len())
                .collect::<Vec<_>>(),
            [4, 4, 1]
        );
        check(&files, &entries(9), 5, first_four);
        let files =
            sitemap_files_within("https://example.com", &entries(9), 3, first_four).unwrap();
        assert!(files[1..].iter().all(|(_, xml)| urls_in(xml).len() == 3));
        check(&files, &entries(9), 3, first_four);
        // The bytes are those of the file as written: an escaped & is five bytes
        let long_path = "x".repeat(300);
        let amp = vec![
            (format!("https://example.com/{long_path}?a=1&b=2"), None),
            (format!("https://example.com/{long_path}"), None),
        ];
        let whole = sitemap_xml_dated(&amp).len();
        assert_eq!(
            sitemap_files_within("https://example.com", &amp, 100, whole)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            sitemap_files_within("https://example.com", &amp, 100, whole - 1)
                .unwrap()
                .len(),
            3
        );
        // One URL that alone makes a file larger than the limit, and an index beyond the limits, stop
        let alone = sitemap_xml_dated(&entries(1)).len();
        let why =
            sitemap_files_within("https://example.com", &entries(3), 100, alone - 1).unwrap_err();
        assert!(
            why.starts_with(
                "sitemap.xml: the URL https://example.com/1 alone makes a sitemap file of"
            ),
            "{why}"
        );
        assert!(
            sitemap_files_within("https://example.com", &entries(10), 2, usize::MAX)
                .unwrap_err()
                .contains("the sitemap index would name 5 sitemap files")
        );
        assert!(sitemap_files_within("https://example.com", &entries(10), 5, usize::MAX).is_ok());
        let long = format!("https://{}.example", "a".repeat(5000));
        assert!(sitemap_files_within(&long, &entries(9), 3, 20_000).is_ok());
        assert!(sitemap_files_within(&long, &entries(9), 3, 10_000)
            .unwrap_err()
            .contains("the sitemap index would name 3 sitemap files in"));
        // The real limits: 50,000 URLs, then the next file
        let many = entries(SITEMAP_MAX_URLS + 1);
        assert_eq!(
            sitemap_files("https://example.com", &many[..SITEMAP_MAX_URLS])
                .unwrap()
                .len(),
            1
        );
        let files = sitemap_files("https://example.com", &many).unwrap();
        assert_eq!(
            names(&files),
            ["sitemap.xml", "sitemap-1.xml", "sitemap-2.xml"]
        );
        check(&files, &many, SITEMAP_MAX_URLS, SITEMAP_MAX_BYTES);
        assert_eq!(urls_in(&files[1].1).len(), SITEMAP_MAX_URLS);
        assert_eq!(SITEMAP_MAX_BYTES, 25 * 1024 * 1024);
        // The real byte limit, 25 MiB, with fewer URLs than 50,000: long URLs make a second file, the first as full as
        // the limit lets it be
        let long_urls = (1..=45_000)
            .map(|i| (format!("https://example.com/{}/{i}", "p".repeat(600)), None))
            .collect::<Vec<_>>();
        let files = sitemap_files("https://example.com", &long_urls).unwrap();
        assert_eq!(
            names(&files),
            ["sitemap.xml", "sitemap-1.xml", "sitemap-2.xml"]
        );
        check(&files, &long_urls, SITEMAP_MAX_URLS, SITEMAP_MAX_BYTES);
        let first = urls_in(&files[1].1).len();
        assert!(
            files[1].1.len() <= SITEMAP_MAX_BYTES
                && files[1].1.len() + sitemap_xml(&[long_urls[first].0.clone()]).len()
                    - SITEMAP_URLSET_START.len()
                    - SITEMAP_URLSET_END.len()
                    > SITEMAP_MAX_BYTES,
            "{}",
            files[1].1.len()
        );
        // Within 25 MiB, one file of the same URLs (as many as fit at the length of the longest)
        let fit = (SITEMAP_MAX_BYTES - SITEMAP_URLSET_START.len() - SITEMAP_URLSET_END.len())
            / (sitemap_xml(&[long_urls[44_999].0.clone()]).len()
                - SITEMAP_URLSET_START.len()
                - SITEMAP_URLSET_END.len());
        assert!(fit < first + 1 && fit > 40_000, "{fit} {first}");
        assert_eq!(
            sitemap_files("https://example.com", &long_urls[..fit])
                .unwrap()
                .len(),
            1
        );
    }

    /// `escaped_xml_len` and `sitemap_url_len` match the exact UTF-8 byte length written by `escape_xml` and `sitemap_url`
    #[test]
    fn sitemap_url_len_matches_formatted_bytes() {
        let samples = [
            "",
            "https://example.com/",
            "https://example.com/a?b=1&c=2&d=<tag>\"quote\"'apos'",
            "https://example.com/日本語/🚀/café?x=1&y='2'",
            "&<>\"'",
        ];
        for apos in ["&apos;", "&#39;", ""] {
            for s in samples {
                let mut out = String::new();
                escape_xml(s, apos, &mut out);
                assert_eq!(escaped_xml_len(s, apos), out.len(), "s={s:?} apos={apos:?}");
            }
        }
        let dates = [
            None,
            Some("2026-12-01"),
            Some("2026-12-01T09:30:00+09:00"),
            Some("2026&<>\"'"),
        ];
        for url in samples {
            for modified in dates {
                let mut out = String::new();
                sitemap_url(url, modified, &mut out);
                assert_eq!(
                    sitemap_url_len(url, modified),
                    out.len(),
                    "url={url:?} modified={modified:?}"
                );
            }
        }
    }

    /// Empty input, zero-URL limits, exact boundary splits, multi-byte URLs, and error strings match byte for byte
    #[test]
    fn sitemap_files_edge_cases_and_exact_errors() {
        let wrapper = SITEMAP_URLSET_START.len() + SITEMAP_URLSET_END.len();
        // Empty input: fits when wrapper <= max_bytes (even with max_urls == 0), errors when wrapper > max_bytes
        assert_eq!(
            sitemap_files("https://example.com", &[]),
            Ok(vec![("sitemap.xml".to_string(), sitemap_xml_dated(&[]))])
        );
        assert_eq!(
            sitemap_files_within("https://example.com", &[], 0, wrapper),
            Ok(vec![("sitemap.xml".to_string(), sitemap_xml_dated(&[]))])
        );
        let empty_err =
            sitemap_files_within("https://example.com", &[], 10, wrapper - 1).unwrap_err();
        let one_index = sitemap_index_xml(&["https://example.com/sitemap-1.xml".to_string()]);
        assert_eq!(
            empty_err,
            format!("sitemap.xml: the sitemap index would name 1 sitemap files in {} bytes, and an index may name at most 10 in {} bytes", one_index.len(), wrapper - 1)
        );
        // Non-empty input with max_urls == 0 errors on the index count, or on the single URL first if it exceeds max_bytes
        let mixed = vec![
            (
                "https://example.com/日本語?a=1&b='2'".to_string(),
                Some("2026-12-01".to_string()),
            ),
            ("https://example.com/café/🚀".to_string(), None),
            (
                "https://example.com/c?x=<y>&z=\"w\"".to_string(),
                Some("2026-12-01T09:30:00Z".to_string()),
            ),
        ];
        let zero_err =
            sitemap_files_within("https://example.com", &mixed[..1], 0, usize::MAX).unwrap_err();
        let two_index = sitemap_index_xml(&[
            "https://example.com/sitemap-1.xml".to_string(),
            "https://example.com/sitemap-2.xml".to_string(),
        ]);
        assert_eq!(
            zero_err,
            format!("sitemap.xml: the sitemap index would name 2 sitemap files in {} bytes, and an index may name at most 0 in {} bytes", two_index.len(), usize::MAX)
        );
        let first_len = sitemap_xml_dated(&mixed[..1]).len();
        let single_err =
            sitemap_files_within("https://example.com", &mixed, 0, first_len - 1).unwrap_err();
        assert_eq!(
            single_err,
            format!("sitemap.xml: the URL {} alone makes a sitemap file of {first_len} bytes, and one sitemap file may have at most {}", mixed[0].0, first_len - 1)
        );
        // Exact max_bytes and max_urls splits with XML escaping and multi-byte UTF-8
        let all_len = sitemap_xml_dated(&mixed).len();
        assert_eq!(
            sitemap_files_within("https://example.com", &mixed, 3, all_len),
            Ok(vec![("sitemap.xml".to_string(), sitemap_xml_dated(&mixed))])
        );
        let split_bytes =
            sitemap_files_within("https://example.com", &mixed, 10, all_len - 1).unwrap();
        assert_eq!(
            split_bytes,
            vec![
                ("sitemap.xml".to_string(), two_index.clone()),
                ("sitemap-1.xml".to_string(), sitemap_xml_dated(&mixed[..2])),
                ("sitemap-2.xml".to_string(), sitemap_xml_dated(&mixed[2..])),
            ]
        );
        let split_count = sitemap_files_within("https://example.com", &mixed, 2, all_len).unwrap();
        assert_eq!(split_count, split_bytes);
    }

    /// The index names the files with absolute URLs, escaped, and its files' names are told from other files
    #[test]
    fn sitemap_index_and_its_files_names() {
        assert_eq!(
            sitemap_index_xml(&["https://example.com/sitemap-1.xml".to_string(), "https://example.com/sitemap-2.xml".to_string()]),
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<sitemapindex xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n<sitemap><loc>https://example.com/sitemap-1.xml</loc></sitemap>\n<sitemap><loc>https://example.com/sitemap-2.xml</loc></sitemap>\n</sitemapindex>\n"
        );
        assert!(sitemap_index_xml(&[]).starts_with(SITEMAP_INDEX_START));
        assert_eq!(
            (sitemap_part(1), sitemap_part(12)),
            ("sitemap-1.xml".to_string(), "sitemap-12.xml".to_string())
        );
        for part in [
            "sitemap-1.xml",
            "sitemap-9.xml",
            "sitemap-10.xml",
            "sitemap-123.xml",
        ] {
            assert!(is_sitemap_part(part), "{part}");
        }
        for other in [
            "sitemap.xml",
            "sitemap-0.xml",
            "sitemap-01.xml",
            "sitemap-.xml",
            "sitemap-a.xml",
            "sitemap-1.xml.html",
            "a/sitemap-1.xml",
            "sitemap-1.XML",
            "sitemap-1-2.xml",
        ] {
            assert!(!is_sitemap_part(other), "{other}");
        }
    }

    /// Every form of date `sitemap_lastmod` accepts (also given to the schema check below)
    const LASTMOD_ACCEPTED: [&str; 9] = [
        "2026-12-01",
        "2024-02-29",
        "2000-02-29",
        "0001-01-01",
        "2026-12-01T09:30:00Z",
        "2026-12-01T23:59:59.123+09:00",
        "2026-12-01T00:00:00-05:30",
        "2026-12-01T00:00:00+14:00",
        "2026-12-01T12:00:00-14:00",
    ];

    /// A sitemap with every accepted form of date is valid against the sitemap schema, and the forms refused for the
    /// schema's sake are not. Runs when HERMET_SITEMAP_XSD names the schema file (CI gives it the copy
    /// in this repository, .github/schemas/sitemap-0.9/sitemap.xsd); needs xmllint.
    #[test]
    fn a_sitemap_with_dates_is_valid_against_the_sitemap_schema() {
        let Ok(xsd) = std::env::var("HERMET_SITEMAP_XSD") else {
            return;
        };
        let dir =
            std::env::temp_dir().join(format!("hermet-sitemap-schema-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let validate = |name: &str, xml: &str| {
            let file = dir.join(name);
            std::fs::write(&file, xml).unwrap();
            let run = std::process::Command::new("xmllint")
                .arg("--noout")
                .arg("--schema")
                .arg(&xsd)
                .arg(&file)
                .output()
                .expect("xmllint runs");
            (
                run.status.success(),
                String::from_utf8_lossy(&run.stderr).into_owned(),
            )
        };
        let mut urls: Vec<(String, Option<String>)> = LASTMOD_ACCEPTED
            .iter()
            .enumerate()
            .map(|(i, date)| {
                (
                    format!("https://example.com/{i}?a=1&b=2"),
                    Some(date.to_string()),
                )
            })
            .collect();
        urls.push(("https://example.com/undated".to_string(), None));
        let (valid, said) = validate("accepted.xml", &sitemap_xml_dated(&urls));
        assert!(valid, "{said}");
        // The schema is the one deciding: a form sitemap_lastmod refuses for its sake does not validate when written
        for refused in [
            "2026-12-01T09:30Z",
            "2026-12-01T09:30:00+15:00",
            "0000-01-01",
            "2026-02-30",
        ] {
            assert!(sitemap_lastmod(refused).is_err(), "{refused}");
            let (valid, said) = validate(
                "refused.xml",
                &sitemap_xml_dated(&[(
                    "https://example.com/".to_string(),
                    Some(refused.to_string()),
                )]),
            );
            assert!(!valid && said.contains("lastmod"), "{refused}: {said}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// <lastmod> takes a date, or a date and time with its seconds and its time zone: what is both W3C Datetime and
    /// xsd:date or xsd:dateTime. The date must exist
    #[test]
    fn a_lastmod_is_a_date_or_a_date_and_time_with_its_zone() {
        for ok in LASTMOD_ACCEPTED {
            assert_eq!(sitemap_lastmod(ok), Ok(()), "{ok}");
        }
        for (wrong, why) in [
            ("", "does not start with a date"),
            ("2026-12", "does not start with a date"),
            ("2026/12/01", "does not start with a date"),
            ("26-12-01", "does not start with a date"),
            ("2026-1-01", "does not start with a date"),
            ("2026-13-01", "the month is not 01 to 12"),
            ("2026-00-10", "the month is not 01 to 12"),
            ("2026-02-30", "no such day"),
            ("2025-02-29", "no such day"),
            ("1900-02-29", "no such day"),
            ("2026-12-00", "no such day"),
            ("0000-01-01", "there is no year 0000"),
            ("2026-12-01T09:30Z", "the time has no seconds"),
            ("2026-12-01T09:30+09:00", "the time has no seconds"),
            ("2026-12-01T09:30:00+15:00", "an offset is at most 14:00"),
            ("2026-12-01T09:30:00-14:01", "an offset is at most 14:00"),
            ("2026-12-01T09:30:00+09:60", "an offset is at most 14:00"),
            ("2026-12-01 09:30:00Z", "after the date comes T"),
            ("2026-12-01T0930Z", "after the date comes T"),
            ("2026-12-01T24:00Z", "between 00:00 and 23:59"),
            ("2026-12-01T09:60Z", "between 00:00 and 23:59"),
            ("2026-12-01T09:30:60Z", "the seconds are not 00 to 59"),
            ("2026-12-01T09:30:00.Z", "no digit follows the point"),
            ("2026-12-01T09:30:00", "a time needs its time zone"),
            ("2026-12-01T09:30", "the time has no seconds"),
            (
                "2026-12-01T09:30:00+0900",
                "the time zone is not Z or an offset",
            ),
            ("2026-12-01T09:30:00+24:00", "an offset is at most 14:00"),
            (
                "2026-12-01T09:30:00z",
                "the time zone is not Z or an offset",
            ),
            (
                "2026-12-01T09:30:00Z</lastmod>",
                "the time zone is not Z or an offset",
            ),
            ("2026-12-01\n", "after the date comes T"),
            ("２０２６-12-01", "does not start with a date"),
            ("Tuesday", "does not start with a date"),
        ] {
            let got = sitemap_lastmod(wrong).unwrap_err();
            assert!(
                got.contains(why)
                    && got.starts_with(&format!("{wrong:?} is not a date for <lastmod>")),
                "{wrong}: {got}"
            );
        }
    }

    /// Only a whole document is a document: `<head>…</head>` then `<body>`, outside comments, <template>, <style>, <script>
    /// and attribute values. The site's JS and CSS play no part (unlike check_head_placement, which needs the head string)
    #[test]
    fn a_whole_document_is_told_from_a_fragment() {
        for whole in [
            "<!doctype html><html><head><title>t</title></head><body><p>{x}</p></body></html>",
            "<!doctype html>\n<html lang=\"en\">\n<head>\n{hermet:head}\n</head>\n<body>\n<main>{main}</main>\n</body>\n</html>",
            "<HTML><HEAD></HEAD><BODY class=\"a\"></BODY></HTML>",
            "<head ></head ><body\n></body>",
        ] {
            assert!(is_document(whole), "{whole}");
        }
        for fragment in [
            "<h1>{name}</h1><p>{price}</p>",
            "",
            // Only inside a comment, a <template>, a <style>, a <script> or an attribute value
            "<!-- <head></head><body> --><p>x</p>",
            "<template><head></head><body></body></template><p>x</p>",
            "<style>/* <head></head><body> */</style><p>x</p>",
            "<script>const s = \"<head></head><body>\";</script><p>x</p>",
            "<p title=\"<head></head><body>\">x</p>",
            // <header> is not <head>
            "<header></header><body></body>",
            // Not in order, or not closed
            "<body></body><head></head>",
            "<head><body></body>",
            "<head></head><p>no body</p>",
        ] {
            assert!(!is_document(fragment), "{fragment}");
        }
    }

    #[test]
    fn line_numbers_after_scripts_point_at_the_file() {
        use super::{extract_scripts_mapped, parse_template};
        // Removing <script> shifts lines up. Map the line of an error found in the stripped HTML back to the original file (2026-11-18)
        let src = "<x-a>\n<script type=\"module\">\na();\nb();\n</script>\n<p>{ok}</p>\n<script>\nc();\n</script>\n<noscript>x</noscript>\n";
        let e = extract_scripts_mapped(src);
        let err = parse_template(&e.html).unwrap_err();
        let want = src.lines().position(|l| l.contains("<noscript>")).unwrap() + 1;
        assert_eq!(
            e.original_line(err.line),
            want,
            "line after stripping {}",
            err.line
        );
        // Lines before the script stay the same
        assert_eq!(e.original_line(1), 1);
        // With no script, lines stay the same
        let e = extract_scripts_mapped("<p>\n<noscript>x</noscript>");
        assert_eq!(e.original_line(2), 2);
    }

    #[test]
    fn script_text_inside_attribute_values_is_not_a_script() {
        use super::extract_scripts;
        // <script> and <template> inside attribute values are text to an HTML parser (2026-11-18, the same pattern as the CSS review feedback)
        let (html, scripts) =
            extract_scripts("<p title=\"<script>alert(1)</script>\">x</p><script>real()</script>");
        assert_eq!(scripts, vec!["real()".to_string()]);
        assert!(
            html.contains("title=\"<script>alert(1)</script>\""),
            "{html}"
        );
        let (_, scripts) = extract_scripts("<p title='<template>'></p><script>a()</script>");
        assert_eq!(
            scripts,
            vec!["a()".to_string()],
            "<template> in an attribute value does not change the depth"
        );
    }

    #[test]
    fn tags_are_read_like_html() {
        use super::{check_comments, check_scripts, extract_scripts, scope_file};
        // A ' inside an unquoted value is an ordinary character. The <style> and <script> after it are read (2026-11-18, fixed after review feedback)
        let s = scope_file(
            "pages/A.html",
            "<img alt=Bob's><style>.a{color:red}</style><p class=\"a\">",
        )
        .unwrap();
        assert!(
            s.css.contains("color:red") && !s.html.contains("<style"),
            "{s:?}"
        );
        assert_eq!(
            extract_scripts("<img alt=Bob's><script>customElements.define()</script>").1,
            vec!["customElements.define()".to_string()]
        );
        // <template>, <script>, and <!-- inside attribute values are text for the checks too
        assert!(check_scripts("<p title='<template>'></p><script>a()</script>").is_ok());
        assert!(check_scripts("<p title=\"<script>\"></p>").is_ok());
        assert!(check_comments("<p title=\"<!--\"></p>").is_ok());
        // Names run to their boundary: <script-loader> and <template-row> are not <script> and <template>
        assert_eq!(
            extract_scripts("<script-loader>hi</script-loader>").1,
            Vec::<String>::new()
        );
        assert!(check_scripts("<template-row><script>a()</script></template-row>").is_ok());
        assert_eq!(
            extract_scripts("<template-row><script>a()</script></template-row>").1,
            vec!["a()".to_string()]
        );
        // For a script inside a real template, both behave the same (the check rejects it, extraction does not take it)
        assert!(check_scripts("<template><script>a()</script></template>").is_err());
        assert!(extract_scripts("<template><script>a()</script></template>")
            .1
            .is_empty());
    }

    #[test]
    fn data_islands_only_from_attributes() {
        // Text in the body or in comments is not picked up; single-quoted, uppercase, and unquoted attributes are (what a browser's [data-island="…"] matches)
        let html = "<p>body text that says data-island=\"cart\"</p><!-- <div data-island=\"c\"> --><div data-island='a'></div><div DATA-ISLAND=\"b\"></div><div class=\"x\" data-island=d></div>";
        assert_eq!(data_islands(html), vec!["a", "b", "d"]);
        assert_eq!(
            data_islands("<div title=\" data-island=&quot;x&quot;\" data-island=\"y\"></div>"),
            vec!["y"]
        );
    }

    #[test]
    fn rcdata_and_noscript() {
        // Comments inside <textarea> or <title> cannot make text and attributes be read differently
        for bad in [
            "<textarea><!--</textarea><p title=\"-->{x}\"></p>",
            "<title><!--</title><p title=\"-->{x}\"></p>",
            "<noscript><!--</noscript><p title=\"-->{x}\"></p>",
            "<noscript>x</noscript>",
            "<textarea>{x}",
            "<title>a <b>b</b></title>",
            "<title>{hermet:head}</title>",
        ] {
            assert!(parse_template(bad).is_err(), "{bad}");
        }
        // Interpolation inside uses attribute escaping (Markup and TrustedHtml are rejected by type)
        assert_eq!(
            parse_template("<title>{t} | shop</title><textarea name=\"m\">{body}</textarea>")
                .unwrap(),
            vec![
                Part::Lit("<title>".into()),
                Part::Attr("t".into()),
                Part::Lit(" | shop</title><textarea name=\"m\">".into()),
                Part::Attr("body".into()),
                Part::Lit("</textarea>".into())
            ]
        );
        assert!(parse_template("<title>a &amp; b</title>").is_ok());
    }

    #[test]
    fn script_and_style_forms() {
        for bad in [
            "<svg><script/><p>{a}</p></svg>",
            "<svg><style /><p>{a}</p></svg>",
            "<script>x",
            "<style>a{}",
            "<template shadowrootmode=\"open\"><script>alert(1)</script></template>",
        ] {
            assert!(check_scripts(bad).is_err(), "{bad}");
            assert!(parse_template(bad).is_err(), "{bad}");
        }
        // End tags with whitespace can also be extracted (in a file under pages/, the build counts them and stops)
        let (_, scripts) = extract_scripts("<p>a</p><script>x</script ><p>b</p>");
        assert_eq!(scripts, vec!["x".to_string()]);
        assert!(check_scripts("<template shadowrootmode=\"open\"><style>a{}</style></template><script type=\"module\">x</script>").is_ok());
    }

    #[test]
    fn data_island_attribute_form() {
        assert!(parse_template("<div data-island=\"cart\">…</div>").is_ok());
        for bad in [
            "<div data-island='cart'></div>",
            "<div DATA-ISLAND=\"cart\"></div>",
            "<div data-island=\"{name}\"></div>",
            "<div data-island=cart></div>",
            "<div data-island=\"\"></div>",
        ] {
            assert!(parse_template(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn head_placement() {
        let head = "<script>HP</script>";
        let ok = |h: &str| check_head_placement(h, head);
        assert!(ok("<!doctype html><html><head><meta charset=\"utf-8\"><script>HP</script></head><body></body></html>").is_ok());
        assert!(ok("<html><HEAD lang=\"ja\"><style>a{}</style><script>HP</script></HEAD><body></body></html>").is_ok());
        // Inside <head>, it runs once the <template> is closed
        assert!(ok("<head><template><p>x</p></template><script>HP</script></head>").is_ok());
        // Do not count </header> as </head>, or </template-card> as </template> (check the name boundary)
        assert!(ok("<head><template id=\"t\"><header>Logo</header></template><script>HP</script></head><body></body>").is_ok());
        // </head> inside an attribute value is not an end tag
        assert!(ok("<head><meta name=\"description\" content=\"explaining </head> in HTML\"><script>HP</script></head><body></body>").is_ok());
        assert!(
            ok("<head><meta content='<template>'><script>HP</script></head><body></body>").is_ok()
        );
        // Tags inside comments are not counted (a template that kept an old <head> in a comment)
        assert!(ok("<!-- <head><title>old</title></head> --><head><!-- </head> --><script>HP</script></head><body></body>").is_ok());
        for (bad, why) in [
            ("<head></head><body><p>x</p></body>", "missing"),
            ("<head><template><script>HP</script></template></head>", "inside <template>"),
            ("<head><noscript><script>HP</script></noscript></head>", "inside <noscript>"),
            ("<head></head><body><script>HP</script></body>", "outside <head>"),
            ("<body><script>HP</script></body>", "no <head>"),
            ("<head><script>HP</script><script>HP</script></head>", "twice"),
            ("<head><style>.x::after{content:\"<head>\"}</style></head><body><script>HP</script></body>", "<head> inside <style> is not counted"),
            // If </head> is omitted, the browser closes <head> at <body>. It is not read as <head> to the end
            ("<head><meta charset=\"utf-8\"><body><script>HP</script></body>", "no </head>"),
            ("<head><meta charset=\"utf-8\"><body><script>HP</script></head></body>", "</head> after <body>"),
            ("<head><header><script>HP</script></header>", "</header> is not </head>"),
            ("<head><template><x-card></template-card><script>HP</script></template></head>", "</template-card> is not </template>"),
            ("<head><!-- </head> --></head><body><script>HP</script></body>", "</head> inside a comment is not counted"),
        ] {
            assert!(ok(bad).is_err(), "{why}: {bad}");
        }
        // If the string to place is empty (the build produces no JS), do not check
        assert!(check_head_placement("<p>x</p>", "").is_ok());
    }

    #[test]
    fn shared_renderer_html_checks() {
        let head = "<script>HP</script>";
        let page = |head_part: &str, body: &str| {
            format!("<!doctype html><html><head>{head_part}</head><body>{body}</body></html>")
        };
        // What is returned stops just before the last </body>
        assert_eq!(
            check_rendered_html(&page(head, "<p>x</p>"), &[], head),
            Ok("<!doctype html><html><head><script>HP</script></head><body><p>x</p>")
        );
        // Even a page with 0 Server Islands checks {hermet:head} if there is JS (before, only pages with registered Islands were checked)
        let e = check_rendered_html(&page("", "<p>x</p>"), &[], head).unwrap_err();
        assert!(e.contains("{hermet:head}"), "{e}");
        // Anything after </body> is not sent, so it is not counted
        let after = format!("<!doctype html><html><head></head><body><p>x</p></body>{head}</html>");
        assert!(check_rendered_html(&after, &[], head).is_err());
        let placeholder_after = format!(
            "<!doctype html><html><head>{head}</head><body></body><div data-island=\"cart\"></div>"
        );
        assert!(check_rendered_html(&placeholder_after, &["cart"], head)
            .unwrap_err()
            .contains("placeholder"));
        // Placeholders and registrations
        assert!(check_rendered_html(
            &page(head, "<div data-island=\"cart\"></div>"),
            &["cart"],
            head
        )
        .is_ok());
        assert!(
            check_rendered_html(&page(head, "<div data-island=\"cart\"></div>"), &[], head)
                .is_err()
        );
        // A site without JS (empty head) does not require {hermet:head}
        assert!(check_rendered_html(&page("", "<p>x</p>"), &[], "").is_ok());
        // Placeholders inside <template> are not counted (querySelector does not search there, so no fragment arrives). If registered, it is "missing placeholder"
        let in_template = page(
            head,
            "<template><div data-island=\"cart\"></div></template>",
        );
        assert!(check_rendered_html(&in_template, &["cart"], head)
            .unwrap_err()
            .contains("placeholder"));
        assert!(check_rendered_html(&in_template, &[], head).is_ok());
        let in_shadow = page(head, "<x-box><template shadowrootmode=\"open\"><div data-island=\"cart\"></div></template></x-box>");
        assert!(check_rendered_html(&in_shadow, &["cart"], head).is_err());
        // Placeholders after a closed nested <template> are counted
        assert!(check_rendered_html(
            &page(
                head,
                "<template><template></template></template><div data-island=\"cart\"></div>"
            ),
            &["cart"],
            head
        )
        .is_ok());
        // On a page that omits </body>, do not cut at the text </body> inside an attribute value
        let attr_body =
            format!("<html><head>{head}</head><body><a title=\"</body>\" href=\"/x\">x</a>");
        assert_eq!(
            check_rendered_html(&attr_body, &[], head),
            Ok(attr_body.as_str())
        );
        // The last </body> is cut even in uppercase or with whitespace. Do not cut at the text </body> inside <style>
        let upper = format!("<html><head>{head}</head><body><p>x</p></BODY ></html>");
        assert_eq!(
            check_rendered_html(&upper, &[], head),
            Ok(&upper[..upper.find("</BODY").unwrap()])
        );
        let in_style = format!(
            "<html><head>{head}<style>p::after{{content:\"</body>\"}}</style></head><body><p>x</p>"
        );
        assert_eq!(
            check_rendered_html(&in_style, &[], head),
            Ok(in_style.as_str())
        );
    }

    #[test]
    fn data_islands_skip_style_and_script() {
        let html = concat!(
            "<style>.x::after { content: \" data-island=\\\"fake\\\"\"; }</style>",
            "<script>document.querySelector(' data-island=\"also-fake\"')</script>",
            "<STYLE media=\"all\"> data-island=\"upper\" </STYLE>",
            "<div data-island=\"cart\">…</div><styles data-island=\"real\"></styles>",
            "<p>日本語 data-island=\"text\"</p>"
        );
        // Nothing inside <style> or <script> is picked up. <styles> is a different name, so its attribute is picked up.
        // Body text (inside <p>) is not picked up (text escaping does not change ", so a value may contain it. Fixed 2026-11-18)
        assert_eq!(data_islands(html), vec!["cart", "real"]);
        assert_eq!(data_islands("<head><script>const a = '[data-island=\"' + n;</script></head><main data-island=\"x\"></main>"), vec!["x"]);
    }

    use super::*;

    /// What counts as a placeholder (the rule the README gives): a lowercase name between braces and nothing else
    #[test]
    fn a_placeholder_is_a_lowercase_name_between_braces() {
        for (text, inner) in [
            ("{title}", "title"),
            ("{item_count}", "item_count"),
            ("{_x}", "_x"),
            ("{a1}", "a1"),
            ("{hermet:head}", "hermet:head"),
        ] {
            assert_eq!(placeholder(text, 0), Some((inner, text.len())), "{text}");
        }
        // Left as text: empty, spaces, an uppercase letter, a leading digit, other characters, no closing brace, a brace escaped as a character reference
        for text in [
            "{}",
            "{ message }",
            "{message }",
            "{Load}",
            "{loadPage}",
            "{1st}",
            "{a-b}",
            "{a.b}",
            "{a:b}",
            "{load",
            "App {",
            "&#123;load}",
        ] {
            assert!(!has_placeholder(text), "{text}");
        }
        // The closing brace needs no escape, and a placeholder later in the same text is still one
        assert!(has_placeholder("&#123;load} and {title}"));
    }

    #[test]
    fn fixed_files_kinds_and_names() {
        for (rel, kind) in [
            ("favicon.ico", FixedKind::Image),
            ("icons/app-192.png", FixedKind::Image),
            ("og.jpg", FixedKind::Image),
            ("favicon.svg", FixedKind::Image),
            ("app.webmanifest", FixedKind::Manifest),
            ("robots.txt", FixedKind::Text),
            (".well-known/security.txt", FixedKind::Text),
            ("sitemap.xml", FixedKind::Xml),
        ] {
            assert_eq!(fixed_kind(rel), Some(kind), "{rel}");
            assert!(fixed_rel_ok(rel), "{rel}");
        }
        // Not served from public/: documents and code, files without an extension (the rule files of Static Assets), fonts, uppercase extensions
        for rel in [
            "index.html",
            "sw.js",
            "site.css",
            "data.json",
            "_headers",
            "_redirects",
            "_worker.js",
            "font.woff2",
            "FAVICON.ICO",
            "a.SVG",
            "page.xhtml",
            "a.svgz",
        ] {
            assert_eq!(fixed_kind(rel), None, "{rel}");
        }
        for rel in [
            "",
            "assets/a.png",
            "static/a.png",
            "__hermet/a.txt",
            ".hidden.txt",
            ".git/a.txt",
            "a/.well-known/b.txt",
            ".well-known",
            ".well-known/",
            ".well-known/.x.txt",
            "a b.png",
            "a//b.png",
            "../a.png",
            "/a.png",
            "_worker.js/a.png",
            "_worker.js.png",
            "_worker.jsx/a.txt",
        ] {
            assert!(!fixed_rel_ok(rel), "{rel}");
        }
    }

    fn lit(s: &str) -> Part {
        Part::Lit(s.to_string())
    }

    #[test]
    fn text_and_attr() {
        let parts = parse_template(r#"<p class="a {kind}">{name}</p>"#).unwrap();
        assert_eq!(
            parts,
            vec![
                lit(r#"<p class="a "#),
                Part::Attr("kind".into()),
                lit(r#"">"#),
                Part::Text("name".into()),
                lit("</p>")
            ]
        );
    }

    #[test]
    fn url_attr_takes_whole_value() {
        let parts = parse_template(r#"<a href="{back}">x</a>"#).unwrap();
        assert_eq!(
            parts,
            vec![
                lit(r#"<a href=""#),
                Part::Url("back".into()),
                lit(r#"">x</a>"#)
            ]
        );
        assert!(parse_template(r#"<a href="/p/{id}">x</a>"#).is_err());
        assert_eq!(
            parse_template(r#"<a href="/fixed">x</a>"#).unwrap(),
            vec![lit(r#"<a href=""#), Part::BasePath, lit(r#"/fixed">x</a>"#)]
        );
    }

    /// The URL of each candidate of a srcset is one {field}; the descriptors are text (#242)
    #[test]
    fn srcset_takes_one_field_for_each_candidate() {
        let url = |f: &str| Part::SrcsetUrl(f.into());
        let (parts, offsets) =
            parse_template_with_offsets(r#"<img src="{a}" srcset="{a} 1x, {b} 2x" alt="">"#)
                .unwrap();
        assert_eq!(
            parts,
            vec![
                lit(r#"<img src=""#),
                Part::Url("a".into()),
                lit(r#"" srcset=""#),
                url("a"),
                lit(" 1x, "),
                url("b"),
                lit(r#" 2x" alt="">"#)
            ]
        );
        assert_eq!(offsets, [10, 23, 31]);
        for (ok, count) in [
            ("{a}", 1),
            ("{a}, {b} 2x", 2),
            ("{a} ,{b} 2x", 2),
            ("{a} 1x,{b} 1.5x,{c} 3x", 3),
            ("\n  {a} 640w,\n  {b} 1280w\n", 2),
        ] {
            for template in [
                format!("<img srcset=\"{ok}\">"),
                format!("<picture><SOURCE SRCSET='{ok}'><img src=\"/a.png\"></picture>"),
            ] {
                let parts =
                    parse_template(&template).unwrap_or_else(|e| panic!("{template}: {}", e.msg));
                assert_eq!(
                    parts
                        .iter()
                        .filter(|part| match part {
                            Part::Srcset(_) => ok == "{a}",
                            part => matches!(part, Part::SrcsetUrl(_)),
                        })
                        .count(),
                    count,
                    "{template}"
                );
                // The text around the fields stays as it was written
                let back: String = parts
                    .iter()
                    .map(|part| match part {
                        Part::Lit(s) => s.clone(),
                        Part::SrcsetUrl(f) | Part::Srcset(f) => format!("{{{f}}}"),
                        // <img src="/a.png">
                        Part::BasePath => String::new(),
                        other => panic!("{other:?}"),
                    })
                    .collect();
                assert_eq!(back, template);
            }
        }
        for (bad, why) in [
            // Each candidate is one {field}
            ("/a.png 1x, {b} 2x", "each candidate is one {field}"),
            ("{a} 1x, /b.png 2x", "each candidate is one {field}"),
            ("/img/{a} 1x", "each candidate is one {field}"),
            ("{a} 1x,", "each candidate is one {field}"),
            (", {a} 1x", "each candidate is one {field}"),
            ("{a} 1x,, {b} 2x", "each candidate is one {field}"),
            ("{a}.png 1x", "write a space between {a}"),
            ("{a}{b} 1x", "write a space between {a}"),
            ("{a}1x", "write a space between {a}"),
            (
                "{hermet:head} 1x",
                "{hermet:head} is written only in <head>",
            ),
            // The browser would read "a.png,b.png" as one URL
            ("{a},{b} 2x", "write a space after the comma"),
            // The descriptor is text: a width or a density, above 0
            ("{a} {width}w", "is not a descriptor"),
            ("{a} {b}", "is not a descriptor"),
            ("{a} 0x", "is not a descriptor"),
            ("{a} 0w", "is not a descriptor"),
            ("{a} -1x", "is not a descriptor"),
            ("{a} +2x", "is not a descriptor"),
            ("{a} 1.5w", "is not a descriptor"),
            ("{a} 1.x", "is not a descriptor"),
            ("{a} 2X", "is not a descriptor"),
            ("{a} 640", "is not a descriptor"),
            ("{a} 480h", "is not a descriptor"),
            ("{a} 99999999999w", "is not a descriptor"),
            ("{a} 2x&#44;", "is not a descriptor"),
            ("{a} 640w 480h", "has one descriptor"),
            ("{a} 1x {b} 2x", "has one descriptor"),
            // One kind of descriptor, each once
            ("{a} 640w, {b} 2x", "not both"),
            ("{a}, {b} 640w", "not both"),
            ("{a} 2x, {b} 2x", "the descriptor 2x"),
            ("{a} 640w, {b} 0640w", "the descriptor 640w"),
            ("{a}, {b} 1x", "the descriptor 1x"),
            ("{a} 1.0x, {b}", "the descriptor 1x"),
        ] {
            let found = parse_template(&format!("<img srcset=\"{bad}\">")).expect_err(bad);
            assert!(found.msg.contains(why), "{bad}: {}", found.msg);
        }
        // The line of the candidate, in a list on several lines
        assert_eq!(
            parse_template("<img\n srcset=\"{a} 1x,\n {b} 1x\">")
                .unwrap_err()
                .line,
            3
        );
        // Only <img> and <source>, and not imagesrcset
        for bad in [
            r#"<div srcset="{a} 1x"></div>"#,
            r#"<link rel="preload" as="image" imagesrcset="{a} 1x">"#,
            "<img srcset={a}>",
        ] {
            assert!(parse_template(bad).is_err(), "{bad}");
        }
    }

    /// xlink:href is a URL; imagesrcset and <meta> with http-equiv cannot be interpolated (2026-11-21, review feedback)
    #[test]
    fn url_lists_and_meta_refresh() {
        let parts = parse_template(r#"<svg><a xlink:href="{back}">x</a></svg>"#).unwrap();
        assert_eq!(
            parts,
            vec![
                lit(r#"<svg><a xlink:href=""#),
                Part::Url("back".into()),
                lit(r#"">x</a></svg>"#)
            ]
        );
        assert!(parse_template(r#"<svg><a XLINK:HREF="/p/{id}">x</a></svg>"#).is_err());
        for bad in [
            r#"<link rel="preload" as="image" imagesrcset="{a}">"#,
            r#"<meta http-equiv="refresh" content="0;url={to}">"#,
            r#"<meta content="0;url={to}" http-equiv="refresh">"#,
            r#"<meta HTTP-EQUIV="refresh" content="{s}">"#,
            r#"<meta http-equiv="{h}" content="x">"#,
        ] {
            assert!(parse_template(bad).is_err(), "{bad}");
        }
        // SVG animation (set, animate, animateMotion, animateTransform) cannot take interpolation in any attribute
        for bad in [
            r#"<svg><a href="/a"><set attributeName="{attr}" to="/b"/></a></svg>"#,
            r#"<svg><a href="/a"><set attributeName="href" to="{to}"/></a></svg>"#,
            r#"<svg><a href="/a"><animate attributeName="href" values="/a;{to}" dur="1s"/></a></svg>"#,
            r#"<svg><a href="/a"><animate attributeName="href" from="{f}" by="x"/></a></svg>"#,
            r#"<svg><path d="M0 0"><animateMotion path="{p}" dur="1s"/></path></svg>"#,
            r#"<svg><g><animateTransform attributeName="transform" type="rotate" to="{deg}"/></g></svg>"#,
            r#"<svg><a href="/a"><SET ATTRIBUTENAME="href" TO="{to}"/></a></svg>"#,
        ] {
            assert!(parse_template(bad).is_err(), "{bad}");
        }
        // Fixed-value srcset and http-equiv, interpolation into content of <meta> with name, and fixed-value animation are allowed
        for ok in [
            r#"<img src="{a}" srcset="/a.png 1x, /a@2x.png 2x" alt="">"#,
            r#"<meta http-equiv="content-language" content="ja">"#,
            r#"<meta name="description" content="{desc}">"#,
            r#"<svg><a href="{to}"><set attributeName="fill" to="red" begin="mouseover"/><animate attributeName="opacity" values="0;1" dur="1s"/></a></svg>"#,
        ] {
            assert!(parse_template(ok).is_ok(), "{ok}");
        }
    }

    #[test]
    fn rejects_what_browsers_read_differently() {
        // Forms found by the V11 fuzzing and differential testing against browsers (plan 10.3)
        for bad in [
            "<{tag}>",
            "</{tag}>",
            "a<{x}",
            "&{x}",
            "<p title=\"&{x}\">",
            "<![CDATA[{x}]]>",
            "<!x>",
            "<?xml?>",
            "</ x>",
            "</1>",
            "<xmp>{x}</xmp>",
            "<iframe>{x}</iframe>",
            "<noembed>x</noembed>",
            "<noframes>x</noframes>",
            "<plaintext>",
            "</p title=\"{x}\">",
            "</p x>",
        ] {
            assert!(parse_template(bad).is_err(), "{bad}");
        }
        for ok in [
            "<!DOCTYPE html><p>{x}</p>",
            "<!doctype html>",
            "</>",
            "a &amp; {x}",
            "a & b {x}",
            "<p>&lt;{x}</p>",
            "1 < 2",
        ] {
            assert!(parse_template(ok).is_ok(), "{ok}");
        }
    }

    #[test]
    fn rejects_unsafe_places() {
        for bad in [
            "<p class={kind}>x</p>",
            "<p {kind}>x</p>",
            r#"<p onclick="go()">x</p>"#,
            r#"<p style="color:red">x</p>"#,
            r#"<p title="{hermet:head}">x</p>"#,
            "<p title=\"x>",
        ] {
            assert!(parse_template(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn placeholder_nesting_finds_a_placeholder_inside_another_and_the_fields_inside_placeholders() {
        let read = |src: &str| super::placeholder_nesting(&super::parse_template(src).unwrap());
        // Side by side: nothing
        assert_eq!(
            read("<div data-island=\"a\"><p>x</p></div>\n<div data-island=\"b\"></div>"),
            super::PlaceholderNesting::default()
        );
        // Inside: the outer, the inner and the inner's line
        let nested = read("<main>\n<div data-island=\"outer\">\n  <span data-island=\"inner\"></span>\n</div>\n</main>");
        assert_eq!(nested.nested, Some(("outer".into(), "inner".into(), 3)));
        // A <p> a browser closes before the next block, and an unclosed <li>, are not parents
        assert_eq!(
            read("<p data-island=\"a\">x\n<div data-island=\"b\"></div>").nested,
            None
        );
        assert_eq!(
            read("<ul><li data-island=\"a\">x<li data-island=\"b\">y</ul>").nested,
            None
        );
        // Void elements and /> do not open
        assert_eq!(
            read("<img data-island=\"a\" alt=\"\"><div data-island=\"b\"></div>").nested,
            None
        );
        assert_eq!(
            read("<svg><g data-island=\"a\"/><g data-island=\"b\"/></svg>").nested,
            None
        );
        // Not read inside <template>, comments and <script>
        assert_eq!(read("<div data-island=\"a\"><template><i data-island=\"b\"></i></template><!-- <i data-island=\"c\"> --></div>").nested, None);
        // Fields as element content inside a placeholder; one inside an attribute, or outside, is not listed
        let fields = read("<header data-island=\"h\"><p>{loading}</p></header>\n<main title=\"{title}\">{main}</main>\n<div data-island=\"d\"><a class=\"{cls}\">{loading}</a></div>");
        assert_eq!(fields.fields_in_placeholders, vec!["loading".to_string()]);
        assert_eq!(fields.nested, None);
        // A field inside <template> is not read, and the ones after it keep their own names (review, 2026-11-27)
        let after = read("<template>{label}</template>\n<div data-island=\"header\">{main}</div>");
        assert_eq!(after.fields_in_placeholders, vec!["main".to_string()]);
        // A browser closes a <p> before <ul>, <table>, <li> and the like: side by side, not nested (review, 2026-11-27)
        assert_eq!(
            read("<p data-island=\"intro\">a\n<ul data-island=\"items\"><li>b</li></ul>").nested,
            None
        );
        // <table> closes it only in no-quirks mode: a document with <!doctype html> (review, 2026-11-27). Without it (a
        // fragment, or a document in quirks mode, or another doctype) the <p> stays open and the <table> is inside it
        let table =
            "<p data-island=\"intro\">a\n<table data-island=\"t\"><tr><td>b</td></tr></table>";
        for doctype in [
            "<!doctype html>\n",
            "<!DOCTYPE HTML>\n",
            "<!-- c -->\n<!doctype html>\n",
            "<!doctype html system \"about:legacy-compat\">\n",
        ] {
            let doc =
                format!("{doctype}<html><head><title>t</title></head><body>{table}</body></html>");
            assert_eq!(read(&doc).nested, None, "{doctype}");
        }
        for quirks in [
            "",
            "<html>",
            "<!doctype html public \"-//W3C//DTD HTML 4.01 Transitional//EN\">\n",
        ] {
            let doc =
                format!("{quirks}<html><head><title>t</title></head><body>{table}</body></html>");
            assert_eq!(
                read(&doc).nested.map(|(o, i, _)| (o, i)),
                Some(("intro".into(), "t".into())),
                "{quirks:?}"
            );
        }
        assert_eq!(
            read(table).nested.map(|(o, i, _)| (o, i)),
            Some(("intro".into(), "t".into()))
        );
        // A fragment that starts with <!doctype html> is still a fragment: nested (review, 2026-11-27)
        assert_eq!(
            read(&format!("<!doctype html>\n{table}"))
                .nested
                .map(|(o, i, _)| (o, i)),
            Some(("intro".into(), "t".into()))
        );
        // But a placeholder inside an element that does not close it still is
        assert_eq!(
            read("<p data-island=\"intro\">a <span data-island=\"s\">b</span></p>").nested,
            Some(("intro".into(), "s".into(), 1))
        );
        // Text with characters of more than one byte before, between and inside placeholders
        let wide = read("<p>条文・前文…</p>\n<div data-island=\"a\">読み込み中…{x}</div>\n<div data-island=\"b\">…</div>");
        assert_eq!(
            (wide.nested, wide.fields_in_placeholders),
            (None, vec!["x".to_string()])
        );
    }

    #[test]
    fn data_islands_match_registration() {
        let html = r#"<header><span class="a" data-island="header">…</span></header><main><div data-island="cart">…</div><p data-island-x="no">x</p><p>data-island="text"</p></main>"#;
        assert_eq!(data_islands(html), vec!["header", "cart"]);
        assert!(check_islands(html, &["header", "cart"]).is_ok());
        assert!(check_islands(html, &["cart", "header"]).is_ok());
        let missing = check_islands(html, &["cart"]).unwrap_err();
        assert!(
            missing.contains("header") && missing.contains("has no registered Island"),
            "{missing}"
        );
        let typo = check_islands(html, &["header", "cart", "cartt"]).unwrap_err();
        assert!(typo.contains("cartt"), "{typo}");
        let dup =
            check_islands(r#"<i data-island="a"></i><i data-island="a"></i>"#, &["a"]).unwrap_err();
        assert!(dup.contains("more than once"), "{dup}");
        assert!(check_islands("<p>none</p>", &[]).is_ok());
    }

    #[test]
    fn comments_must_not_hide_tags() {
        assert!(check_comments("<p>a</p><!-- an ordinary comment --><p>b</p>").is_ok());
        assert!(check_comments("<style>a{}</style><script>x()</script>").is_ok());
        for bad in [
            "<!-- <script>alert(1)</script> -->",
            "<!-- example: <SCRIPT src=x> -->",
            "<p>\n</p><!-- <style>p{}</style> -->",
            "<!-- <template shadowrootmode=open> -->",
            "<!-- </script> -->",
            "<p>a</p><!-- not closed",
        ] {
            assert!(check_comments(bad).is_err(), "{bad}");
        }
        assert_eq!(
            check_comments("<p>\n</p>\n<!-- <style> -->")
                .unwrap_err()
                .line,
            3
        );
    }

    #[test]
    fn script_and_style_are_literal() {
        let src = "<style>:host{display:block}</style><script>const {a} = b;</script>";
        assert_eq!(parse_template(src).unwrap(), vec![lit(src)]);
    }

    #[test]
    fn braces_that_are_not_placeholders() {
        let src = "<p>{ not } {Not} {a-b} {}</p><!-- {skipped} -->";
        assert_eq!(parse_template(src).unwrap(), vec![lit(src)]);
    }

    #[test]
    fn comments_a_browser_ends_early_are_refused() {
        // A browser ends these comments before the next `-->`, so the div would be a real element that the Island count skips
        for src in [
            "<!--><div data-island=\"cart\"></div><!-- x -->",
            "<!---><div data-island=\"cart\"></div><!-- x -->",
            "<!-- a --!><div data-island=\"cart\"></div><!-- x -->",
            "<p>\n</p><!--> -->",
        ] {
            assert!(parse_template(src).is_err(), "parse_template: {src}");
            assert!(check_comments(src).is_err(), "check_comments: {src}");
        }
        assert_eq!(check_comments("<p>\n</p><!--> -->").unwrap_err().line, 2);
        assert!(
            parse_template("<!----!><div data-island=\"cart\"></div><!-- x -->").is_err()
                && check_comments("<!----!><i></i><!-- x -->").is_err()
        );
        for src in [
            "<!----><p>x</p>",
            "<!-- a - b -- c --><p>x</p>",
            "<!-- ! > --><p>x</p>",
            "<p title=\"<!-->\"></p>",
            "<!--!> --><p>x</p>",
            "<!--!--><p>x</p>",
        ] {
            assert!(parse_template(src).is_ok(), "parse_template: {src}");
            assert!(check_comments(src).is_ok(), "check_comments: {src}");
        }
    }

    #[test]
    fn head_directive_and_error_line() {
        assert_eq!(
            parse_template("<head>{hermet:head}</head>").unwrap()[1],
            Part::Head
        );
        assert_eq!(parse_template("<p>\n<i>\n<b {x}>").unwrap_err().line, 3);
    }

    #[test]
    fn scripts_outside_template_are_extracted() {
        let src = "<x-a><template shadowrootmode=\"open\"><style>a{}</style><script>in</script></template></x-a>\n<script type=\"module\">out</script>\n";
        let (html, scripts) = extract_scripts(src);
        assert_eq!(scripts, vec!["out".to_string()]);
        assert!(html.contains("<script>in</script>") && !html.contains("out"));
        assert_eq!(styles(src), vec!["a{}".to_string()]);
        // End tags followed by more name characters (</style-x>, </styles>) do not close. <style-x> is not <style>
        assert_eq!(
            styles("<style>a{}</style-x>b{}</style><style-x>c</style-x>"),
            vec!["a{}</style-x>b{}".to_string()]
        );
    }

    /// Reads RCDATA (title, textarea) and script/style end tags to the end of the name, as browsers do (2026-11-20, review feedback)
    #[test]
    fn end_tags_need_the_whole_name() {
        // </title-x> is not an end tag, so the < after it is rejected as content (before, it was read as closed at </title-x> and got out of sync)
        assert!(parse_template("<title>a</title-x><b>{x}</b></title>").is_err());
        assert!(parse_template("<textarea>a</textareas><p>{x}</p></textarea>").is_err());
        // Content with no end tag is rejected
        assert!(parse_template("<title>a</title-x>").is_err());
        // End tags with whitespace or in uppercase are end tags
        assert_eq!(
            parse_template("<title>{t}</TITLE ><p>{x}</p>").unwrap(),
            vec![
                Part::Lit("<title>".into()),
                Part::Attr("t".into()),
                Part::Lit("</TITLE ><p>".into()),
                Part::Text("x".into()),
                Part::Lit("</p>".into())
            ]
        );
        // An end tag with the right name but not closed by >, or with attributes after the name, is rejected (2026-11-21, added after review)
        for bad in [
            "<title>a</title",
            "<title>a</title x>",
            "<textarea>a</textarea\n<p>{x}</p>",
            "<style>a{}</style x>",
            "<script>a()</script\n<p>",
        ] {
            assert!(parse_template(bad).is_err(), "{bad:?}");
        }
        for bad in [
            "<script>a()</script",
            "<script>a()</script\n<p>x</p>",
            "<style>a{}</style x>",
            "<script>a()</script/>",
        ] {
            assert!(check_scripts(bad).is_err(), "{bad:?}");
        }
        assert!(check_scripts("<script>a()</SCRIPT \n><style>a{}</style>").is_ok());
        // CSS extraction (scope_file) works the same way
        assert!(scope_file(
            "pages/A.html",
            "<style>.a{color:red}</style x><p class=\"a\">x</p>"
        )
        .is_err());
        assert!(scope_file(
            "pages/A.html",
            "<style>.a{color:red}</style\n<p class=\"a\">x</p>"
        )
        .is_err());
        assert!(scope_file(
            "pages/A.html",
            "<style>.a{color:red}</STYLE ><p class=\"a\">x</p>"
        )
        .is_ok());
        // </style-x> inside <style> is content. Interpolation syntax after it is not interpreted
        assert_eq!(
            parse_template("<style>a{}</style-x>{x}</style>").unwrap(),
            vec![Part::Lit("<style>a{}</style-x>{x}</style>".into())]
        );
    }

    #[test]
    fn leading_equals_attribute_is_rejected_and_tokenized_like_html() {
        for bad in [
            "<p =\"x {y} \">a</p>",
            "<div =\" onclick=alert(1) \">a</div>",
            "<div =\" style=color:red \">a</div>",
            "<div =\" data-island=x \">a</div>",
            "<p =x>a</p>",
            "<p a=\"1\" =\"2\">a</p>",
            "<p a=\"1\"=\"{y} \">a</p>",
            "<p/=\"{y} \">a</p>",
            "<p:a=\"x {y} \">a</p>",
            "<p.=\"x {y} \">a</p>",
            "<p_x=\"a {y} \">a</p>",
            "<p\"=\"x {y} \">a</p>",
        ] {
            assert!(parse_template(bad).is_err(), "{bad:?}");
        }
        // In HTML tokenization, a leading '=' starts an attribute name and '"' is ordinary inside it,
        // so data-island="x" after whitespace is a separate attribute rather than part of a quoted value.
        assert_eq!(
            data_islands("<div =\" data-island=\"x\" \"></div>"),
            vec!["x"]
        );
        let nesting = placeholder_nesting(&[Part::Lit(
            "<div data-island=\"outer\"><span =\" data-island=\"inner\" \"></span></div>".into(),
        )]);
        assert_eq!(nesting.nested, Some(("outer".into(), "inner".into(), 1)));
    }

    #[test]
    fn hmac_and_session_keys() {
        // RFC 4231, test cases 1, 2, 3 and 6 (a key longer than a block)
        assert_eq!(
            hex(&hmac_sha256(&[0x0b; 20], b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hex(&hmac_sha256(&[0xaa; 20], &[0xdd; 50])),
            "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe"
        );
        assert_eq!(
            hex(&hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
        // base64url: the alphabet without + and /, and no padding
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(&[0xfb, 0xff, 0xfe]), "-__-");
        // A key's value, and the one name of each number
        let key = session_key_value(&[7u8; 32]);
        assert!(key.len() == 43 && session_key_value_ok(&key), "{key}");
        for bad in [
            "",
            "short",
            &key[..42],
            &format!("{key}A"),
            &key.replace('B', "+"),
            &format!("{}=", &key[..42]),
        ] {
            assert!(!session_key_value_ok(bad), "{bad}");
        }
        assert_eq!(session_key_name(1), "HERMET_SESSION_KEY_1");
        assert_eq!(
            (
                session_key_number("HERMET_SESSION_KEY_1"),
                session_key_number("HERMET_SESSION_KEY_9999")
            ),
            (Some(1), Some(9999))
        );
        for bad in [
            "HERMET_SESSION_KEY_",
            "HERMET_SESSION_KEY_0",
            "HERMET_SESSION_KEY_01",
            "HERMET_SESSION_KEY_10000",
            "HERMET_SESSION_KEY_+1",
            "HERMET_SESSION_KEY_1 ",
            "HERMET_SESSION_KEY_x",
            "hermet_session_key_1",
            "SESSION_KEY_1",
        ] {
            assert_eq!(session_key_number(bad), None, "{bad}");
        }
    }

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        // NIST FIPS 180-4 448-bit (56-byte) and 896-bit (112-byte) multi-block vectors
        assert_eq!(
            hex(&sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            hex(&sha256(
                b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"
            )),
            "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1"
        );
        let long = vec![b'a'; 1000];
        assert_eq!(
            hex(&sha256(&long)),
            "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3"
        );
        assert_eq!(
            base64(&sha256(b"abc")),
            "ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0="
        );
        assert_eq!(base64(b"a"), "YQ==");
        assert_eq!(base64(b"ab"), "YWI=");
    }

    #[test]
    fn sha256_streaming_boundaries_and_chunk_splits() {
        // Known digests for repeated 'a' at every SHA-256 block-padding boundary
        let expected = [
            (
                0usize,
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                55,
                "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318",
            ),
            (
                56,
                "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a",
            ),
            (
                63,
                "7d3e74a05d7db15bce4ad9ec0658ea98e3f06eeecf16b4c6fff2da457ddc2f34",
            ),
            (
                64,
                "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb",
            ),
            (
                65,
                "635361c48bb9eab14198e76ea8ab7f1a41685d6ad62aa9146d301d4f17eb0ae0",
            ),
            (
                119,
                "31eba51c313a5c08226adf18d4a359cfdfd8d2e816b13f4af952f7ea6584dcfb",
            ),
            (
                120,
                "2f3d335432c70b580af0e8e1b3674a7c020d683aa5f73aaaedfdc55af904c21c",
            ),
            (
                128,
                "6836cf13bac400e9105071cd6af47084dfacad4e5e302c94bfed24e013afb73e",
            ),
        ];
        for (len, want) in expected {
            let input = vec![b'a'; len];
            let one_shot = sha256(&input);
            assert_eq!(hex(&one_shot), want, "one-shot mismatch for len={len}");
            assert_eq!(
                sha256_reader(&input[..]).unwrap(),
                one_shot,
                "sha256_reader mismatch for len={len}"
            );
            for chunk_size in [1usize, 2, 3, 7, 13, 31, 55, 56, 63, 64, 65, 128] {
                let mut hasher = Sha256::new();
                // Also test empty updates interleaved with data chunks
                hasher.update(b"");
                for chunk in input.chunks(chunk_size) {
                    hasher.update(chunk);
                    hasher.update(b"");
                }
                assert_eq!(
                    hasher.finalize(),
                    one_shot,
                    "streaming mismatch for len={len}, chunk_size={chunk_size}"
                );
            }
        }
        // Multi-chunk reader (> 32 KiB) matches one-shot sha256
        let big: Vec<u8> = (0..(70 * 1024usize)).map(|i| (i % 251) as u8).collect();
        assert_eq!(sha256_reader(&big[..]).unwrap(), sha256(&big));
    }

    fn legacy_postprocess(
        html: &str,
        registered: &[&str],
        head: &str,
        scripts: &[ElementScript],
        canonical: Option<&str>,
    ) -> Result<String, String> {
        let cut = check_rendered_html(html, registered, head)?;
        let trimmed = drop_unused_scripts(cut, head, scripts);
        match canonical {
            Some(url) => insert_canonical(&trimmed, url),
            None => Ok(trimmed),
        }
    }

    fn assert_postprocess_parity(
        html: &str,
        registered: &[&str],
        head: &str,
        scripts: &[ElementScript],
        canonical: Option<&str>,
    ) {
        let legacy = legacy_postprocess(html, registered, head, scripts, canonical);
        let single = postprocess_rendered_html(html, registered, head, scripts, &[], canonical)
            .map(|c| c.into_owned());
        assert_eq!(
            single, legacy,
            "parity mismatch on html={html:?}, registered={registered:?}, canonical={canonical:?}"
        );
    }

    fn build_representative_page(target_bytes: usize, head: &str) -> String {
        let mut out = String::with_capacity(target_bytes + 512);
        out.push_str("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Bench Page</title><link rel=\"stylesheet\" href=\"/app.css\">");
        out.push_str(head);
        out.push_str("</head><body><header><nav><a href=\"/\">Home</a></nav></header><main>");
        out.push_str("<div data-island=\"cart\">Loading cart...</div>");
        out.push_str("<x-chart data-points=\"1,2,3\"></x-chart>");
        let section = "<section class=\"article\"><h2>Section Heading</h2><p>Paragraph with <strong>inline</strong> markup, <a href=\"/items/42?a=1&amp;b=2\" title=\"a > b\">links</a>, and UTF-8 日本語 text.</p><!-- comment with </head> </body> data-island=\"fake\" --><template shadowrootmode=\"open\"><div class=\"inner\"><span>Shadow content</span></div></template></section>\n";
        while out.len() + section.len() + 64 < target_bytes {
            out.push_str(section);
        }
        out.push_str("<div data-island=\"user\">Loading user...</div></main><footer><p>Footer</p></footer></body></html>");
        out
    }

    #[test]
    fn postprocess_matches_legacy_on_all_existing_cases() {
        let chart = ElementScript {
            elements: &["x-chart"],
            src: "/assets/chart.1.js",
            integrity: "AAA=",
        };
        let menu = ElementScript {
            elements: &["x-menu", "x-menu-item"],
            src: "/assets/menu.2.js",
            integrity: "BBB=",
        };
        let always = module_script("/assets/always.3.js", "CCC=");
        let head = format!(
            "<style>p{{}}</style>{always}{}{}",
            chart.head_tag(),
            menu.head_tag()
        );
        let scripts = [chart, menu];

        // JSON-LD data block test case
        let block = r#"<script type="application/ld+json">{"name":"\u003cx-chart\u003e \u003c/head\u003e \u003c/body\u003e \u003clink rel=\"canonical\"\u003e data-island=\"cart\""}</script>"#;
        let json_ld_head = format!("{}{}", always, chart.head_tag());
        let json_ld_page = format!("<!doctype html><html><head><title>t</title>{json_ld_head}{block}</head><body><p>a</p>{block}<p data-island=\"who\">b</p></body></html>");
        assert_postprocess_parity(
            &json_ld_page,
            &["who"],
            &json_ld_head,
            &[chart],
            Some("https://example.com/a"),
        );

        // scripts_follow_the_elements_of_the_page cases
        let page_with = |body: &str| {
            format!("<!doctype html><html><head><title>x-chart</title>{head}</head><body>{body}")
        };
        for body in [
            "<p>plain</p>",
            "<x-chart data-x=\"1\"></x-chart>",
            "<X-Chart></X-Chart>",
            "<ul><x-menu-item>a</x-menu-item></ul>",
            "<x-chart></x-chart><x-menu></x-menu>",
            "<template><x-chart></x-chart></template>",
            "<x-card><template shadowrootmode=\"open\"><x-menu></x-menu></template></x-card>",
            "<x-chart-legend></x-chart-legend><x-menus></x-menus>",
            "<p>&lt;x-chart&gt; <a title=\"<x-menu>\">x</a></p><!-- <x-chart> -->",
        ] {
            let html = page_with(body);
            assert_postprocess_parity(&html, &[], &head, &scripts, None);
            assert_postprocess_parity(&html, &[], &head, &scripts, Some("https://example.com/p"));
        }
        assert_postprocess_parity(&page_with("<x-chart></x-chart>"), &[], &head, &[], None);

        // canonical_goes_last_in_head_once cases
        assert_postprocess_parity(
            "<!doctype html><html><head><title>a</title></head><body><p>x</p>",
            &[],
            "",
            &[],
            Some("https://example.com/a?b=1&c=\"2\""),
        );
        let tricky = "<html><HEAD><!-- </head> --><script>var a = '</head>';</script><meta content=\"</head>\"></HEAD><body><header></header>";
        assert_postprocess_parity(tricky, &[], "", &[], Some("https://example.com/"));
        for own in [
            "<link rel=\"canonical\" href=\"/x\">",
            "<LINK REL=Canonical href=/x>",
            "<link rel=\"alternate canonical\" href=\"/x\">",
        ] {
            assert_postprocess_parity(
                &format!("<html><head>{own}</head><body>"),
                &[],
                "",
                &[],
                Some("https://example.com/"),
            );
        }
        for other in [
            "<link rel=\"stylesheet\" href=\"/canonical.css\">",
            "<!-- <link rel=\"canonical\" href=\"/x\"> -->",
        ] {
            assert_postprocess_parity(
                &format!("<html><head>{other}</head><body>"),
                &[],
                "",
                &[],
                Some("https://example.com/"),
            );
        }
        assert_postprocess_parity(
            "<html><head></head><body><link rel=\"canonical\" href=\"/x\">",
            &[],
            "",
            &[],
            Some("https://example.com/"),
        );
        assert_postprocess_parity(
            "<p>a fragment</p>",
            &[],
            "",
            &[],
            Some("https://example.com/"),
        );
        let inert = "<html><head><template><link rel='canonical' href='/sample'></head></template><title>a</title></head><body>";
        assert_postprocess_parity(inert, &[], "", &[], Some("https://example.com/"));
        assert_postprocess_parity(
            "<html><head><template><p>x</p></template><link rel=canonical href=/x></head><body>",
            &[],
            "",
            &[],
            Some("https://example.com/"),
        );

        // shared_renderer_html_checks cases
        let hp = "<script>HP</script>";
        let doc = |head_part: &str, body: &str| {
            format!("<!doctype html><html><head>{head_part}</head><body>{body}</body></html>")
        };
        assert_postprocess_parity(&doc(hp, "<p>x</p>"), &[], hp, &[], None);
        assert_postprocess_parity(&doc("", "<p>x</p>"), &[], hp, &[], None);
        assert_postprocess_parity(
            &format!("<!doctype html><html><head></head><body><p>x</p></body>{hp}</html>"),
            &[],
            hp,
            &[],
            None,
        );
        assert_postprocess_parity(&format!("<!doctype html><html><head>{hp}</head><body></body><div data-island=\"cart\"></div>"), &["cart"], hp, &[], None);
        assert_postprocess_parity(
            &doc(hp, "<div data-island=\"cart\"></div>"),
            &["cart"],
            hp,
            &[],
            None,
        );
        assert_postprocess_parity(
            &doc(hp, "<div data-island=\"cart\"></div>"),
            &[],
            hp,
            &[],
            None,
        );
        assert_postprocess_parity(&doc("", "<p>x</p>"), &[], "", &[], None);
        let in_template = doc(hp, "<template><div data-island=\"cart\"></div></template>");
        assert_postprocess_parity(&in_template, &["cart"], hp, &[], None);
        assert_postprocess_parity(&in_template, &[], hp, &[], None);
        let in_shadow = doc(hp, "<x-box><template shadowrootmode=\"open\"><div data-island=\"cart\"></div></template></x-box>");
        assert_postprocess_parity(&in_shadow, &["cart"], hp, &[], None);
        assert_postprocess_parity(
            &doc(
                hp,
                "<template><template></template></template><div data-island=\"cart\"></div>",
            ),
            &["cart"],
            hp,
            &[],
            None,
        );
        let attr_body =
            format!("<html><head>{hp}</head><body><a title=\"</body>\" href=\"/x\">x</a>");
        assert_postprocess_parity(&attr_body, &[], hp, &[], None);
        let upper = format!("<html><head>{hp}</head><body><p>x</p></BODY ></html>");
        assert_postprocess_parity(&upper, &[], hp, &[], None);
        let in_style = format!(
            "<html><head>{hp}<style>p::after{{content:\"</body>\"}}</style></head><body><p>x</p>"
        );
        assert_postprocess_parity(&in_style, &[], hp, &[], None);

        // Representative 10 KB, 50 KB, and 200 KB pages parity
        for target in [10_000, 50_000, 200_000] {
            let page = build_representative_page(target, &head);
            assert_postprocess_parity(
                &page,
                &["cart", "user"],
                &head,
                &scripts,
                Some("https://example.com/bench"),
            );
            assert_postprocess_parity(&page, &["cart", "user"], &head, &scripts, None);
        }
    }

    #[test]
    fn postprocess_regression_edge_cases() {
        let chart = ElementScript {
            elements: &["x-chart"],
            src: "/assets/chart.1.js",
            integrity: "AAA=",
        };
        let menu = ElementScript {
            elements: &["x-menu"],
            src: "/assets/menu.2.js",
            integrity: "BBB=",
        };
        let head = format!("{}{}", chart.head_tag(), menu.head_tag());
        let scripts = [chart, menu];

        // </body> inside attributes, comments, <script>, <style>, and uppercase </BODY >
        for html in [
            format!("<html><head>{head}</head><body><div title=\"a > </body>\" data-x='</body>'>ok</div><x-chart></x-chart></BODY >trailing"),
            format!("<html><head>{head}<style>/* </body> */</style><script>const s = '</body>';</script></head><body><!-- </body> --><p>ok</p></body><x-chart></x-chart></html>"),
            format!("<html><head>{head}</head><body><header><p>not head</p></header><div =\" data-island=\"cart\" \"></div></body></html>"),
            // <template> nesting and <noscript> placement
            format!("<html><head><template>{head}</template></head><body></body></html>"),
            format!("<html><head><noscript>{head}</noscript></head><body></body></html>"),
            format!("<html><head><template></template><noscript></noscript>{head}</head><body><template><template><div data-island=\"x\"></div></template></template></body></html>"),
            format!("<html><head>{head}<template><link rel=\"canonical\" href=\"/t\"></head></template></head><body></body></html>"),
            // Uppercase tags
            format!("<HTML><HEAD>{head}</HEAD><BODY><X-CHART></X-CHART><DIV DATA-ISLAND='cart'></DIV></BODY ></HTML>"),
            // <link rel="canonical"> with character references
            format!("<html><head>{head}<link rel=\"&#99;anonical\" href=\"/x\"></head><body></body></html>"),
            format!("<html><head>{head}<link rel=\"&#x43;anonical\" href=\"/x\"></head><body></body></html>"),
            format!("<html><head>{head}<link rel=\"alternate&#x20;canonical\" href=\"/x\"></head><body></body></html>"),
            // Duplicate rel attributes (first wins, matching prerender::scan)
            format!("<html><head>{head}<link rel=\"stylesheet\" rel=\"canonical\" href=\"/x\"></head><body></body></html>"),
            format!("<html><head>{head}<link rel rel=\"canonical\" href=\"/x\"></head><body></body></html>"),
            // <link rel="canonical"> inside <title> (raw text element in prerender::scan)
            format!("<html><head><title><link rel=\"canonical\" href=\"/x\"></title>{head}</head><body></body></html>"),
            // Duplicate {hermet:head} and missing </head> and <body> inside <head>
            format!("<html><head>{head}{head}</head><body></body></html>"),
            format!("<html><head>{head}<body></body></html>"),
            format!("<html><head>{head}<body></head></body></html>"),
        ] {
            let registered: &[&str] = if html.contains("cart") { &["cart"] } else { &[] };
            assert_postprocess_parity(&html, registered, &head, &scripts, Some("https://example.com/edge?a=1&b='2'"));
            assert_postprocess_parity(&html, registered, &head, &scripts, None);
        }

        // Zero-edit fast path returns Cow::Borrowed directly without allocating
        let no_edit = format!("<!doctype html><html><head>{head}</head><body><x-chart></x-chart><x-menu></x-menu></body></html>");
        let res = postprocess_rendered_html(&no_edit, &[], &head, &scripts, &[], None).unwrap();
        assert!(
            matches!(res, std::borrow::Cow::Borrowed(_)),
            "expected Cow::Borrowed when no edits apply"
        );
        assert_eq!(&*res, &no_edit[..no_edit.find("</body>").unwrap()]);
    }

    /// Compares `postprocess_rendered_html` against the legacy 3-step chain on 10 KB, 50 KB, and 200 KB HTML pages
    /// (run by hand: cargo test --release -p hermet-syntax postprocess_rendered_html_bench -- --ignored --nocapture).
    #[test]
    #[ignore]
    fn postprocess_rendered_html_bench() {
        let chart = ElementScript {
            elements: &["x-chart"],
            src: "/assets/chart.1.js",
            integrity: "AAA=",
        };
        let menu = ElementScript {
            elements: &["x-menu", "x-menu-item"],
            src: "/assets/menu.2.js",
            integrity: "BBB=",
        };
        let modal = ElementScript {
            elements: &["x-modal"],
            src: "/assets/modal.3.js",
            integrity: "CCC=",
        };
        let always = module_script("/assets/always.0.js", "000=");
        let head = format!(
            "<style>body{{margin:0}}</style>{always}{}{}{}",
            chart.head_tag(),
            menu.head_tag(),
            modal.head_tag()
        );
        let scripts = [chart, menu, modal];
        let registered = ["cart", "user"];
        let canonical = Some("https://example.com/articles/single-pass");

        for (label, target, iters) in [
            ("10 KB", 10_000, 1000),
            ("50 KB", 50_000, 400),
            ("200 KB", 200_000, 100),
        ] {
            let page = build_representative_page(target, &head);
            // Verify parity before timing
            let expected =
                legacy_postprocess(&page, &registered, &head, &scripts, canonical).unwrap();
            let actual =
                postprocess_rendered_html(&page, &registered, &head, &scripts, &[], canonical)
                    .unwrap();
            assert_eq!(actual.as_ref(), expected.as_str());

            let t_legacy = std::time::Instant::now();
            for _ in 0..iters {
                std::hint::black_box(
                    legacy_postprocess(&page, &registered, &head, &scripts, canonical).unwrap(),
                );
            }
            let legacy_us = t_legacy.elapsed().as_nanos() as f64 / iters as f64 / 1000.0;

            let t_single = std::time::Instant::now();
            for _ in 0..iters {
                std::hint::black_box(
                    postprocess_rendered_html(&page, &registered, &head, &scripts, &[], canonical)
                        .unwrap(),
                );
            }
            let single_us = t_single.elapsed().as_nanos() as f64 / iters as f64 / 1000.0;

            println!(
                "{label} ({} bytes): legacy={legacy_us:.1} us, single_pass={single_us:.1} us ({:.2}x speedup)",
                page.len(),
                legacy_us / single_us,
            );
        }
    }

    fn legacy_drop_unused_scripts(html: &str, head: &str, scripts: &[ElementScript]) -> String {
        if scripts.is_empty() || head.is_empty() {
            return html.to_string();
        }
        let Some(at) = html.find(head) else {
            return html.to_string();
        };
        let lower = mask_html(html, true, false).to_ascii_lowercase();
        let mut page_head = head.to_string();
        for script in scripts.iter().filter(|s| {
            !s.elements
                .iter()
                .any(|name| find_tag(&lower, &format!("<{name}"), 0).is_some())
        }) {
            page_head = page_head.replacen(&script.head_tag(), "", 1);
        }
        format!("{}{page_head}{}", &html[..at], &html[at + head.len()..])
    }

    fn legacy_drop_listed_scripts(html: &str, list: &str) -> Option<String> {
        let mut lower = None;
        let mut page = None::<String>;
        for line in list.lines() {
            let mut fields = line.split('\t');
            let (Some(src), Some(integrity), Some(elements)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let tag = module_script(src, integrity);
            if !page.as_deref().unwrap_or(html).contains(&tag) {
                continue;
            }
            let lower =
                lower.get_or_insert_with(|| mask_html(html, true, false).to_ascii_lowercase());
            if !elements
                .split(' ')
                .any(|name| !name.is_empty() && find_tag(lower, &format!("<{name}"), 0).is_some())
            {
                page = Some(page.as_deref().unwrap_or(html).replacen(&tag, "", 1));
            }
        }
        page
    }

    fn legacy_fragment_scripts(html: &str, scripts: &[ElementScript]) -> String {
        if scripts.is_empty() {
            return String::new();
        }
        let lower = mask_html(html, true, false).to_ascii_lowercase();
        scripts
            .iter()
            .filter(|s| {
                s.elements
                    .iter()
                    .any(|name| find_tag(&lower, &format!("<{name}"), 0).is_some())
            })
            .map(ElementScript::late_tag)
            .collect()
    }

    /// Compares single-pass script scanning against the legacy triple-copy implementation on multi-kilobyte
    /// Server Island fragments and prerendered pages with 10 to 30 listed scripts
    /// (run by hand: cargo test --release -p hermet-syntax script_scanning_bench -- --ignored --nocapture).
    #[test]
    #[ignore]
    fn script_scanning_bench() {
        let make_scripts = |count: usize| -> Vec<(String, String, Vec<String>)> {
            (0..count)
                .map(|i| {
                    (
                        format!("/assets/island-{i}.deadbeef{i:02}.js"),
                        format!("HASH{i:02}AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="),
                        vec![format!("x-comp-{i}"), format!("x-comp-{i}-item")],
                    )
                })
                .collect()
        };

        let build_fragment = |target_bytes: usize, include_tags: &[&str]| -> String {
            let mut out = String::with_capacity(target_bytes + 512);
            out.push_str("<section class=\"island\">");
            let chunk = "<article class=\"card\" data-info=\"<x-comp-0>\"><h3>Item</h3><p>Server Island fragment body with realistic HTML markup and attributes.</p><!-- <x-comp-1> --></article>";
            while out.len() < target_bytes {
                out.push_str(chunk);
            }
            for tag in include_tags {
                out.push('<');
                out.push_str(tag);
                out.push_str("></");
                out.push_str(tag);
                out.push('>');
            }
            out.push_str("</section>");
            out
        };

        for script_count in [10usize, 30usize] {
            let owned = make_scripts(script_count);
            let elem_slices: Vec<Vec<&str>> = owned
                .iter()
                .map(|(_, _, els)| els.iter().map(String::as_str).collect())
                .collect();
            let scripts: Vec<ElementScript<'_>> = owned
                .iter()
                .zip(&elem_slices)
                .map(|((src, integrity, _), els)| ElementScript {
                    elements: els,
                    src,
                    integrity,
                })
                .collect();
            let list = page_scripts_list(&scripts);
            let parsed_list = ScriptsList::read(&list);

            let mut head = String::from("<style>body{margin:0}</style>");
            for s in &scripts {
                head.push_str(&s.head_tag());
            }

            // 1. fragment_scripts on 8 KB and 32 KB Server Island fragments
            for (label, target, iters) in [("8 KB", 8_000, 1000), ("32 KB", 32_000, 300)] {
                let frag = build_fragment(target, &["x-comp-2"]);
                let expected = legacy_fragment_scripts(&frag, &scripts);
                let actual = fragment_scripts(&frag, &scripts);
                assert_eq!(actual, expected);

                let t_leg = std::time::Instant::now();
                for _ in 0..iters {
                    std::hint::black_box(legacy_fragment_scripts(&frag, &scripts));
                }
                let leg_us = t_leg.elapsed().as_nanos() as f64 / iters as f64 / 1000.0;
                let t_new = std::time::Instant::now();
                for _ in 0..iters {
                    std::hint::black_box(fragment_scripts(&frag, &scripts));
                }
                let new_us = t_new.elapsed().as_nanos() as f64 / iters as f64 / 1000.0;
                println!(
                    "fragment_scripts ({script_count} scripts, {label}, {} B): legacy={leg_us:.1} us -> new={new_us:.1} us ({:.2}x speedup)",
                    frag.len(),
                    leg_us / new_us,
                );
            }

            // 2. drop_listed_scripts and ScriptsList::drop_unused on 16 KB and 64 KB prerendered pages
            for (label, target, iters) in [("16 KB", 16_000, 400), ("64 KB", 64_000, 150)] {
                let mut page = build_representative_page(target, &head);
                // Include two custom elements so most listed scripts are dropped
                page.insert_str(
                    page.find("</body>").unwrap(),
                    "<x-comp-0></x-comp-0><x-comp-5-item></x-comp-5-item>",
                );

                let expected = legacy_drop_listed_scripts(&page, &list);
                assert_eq!(drop_listed_scripts(&page, &list), expected);
                assert_eq!(parsed_list.drop_unused("index.html", &page), expected);

                let t_leg = std::time::Instant::now();
                for _ in 0..iters {
                    std::hint::black_box(legacy_drop_listed_scripts(&page, &list));
                }
                let leg_us = t_leg.elapsed().as_nanos() as f64 / iters as f64 / 1000.0;
                let t_listed = std::time::Instant::now();
                for _ in 0..iters {
                    std::hint::black_box(drop_listed_scripts(&page, &list));
                }
                let listed_us = t_listed.elapsed().as_nanos() as f64 / iters as f64 / 1000.0;
                let t_pre = std::time::Instant::now();
                for _ in 0..iters {
                    std::hint::black_box(parsed_list.drop_unused("index.html", &page));
                }
                let pre_us = t_pre.elapsed().as_nanos() as f64 / iters as f64 / 1000.0;
                println!(
                    "drop_listed_scripts ({script_count} scripts, {label}, {} B): legacy={leg_us:.1} us -> drop_listed={listed_us:.1} us ({:.2}x) | ScriptsList={pre_us:.1} us ({:.2}x)",
                    page.len(),
                    leg_us / listed_us,
                    leg_us / pre_us,
                );
            }
        }
    }

    /// Compares legacy per-line `unescape_list_field` + `replacen` stylesheet pruning against `drop_listed_styles`
    /// and pre-parsed `StylesList::drop_unused` across 10 and 30 stylesheets on 16 KB and 64 KB pages
    /// (run by hand: cargo test --release -p hermet-syntax styles_pruning_bench -- --ignored --nocapture).
    #[test]
    #[ignore]
    fn styles_pruning_bench() {
        use super::{
            drop_listed_styles, page_styles_list, stylesheet_link, unescape_list_field,
            used_class_tokens, PageStyle, StylesList,
        };

        let legacy_drop_listed_styles = |html: &str, list: &str| -> Option<String> {
            let mut used = None;
            let mut page = None::<String>;
            for line in list.lines() {
                let Some((classes, escaped_tag)) = line.split_once('\t') else {
                    continue;
                };
                let tag = unescape_list_field(escaped_tag);
                if tag.is_empty() || !page.as_deref().unwrap_or(html).contains(&tag) {
                    continue;
                }
                let used = used.get_or_insert_with(|| used_class_tokens(html));
                if !classes
                    .split(' ')
                    .any(|name| !name.is_empty() && used.contains(name))
                {
                    page = Some(page.as_deref().unwrap_or(html).replacen(&tag, "", 1));
                }
            }
            page
        };

        for style_count in [10usize, 30usize] {
            let owned: Vec<(Vec<String>, String)> = (0..style_count)
                .map(|i| {
                    let classes = vec![format!("comp_{i}_a1b2c3"), format!("comp_{i}_title_d4e5f6")];
                    let tag = if i % 2 == 0 {
                        stylesheet_link(&format!("/assets/style-comp-{i}.deadbeef{i:02}.css"), &format!("HASH{i:02}AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="))
                    } else {
                        format!("<style>@layer components {{\n.comp_{i}_a1b2c3{{display:grid;gap:1rem}}\n.comp_{i}_title_d4e5f6{{font-weight:700}}\n}}\n</style>")
                    };
                    (classes, tag)
                })
                .collect();
            let class_slices: Vec<Vec<&str>> = owned
                .iter()
                .map(|(cls, _)| cls.iter().map(String::as_str).collect())
                .collect();
            let styles: Vec<PageStyle<'_>> = owned
                .iter()
                .zip(&class_slices)
                .map(|((_, tag), cls)| PageStyle { classes: cls, tag })
                .collect();
            let list = page_styles_list(&styles);
            let parsed_list = StylesList::read(&list);

            let mut head = String::from("<link rel=\"stylesheet\" href=\"/assets/base.0000000000000000.css\" integrity=\"sha256-BASE=\">");
            for s in &styles {
                head.push_str(s.head_tag());
            }

            for (label, target, iters) in [("16 KB", 16_000, 400), ("64 KB", 64_000, 150)] {
                let mut page = build_representative_page(target, &head);
                // Keep two stylesheets so most listed stylesheets are dropped
                page.insert_str(
                    page.find("</body>").unwrap(),
                    "<div class=\"comp_0_a1b2c3\"><h2 class=\"comp_5_title_d4e5f6\">Hi</h2></div>",
                );

                let expected = legacy_drop_listed_styles(&page, &list);
                assert_eq!(drop_listed_styles(&page, &list), expected);
                assert_eq!(parsed_list.drop_unused(&page), expected);

                let t_leg = std::time::Instant::now();
                for _ in 0..iters {
                    std::hint::black_box(legacy_drop_listed_styles(&page, &list));
                }
                let leg_us = t_leg.elapsed().as_nanos() as f64 / iters as f64 / 1000.0;

                let t_listed = std::time::Instant::now();
                for _ in 0..iters {
                    std::hint::black_box(drop_listed_styles(&page, &list));
                }
                let listed_us = t_listed.elapsed().as_nanos() as f64 / iters as f64 / 1000.0;

                let t_pre = std::time::Instant::now();
                for _ in 0..iters {
                    std::hint::black_box(parsed_list.drop_unused(&page));
                }
                let pre_us = t_pre.elapsed().as_nanos() as f64 / iters as f64 / 1000.0;

                println!(
                    "drop_listed_styles ({style_count} styles, {label}, {} B): legacy={leg_us:.1} us -> drop_listed={listed_us:.1} us ({:.2}x) | StylesList={pre_us:.1} us ({:.2}x)",
                    page.len(),
                    leg_us / listed_us,
                    leg_us / pre_us,
                );
            }
        }
    }
}

#[cfg(test)]
mod page_language_tests {
    use super::*;

    fn of(src: &str) -> Result<u8, String> {
        parse_template(src)
            .map(|parts| page_language(&parts))
            .map_err(|e| e.msg)
    }

    /// `{hermet:lang-field}` is written once in a `<form method="post">` of the same file, as element content, and
    /// nowhere else.
    #[test]
    fn the_language_field_is_written_once_in_a_post_form() {
        let parts = parse_template("<form method=\"post\" action=\"/contact\">{hermet:lang-field}<input name=\"email\"></form>").unwrap();
        assert_eq!(
            parts
                .iter()
                .filter(|part| **part == Part::LangField)
                .count(),
            1
        );
        // The method in any case and with spaces, after other attributes, and one field in each of two forms
        assert!(parse_template("<form action=\"/a\" METHOD=\" Post \"><p>{hermet:lang-field}</p></form><form method=\"post\">{hermet:lang-field}</form>").is_ok());
        let refused = |src: &str, wanted: &str| {
            let message = parse_template(src).unwrap_err().msg;
            assert!(message.contains(wanted), "{src}: {message}");
            assert!(message.contains(LANG_FIELD_PLACE), "{src}: {message}");
        };
        refused("<p>{hermet:lang-field}</p>", "outside a <form>");
        refused(
            "<form method=\"post\"></form>{hermet:lang-field}",
            "outside a <form>",
        );
        refused(
            "<form action=\"/search\">{hermet:lang-field}</form>",
            "does not send POST",
        );
        refused(
            "<form method=\"get\">{hermet:lang-field}</form>",
            "does not send POST",
        );
        refused(
            "<form method=\"{method}\">{hermet:lang-field}</form>",
            "does not send POST",
        );
        refused(
            "<form method=\"post\">{hermet:lang-field}{hermet:lang-field}</form>",
            "twice in one form",
        );
        // A <form> inside a form is ignored by a browser: the field is still the outer form's, and twice is twice
        refused("<form method=\"post\">{hermet:lang-field}<form method=\"post\">{hermet:lang-field}</form>", "twice in one form");
        refused(
            "<form method=\"post\"><input value=\"{hermet:lang-field}\"></form>",
            "",
        );
        refused(
            "<form method=\"post\"><a href=\"{hermet:lang-field}\">a</a></form>",
            "",
        );
        refused(
            "<form method=\"post\"><textarea>{hermet:lang-field}</textarea></form>",
            "",
        );
        // In a comment or a <script>, it is text, as any other placeholder there
        assert!(parse_template("<!-- {hermet:lang-field} --><p>a</p>").is_ok());
    }

    #[test]
    fn a_template_that_writes_the_language_field_says_so() {
        let of = |src: &str| template_language(&parse_template(src).unwrap());
        assert_eq!(
            of("<form method=\"post\">{hermet:lang-field}</form>"),
            PAGE_LANG_FIELD
        );
        assert_eq!(of("<html lang=\"{hermet:lang}\"><head></head><body><form method=\"post\">{hermet:lang-field}</form></body></html>"), PAGE_LANGUAGE_PLACEHOLDER | PAGE_LANG_FIELD);
        assert_eq!(of("<html lang=\"{hermet:lang}\"><head></head><body><form method=\"post\"></form></body></html>"), PAGE_LANGUAGE_PLACEHOLDER);
        assert_eq!(
            of("<!-- {hermet:lang-field} --><p>a</p>"),
            0,
            "text in a comment"
        );
    }

    #[test]
    fn the_language_of_a_page_is_read_from_html() {
        assert_eq!(
            of("<!doctype html><html><head>{hermet:head}</head><body></body></html>"),
            Ok(0)
        );
        assert_eq!(
            of("<html lang=\"en\"><head></head><body></body></html>"),
            Ok(PAGE_LANGUAGE_WRITTEN)
        );
        assert_eq!(
            of("<html dir=\"rtl\"><head></head><body></body></html>"),
            Ok(PAGE_LANGUAGE_WRITTEN)
        );
        assert_eq!(of("<html lang=\"{hermet:lang}\" dir=\"{hermet:dir}\"><head></head><body></body></html>"), Ok(PAGE_LANGUAGE_PLACEHOLDER));
        assert_eq!(
            of("<HTML LANG=\"{hermet:lang}\" dir=\"ltr\"><head></head><body></body></html>"),
            Ok(PAGE_LANGUAGE_PLACEHOLDER | PAGE_LANGUAGE_WRITTEN)
        );
        // A comment and <template> are not the page's <html>
        assert_eq!(of("<!-- <html lang=\"en\"> --><html><head></head><body><template><html lang=\"en\"></template></body></html>"), Ok(0));
        let parts = parse_template("<html lang=\"{hermet:lang}\"><head></head></html>").unwrap();
        assert!(parts.contains(&Part::PageLang));
    }

    #[test]
    fn the_language_placeholders_are_only_on_html() {
        for src in [
            "<p>{hermet:lang}</p>",
            "<div lang=\"{hermet:lang}\"></div>",
            "<html dir=\"{hermet:lang}\"></html>",
            "<html lang=\"{hermet:dir}\"></html>",
            "<html lang=\"x-{hermet:lang}\"></html>",
            "<html lang=\"{hermet:lang} \"></html>",
            "<a href=\"{hermet:lang}\">a</a>",
            "<title>{hermet:lang}</title>",
            "<html lang={hermet:lang}></html>",
        ] {
            let error = parse_template(src).expect_err(src);
            assert!(
                error
                    .msg
                    .contains("is written only as the whole value of an attribute of <html>")
                    || error.msg.contains("unquoted"),
                "{src}: {}",
                error.msg
            );
        }
    }

    fn legacy_insert_canonical(html: &str, url: &str) -> Result<String, String> {
        let lower = mask_html(html, true, true).to_ascii_lowercase();
        let head = find_tag(&lower, "<head", 0)
            .and_then(|open| Some((open, find_tag(&lower, "</head", open)?)));
        let Some((open, close)) = head else {
            return Err(
                "the page has no <head>…</head> to write <link rel=\"canonical\"> in".into(),
            );
        };
        let written = prerender::scan(&mask_html(html, false, true)[open..close])
            .into_iter()
            .any(|e| {
                e.name == "link"
                    && e.attrs.iter().any(|(name, value)| {
                        name == "rel"
                            && value
                                .split_ascii_whitespace()
                                .any(|token| token.eq_ignore_ascii_case("canonical"))
                    })
            });
        if written {
            return Err("the page already has <link rel=\"canonical\"> in its <head>, and the site declares its public origin, so Hermet writes one too. Take it out of the template; to name another URL for this page, use Page::canonical".into());
        }
        let mut out = String::with_capacity(html.len() + url.len() + 40);
        out.push_str(&html[..close]);
        out.push_str("<link rel=\"canonical\" href=\"");
        escape_xml(url, "&#39;", &mut out);
        out.push_str("\">");
        out.push_str(&html[close..]);
        Ok(out)
    }

    fn legacy_insert_alternates(
        html: &str,
        links: &[(&str, &str)],
    ) -> Result<Option<String>, String> {
        let lower = mask_html(html, true, true).to_ascii_lowercase();
        let head = find_tag(&lower, "<head", 0)
            .and_then(|open| Some((open, find_tag(&lower, "</head", open)?)));
        let Some((open, close)) = head else {
            return Err(
                "the page has no <head>…</head> to write <link rel=\"alternate\" hreflang> in"
                    .into(),
            );
        };
        let written = prerender::scan(&mask_html(html, false, true)[open..close])
            .into_iter()
            .any(|e| {
                e.name == "link"
                    && e.attrs.iter().any(|(name, _)| name == "hreflang")
                    && e.attrs.iter().any(|(name, value)| {
                        name == "rel"
                            && value
                                .split_ascii_whitespace()
                                .any(|token| token.eq_ignore_ascii_case("alternate"))
                    })
            });
        if written {
            return Ok(None);
        }
        let mut out = String::with_capacity(
            html.len()
                + links
                    .iter()
                    .map(|(language, url)| language.len() + url.len() + 48)
                    .sum::<usize>(),
        );
        out.push_str(&html[..close]);
        for (language, url) in links {
            out.push_str("<link rel=\"alternate\" hreflang=\"");
            escape_xml(language, "&#39;", &mut out);
            out.push_str("\" href=\"");
            escape_xml(url, "&#39;", &mut out);
            out.push_str("\">");
        }
        out.push_str(&html[close..]);
        Ok(Some(out))
    }

    #[test]
    fn title_text_does_not_close_the_head_or_open_a_template() {
        let head =
            "<script type=\"module\" src=\"/assets/app.js\" integrity=\"sha256-AAA=\"></script>";
        for text in ["literal </head>", "literal <template>", "literal <script>"] {
            let start = format!("<head><title>{text}</title>");
            let html = format!("{start}</head><body></body>");
            let canonical = insert_canonical(&html, "/").unwrap();
            let alternate = insert_alternates(&html, &[("en", "/")]).unwrap().unwrap();
            for output in [canonical, alternate] {
                assert!(output.starts_with(&format!("{start}<link ")), "{output}");
            }

            // Rendered page path: postprocess_rendered_html_with_lazy followed by insert_alternates
            // (matching crates/hermet/src/prerender.rs).
            let rendered_start = format!("<head>{head}<title>{text}</title>");
            let rendered = format!("{rendered_start}</head><body></body>");
            let body = postprocess_rendered_html_with_lazy(
                &rendered,
                &[],
                head,
                &[],
                &[],
                None,
                Some("/u"),
            )
            .unwrap()
            .html;
            let expected_canonical =
                format!("{rendered_start}<link rel=\"canonical\" href=\"/u\"></head><body>");
            assert_eq!(
                body.as_ref(),
                expected_canonical,
                "canonical misplaced for {text:?}"
            );

            let with_alternates = insert_alternates(&body, &[("en", "/en")]).unwrap().unwrap();
            let expected_both = format!(
                "{rendered_start}<link rel=\"canonical\" href=\"/u\"><link rel=\"alternate\" hreflang=\"en\" href=\"/en\"></head><body>"
            );
            assert_eq!(
                with_alternates, expected_both,
                "alternates misplaced for {text:?}"
            );

            // {hermet:head} placed after a <title> containing literal </head> / <template> / <script>
            let after_title_start = format!("<head><title>{text}</title>{head}");
            let after_title = format!("{after_title_start}</head><body></body>");
            let body_after = postprocess_rendered_html_with_lazy(
                &after_title,
                &[],
                head,
                &[],
                &[],
                None,
                Some("/u"),
            )
            .unwrap()
            .html;
            assert_eq!(
                body_after.as_ref(),
                format!("{after_title_start}<link rel=\"canonical\" href=\"/u\"></head><body>"),
                "canonical misplaced when head follows title for {text:?}"
            );
        }
    }

    #[test]
    fn insert_canonical_and_alternates_match_legacy_parity() {
        let url = "https://example.com/a?b=1&c=\"2\"";
        let links = [
            ("en", "https://example.com/en?a=1&b=2"),
            ("ja", "https://example.com/ja"),
        ];

        let cases = [
            // Basic and missing/unclosed head
            "<!doctype html><html><head><title>a</title></head><body><p>x</p></body></html>",
            "<html><body><p>no head</p></body></html>",
            "<html><head><title>unclosed</title><body></body></html>",
            "<html><header><title>not head</title></header><body></body></html>",
            "<html><head data-x=\"</head>\"><title>a</title></head><body></body></html>",
            // Comments, script, style
            "<html><head><!-- </head> <link rel=\"canonical\" href=\"/x\"> <link rel=\"alternate\" hreflang=\"fr\" href=\"/fr\"> --></head><body></body></html>",
            "<html><head><script>var s = '</head><link rel=\"canonical\"><link rel=\"alternate\" hreflang=\"fr\">';</script></head><body></body></html>",
            "<html><head><style>/* </head> <link rel=\"canonical\"> <link rel=\"alternate\" hreflang=\"fr\"> */</style></head><body></body></html>",
            // <template> and nested <template>
            "<html><template><head><link rel=\"canonical\"><link rel=\"alternate\" hreflang=\"fr\"></head></template><head><title>real</title></head><body></body></html>",
            "<html><head><template><link rel=\"canonical\" href=\"/x\"><link rel=\"alternate\" hreflang=\"fr\" href=\"/fr\"></head></template><title>ok</title></head><body></body></html>",
            "<html><head><template><template><link rel=\"canonical\"></template><link rel=\"alternate\" hreflang=\"fr\"></template></head><body></body></html>",
            "<html><head><template><p>unclosed</p></head><body></body></html>",
            "<html><head><template><p>x</p></template><link rel=\"canonical\" href=\"/x\"></head><body></body></html>",
            "<html><head><template><p>x</p></template><link rel=\"alternate\" hreflang=\"fr\" href=\"/fr\"></head><body></body></html>",
            // Raw-text elements inside <head>: title, textarea, xmp, iframe, noembed, noframes
            "<html><head><title><link rel=\"canonical\" href=\"/x\"><link rel=\"alternate\" hreflang=\"fr\" href=\"/fr\"></title></head><body></body></html>",
            "<html><head><TITLE><link rel=\"canonical\"></TITLE><link rel=\"alternate\" hreflang=\"fr\"></head><body></body></html>",
            "<html><head><textarea><link rel=\"canonical\"><link rel=\"alternate\" hreflang=\"fr\"></textarea></head><body></body></html>",
            "<html><head><xmp><link rel=\"canonical\"><link rel=\"alternate\" hreflang=\"fr\"></xmp></head><body></body></html>",
            "<html><head><iframe><link rel=\"canonical\"><link rel=\"alternate\" hreflang=\"fr\"></iframe></head><body></body></html>",
            "<html><head><noembed><link rel=\"canonical\"><link rel=\"alternate\" hreflang=\"fr\"></noembed></head><body></body></html>",
            "<html><head><noframes><link rel=\"canonical\"><link rel=\"alternate\" hreflang=\"fr\"></noframes></head><body></body></html>",
            "<html><head><title>unclosed raw text <link rel=\"canonical\"><link rel=\"alternate\" hreflang=\"fr\"></head><body></body></html>",
            // Duplicate rel attributes (first-attribute-wins)
            "<html><head><link rel=\"stylesheet\" rel=\"canonical\" href=\"/x\"></head><body></body></html>",
            "<html><head><link rel rel=\"canonical\" href=\"/x\"></head><body></body></html>",
            "<html><head><link rel=\"canonical\" rel=\"stylesheet\" href=\"/x\"></head><body></body></html>",
            "<html><head><link rel=\"stylesheet\" rel=\"alternate\" hreflang=\"fr\" href=\"/fr\"></head><body></body></html>",
            "<html><head><link rel rel=\"alternate\" hreflang=\"fr\" href=\"/fr\"></head><body></body></html>",
            "<html><head><link rel=\"alternate\" rel=\"stylesheet\" hreflang=\"fr\" href=\"/fr\"></head><body></body></html>",
            // HTML entity-encoded rel values
            "<html><head><link rel=\"&#99;anonical\" href=\"/x\"></head><body></body></html>",
            "<html><head><link rel=\"&#x63;anonical\" href=\"/x\"></head><body></body></html>",
            "<html><head><link rel=\"nofollow &#97;lternate\" hreflang=\"fr\" href=\"/fr\"></head><body></body></html>",
            "<html><head><link rel=\"&#x61;lternate\" hreflang=\"fr\" href=\"/fr\"></head><body></body></html>",
            "<html><head><link rel=\"canonical&amp;other\" href=\"/x\"></head><body></body></html>",
            // Boolean and empty hreflang, attribute ordering
            "<html><head><link rel=\"alternate\" hreflang href=\"/fr\"></head><body></body></html>",
            "<html><head><link rel=\"alternate\" hreflang=\"\" href=\"/fr\"></head><body></body></html>",
            "<html><head><link HREFLANG rel=\"ALTERNATE\" href=\"/fr\"></head><body></body></html>",
            "<html><head><link hreflang=\"\" rel=\"nofollow alternate\" href=\"/fr\"></head><body></body></html>",
            "<html><head><link rel=\"alternate\" href=\"/feed.xml\"></head><body></body></html>",
            // Links in body after </head> are ignored
            "<html><head></head><body><link rel=\"canonical\" href=\"/x\"><link rel=\"alternate\" hreflang=\"fr\" href=\"/fr\"></body></html>",
        ];

        for html in cases {
            assert_eq!(
                insert_canonical(html, url),
                legacy_insert_canonical(html, url),
                "insert_canonical parity mismatch on: {html}"
            );
            assert_eq!(
                insert_alternates(html, &links),
                legacy_insert_alternates(html, &links),
                "insert_alternates parity mismatch on: {html}"
            );
        }
    }
}
