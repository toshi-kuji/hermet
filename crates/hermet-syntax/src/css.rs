//! CSS bundling (plan 11.1, D39). Extracts the `<style>` written in HTML files, renames per-file class names (local classes),
//! and combines everything into one CSS file for the site. The macros (HTML side) and the build (CSS side) apply the same function
//! (`scope_file`) to the same file, so the renamed names always match without passing a mapping between them.
//!
//! No CSS parser crate is used (plan 3.3). Only a narrow subset that Hermet can read reliably is accepted; anything else is an error:
//! - Allowed: style rules, `@media`, `@supports`, `@container`, `@starting-style`, `@keyframes`, comments
//! - Selectors: element names, `*`, `.class`, attribute selectors (except ones targeting `class`), a fixed set of pseudo-classes and pseudo-elements,
//!   descendant, child and sibling combinators (whitespace, `>`, `+`, `~`), lists (`,`). The first compound of each branch must contain a local class (so it only applies inside that file's component)
//! - Not allowed: `!important` (only in `global.css`), `url(…)` other than an image in `assets/`, ID selectors, a sibling combinator (`+`, `~`) before an element without a local class,
//!   nesting, other `@` rules, `\` escapes (`:not()`, `:has()`, `:is()`, `:where()`, numeric expressions such as `:nth-child()` and `:state()`, `:dir()`, `:lang()` are read)
//!
//! Styling is declarative (plan chapter 9): state is written as `data-*` and `aria-*`, and CSS reads the attributes. So a local class
//! that is in the CSS but never appears in a `class` attribute in the same file (a typo, or a class meant to be toggled by JS) is an error.

use crate::{html, sha256, SyntaxError};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The result of converting one HTML file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scoped {
    /// The HTML with Light DOM `<style>` removed and local classes in `class` attributes renamed
    pub html: String,
    /// The file's CSS (with local classes renamed). Empty if there is no `<style>`
    pub css: String,
    /// Local classes (original names)
    pub classes: BTreeSet<String>,
    /// `@keyframes` names (not renamed; a collision within the site is an error)
    pub keyframes: BTreeSet<String>,
    /// Contents of the `<style>` left in the HTML (inside declarative Shadow DOM). Hashed for CSP
    pub inline_styles: Vec<String>,
}

/// The renamed name of a local class, derived from the path relative to the project's `src/` and the original name.
pub fn local_class_name(rel: &str, class: &str) -> String {
    #[cfg(test)]
    tests::LOCAL_CLASS_NAME_CALLS.with(|n| n.set(n.get() + 1));
    let digest = sha256(format!("{rel}\0{class}").as_bytes());
    format!(
        "{class}_{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2]
    )
}

/// Converts one file. `src` is the HTML after `<script>` has been extracted (it may contain template interpolation `{…}`).
pub fn scope_file(rel: &str, src: &str) -> Result<Scoped, SyntaxError> {
    let scan = scan_html(src)?;
    let mut classes = BTreeSet::new();
    let mut page_classes = BTreeSet::new();
    let mut keyframes = BTreeSet::new();
    let mut renamed: HashMap<String, String> = HashMap::new();
    let root_classes: BTreeSet<&str> = scan
        .root_class_ranges
        .iter()
        .flat_map(|&(a, b)| {
            scan.html[a..b]
                .split_ascii_whitespace()
                .filter(|t| !t.contains(['{', '}']))
        })
        .collect();
    // Single pass: validate CSS, collect local/page classes and keyframes, and format with renamed local classes
    let mut css = String::new();
    for (text, line) in &scan.styles {
        let parsed = parse_stylesheet(
            text,
            *line,
            &root_classes,
            &mut |c, of, out| match of {
                ClassOf::File => {
                    if let Some(existing) = renamed.get(c) {
                        out.push_str(existing);
                    } else {
                        let new_name = local_class_name(rel, c);
                        out.push_str(&new_name);
                        classes.insert(c.to_string());
                        renamed.insert(c.to_string(), new_name);
                    }
                }
                ClassOf::Page => {
                    if !page_classes.contains(c) {
                        page_classes.insert(c.to_string());
                    }
                    out.push_str(c);
                }
            },
            &mut keyframes,
        )?;
        if css.is_empty() {
            css = parsed;
        } else {
            css.push_str(&parsed);
        }
    }
    // A class cannot be both: the file's own is renamed in its class attributes, and the condition would look for the name
    // as written, on <html> or <body>, and never find it
    if let Some(c) = page_classes.intersection(&classes).next() {
        return Err(SyntaxError {
            line: scan.styles.first().map_or(1, |(_, l)| *l),
            msg: format!(
                "the class .{c} is a class of this file in one rule and a class of the page (on html, body or :root) in another. A class of the file is renamed, so the condition on the page would never match. Use another name for one of them; in the file that has the element, start the rule from the class (.{c} .card)"
            ),
        });
    }
    // An unquoted class attribute is not rewritten, so its styles would silently stop applying. Reject it
    if let Some(&at) = scan.unquoted_classes.first() {
        return Err(SyntaxError { line: scan.html[..at].matches('\n').count() + 1, msg: "quote the class attribute (an unquoted class cannot be rewritten to local class names)".into() });
    }
    if classes.is_empty() {
        return Ok(Scoped {
            html: scan.html,
            css,
            classes,
            keyframes,
            inline_styles: scan.inline_styles,
        });
    }
    // Words that appear in the HTML class attributes
    let used: HashSet<&str> = scan
        .class_ranges
        .iter()
        .flat_map(|&(a, b)| {
            scan.html[a..b]
                .split_ascii_whitespace()
                .filter(|t| !t.contains(['{', '}']))
        })
        .collect();
    for c in &classes {
        if !used.contains(c.as_str()) {
            let line = scan.styles.first().map_or(1, |(_, l)| *l);
            return Err(SyntaxError {
                line,
                msg: format!(
                    "the CSS class .{c} does not appear in any class attribute in this file (a typo, or a class meant to be toggled from JS; express state with data-* or aria-* and select it with [data-…])"
                ),
            });
        }
    }
    let html = rewrite_class_attrs(&scan.html, &scan.class_ranges, &renamed);
    Ok(Scoped {
        html,
        css,
        classes,
        keyframes,
        inline_styles: scan.inline_styles,
    })
}

/// The names that cannot be used twice in the CSS of a site, each problem as `file: why`: a local class with the name of
/// a class of `global.css`, two local classes that were given one name, and a `@keyframes` name that `global.css` or
/// another file has (the names of `@keyframes` are not renamed, and a second one of a name would take the place of the
/// first on every page that has both).
///
/// [`site_css`] stops the build on them. The render program of static generation calls this too, with the site's files
/// and the two files of a folder of Markdown after them (Issue #347): the `<style>` of its `layout.html` and its
/// `style.css` are on pages that have the site's CSS, so their names are checked against the site's as a template's
/// are. For `style.css` that is its `@keyframes` alone ([`unchecked_keyframes`]): its classes are not renamed, and a
/// class with the name of a class of `global.css` is how it changes that class on the folder's pages.
pub fn name_problems(files: &[(String, Scoped)], global: Option<&str>) -> Vec<String> {
    let (global_classes, global_keyframes) = global.map(lenient_names).unwrap_or_default();
    let mut problems = Vec::new();
    let mut keyframes: BTreeMap<&str, &str> = BTreeMap::new();
    let mut generated: BTreeMap<String, (&str, &str)> = BTreeMap::new();
    for (rel, scoped) in files {
        for c in &scoped.classes {
            if global_classes.contains(c) {
                problems.push(format!("{rel}: the local class .{c} has the same name as a class in global.css. Rename one of them"));
            }
            let name = local_class_name(rel, c);
            if let Some((other, oc)) = generated.insert(name.clone(), (rel, c)) {
                problems.push(format!(
                    ".{c} in {rel} and .{oc} in {other} were given the same name {name}"
                ));
            }
        }
        for k in &scoped.keyframes {
            if global_keyframes.contains(k) {
                problems.push(format!(
                    "{rel}: @keyframes {k} has the same name as one in global.css"
                ));
            }
            if let Some(other) = keyframes.insert(k, rel) {
                problems.push(format!("{rel}: @keyframes {k} has the same name as one in {other} (the names of @keyframes are not renamed, and both are on the same pages: use another name for one of them)"));
            }
        }
    }
    problems
}

/// One template's scoped stylesheet, wrapped in its `@layer <layer> { ... }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedStyleSheet {
    /// Path relative to `src/` (e.g. `"components/site_header.html"`).
    pub rel: String,
    /// Layer name (`"layout"`, `"components"`, or `"pages"`).
    pub layer: &'static str,
    /// Wrapped CSS: `@layer <layer> {\n<minified>\n}\n`.
    pub css: String,
    /// Renamed local class tokens produced by [`local_class_name`] (deterministic sorted order).
    pub classes: Vec<String>,
}

/// The site's CSS split into a shared base stylesheet (`@layer` order + `global.css`)
/// and per-template scoped stylesheets in deterministic layer and path order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitSiteCss {
    /// `@layer global, layout, components, pages;\n` plus `@layer global {\n...\n}\n` (when `global.css` is non-empty).
    pub base: String,
    /// Per-template scoped stylesheets ordered by layer (`layout`, `components`, `pages`) and path (`rel`).
    pub scoped: Vec<ScopedStyleSheet>,
}

/// Splits the site's CSS into a shared base stylesheet and per-template scoped stylesheets.
/// Runs the exact same validation as [`site_css`] (`check_global` and `name_problems`), preserves
/// `@layer global, layout, components, pages;` in `base`, keeps all `@keyframes` rules in `base`
/// (since `@keyframes` names are site-wide and can be referenced across files), and emits each
/// non-empty template stylesheet in deterministic layer (`layout`, `components`, `pages`) and path order.
pub fn split_site_css(
    files: &[(String, Scoped)],
    global: Option<&str>,
    base_path: &str,
) -> Result<SplitSiteCss, String> {
    if let Some(g) = global {
        check_global(g, base_path).map_err(|e| format!("global.css: {e}"))?;
    }
    let problems = name_problems(files, global);
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    let mut base = String::from("@layer global, layout, components, pages;\n");
    if let Some(g) = global {
        let g = minify(g);
        if !g.is_empty() {
            base.push_str(&format!("@layer global {{\n{g}\n}}\n"));
        }
    }
    let mut scoped = Vec::new();
    for layer in ["layout", "components", "pages"] {
        let mut list: Vec<&(String, Scoped)> = files
            .iter()
            .filter(|(rel, s)| layer_of(rel) == layer && !s.css.is_empty())
            .collect();
        list.sort_by(|a, b| a.0.cmp(&b.0));
        let mut layer_keyframes = String::new();
        for (rel, s) in list {
            let scoped_source = if s.keyframes.is_empty() {
                std::borrow::Cow::Borrowed(s.css.as_str())
            } else {
                let (without_kf, kf_only) = extract_keyframes(&s.css);
                let kf_min = minify(&kf_only);
                if !kf_min.is_empty() {
                    layer_keyframes.push_str(&kf_min);
                }
                std::borrow::Cow::Owned(without_kf)
            };
            let body = minify(&scoped_source);
            if body.is_empty() {
                continue;
            }
            let css = format!("@layer {layer} {{\n{body}\n}}\n");
            let classes = s.classes.iter().map(|c| local_class_name(rel, c)).collect();
            scoped.push(ScopedStyleSheet {
                rel: rel.clone(),
                layer,
                css,
                classes,
            });
        }
        if !layer_keyframes.is_empty() {
            base.push_str(&format!("@layer {layer} {{\n{layer_keyframes}\n}}\n"));
        }
    }
    Ok(SplitSiteCss { base, scoped })
}

/// Splits validated template CSS into `(without_keyframes, keyframes_only)`, preserving any
/// enclosing `@media`, `@supports`, or `@container` wrappers around `@keyframes`.
fn extract_keyframes(css: &str) -> (String, String) {
    let mut rest = String::new();
    let mut kf = String::new();
    split_keyframes_items(css, &mut rest, &mut kf);
    (rest, kf)
}

fn split_keyframes_items(css: &str, rest: &mut String, kf: &mut String) {
    let b = css.as_bytes();
    let n = b.len();
    let mut i = 0;
    while i < n {
        // Skip ASCII whitespace and /* ... */ comments
        loop {
            while i < n && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i + 1 < n && b[i] == b'/' && b[i + 1] == b'*' {
                i = css[i + 2..].find("*/").map_or(n, |p| i + 2 + p + 2);
                continue;
            }
            break;
        }
        if i >= n {
            break;
        }
        let item_start = i;
        let Some(open) = find_top_level_open_brace(css, i) else {
            rest.push_str(&css[item_start..]);
            break;
        };
        let Some(close) = find_matching_close_brace(css, open) else {
            rest.push_str(&css[item_start..]);
            break;
        };
        let prelude = css[item_start..open].trim();
        let inner = &css[open + 1..close];
        if starts_with_at_keyword(prelude, "keyframes") {
            kf.push_str(&css[item_start..=close]);
            kf.push('\n');
        } else if starts_with_at_keyword(prelude, "media")
            || starts_with_at_keyword(prelude, "supports")
            || starts_with_at_keyword(prelude, "container")
        {
            let mut inner_rest = String::new();
            let mut inner_kf = String::new();
            split_keyframes_items(inner, &mut inner_rest, &mut inner_kf);
            if !inner_rest.is_empty() {
                rest.push_str(prelude);
                rest.push('{');
                rest.push_str(&inner_rest);
                rest.push_str("}\n");
            }
            if !inner_kf.is_empty() {
                kf.push_str(prelude);
                kf.push('{');
                kf.push_str(&inner_kf);
                kf.push_str("}\n");
            }
        } else {
            rest.push_str(&css[item_start..=close]);
            rest.push('\n');
        }
        i = close + 1;
    }
}

fn starts_with_at_keyword(prelude: &str, keyword: &str) -> bool {
    let Some(after_at) = prelude.strip_prefix('@') else {
        return false;
    };
    if after_at.len() < keyword.len() || !after_at[..keyword.len()].eq_ignore_ascii_case(keyword) {
        return false;
    }
    after_at
        .as_bytes()
        .get(keyword.len())
        .is_some_and(|c| c.is_ascii_whitespace() || *c == b'(')
}

fn find_top_level_open_brace(css: &str, mut i: usize) -> Option<usize> {
    let b = css.as_bytes();
    let n = b.len();
    while i < n {
        match b[i] {
            b'{' => return Some(i),
            b'"' | b'\'' => {
                let q = b[i];
                i += 1;
                while i < n {
                    if b[i] == b'\\' {
                        i = (i + 2).min(n);
                    } else if b[i] == q {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
            }
            b'/' if i + 1 < n && b[i + 1] == b'*' => {
                i = css[i + 2..].find("*/").map_or(n, |p| i + 2 + p + 2);
            }
            _ => i += 1,
        }
    }
    None
}

fn find_matching_close_brace(css: &str, open: usize) -> Option<usize> {
    let b = css.as_bytes();
    let n = b.len();
    let mut depth = 0usize;
    let mut i = open;
    while i < n {
        match b[i] {
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
                i += 1;
            }
            b'"' | b'\'' => {
                let q = b[i];
                i += 1;
                while i < n {
                    if b[i] == b'\\' {
                        i = (i + 2).min(n);
                    } else if b[i] == q {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
            }
            b'/' if i + 1 < n && b[i + 1] == b'*' => {
                i = css[i + 2..].find("*/").map_or(n, |p| i + 2 + p + 2);
            }
            _ => i += 1,
        }
    }
    None
}

/// Combines the site's CSS into one file. `files` is (path relative to `src/`, conversion result). `global` is the content of `global.css`.
/// Layers are ordered `@layer global, layout, components, pages;`, and the layer is decided from the path (`layer_of`).
/// Within a layer, files are ordered by path. A local class with the same name as a `global.css` class, overlapping `@keyframes` names,
/// and collisions between renamed names are errors.
pub fn site_css(
    files: &[(String, Scoped)],
    global: Option<&str>,
    base_path: &str,
) -> Result<String, String> {
    if let Some(g) = global {
        check_global(g, base_path).map_err(|e| format!("global.css: {e}"))?;
    }
    let problems = name_problems(files, global);
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    let mut out = String::from("@layer global, layout, components, pages;\n");
    if let Some(g) = global {
        let g = minify(g);
        if !g.is_empty() {
            out.push_str(&format!("@layer global {{\n{g}\n}}\n"));
        }
    }
    for layer in ["layout", "components", "pages"] {
        let mut list: Vec<&(String, Scoped)> = files
            .iter()
            .filter(|(rel, s)| layer_of(rel) == layer && !s.css.is_empty())
            .collect();
        list.sort_by(|a, b| a.0.cmp(&b.0));
        if list.is_empty() {
            continue;
        }
        let body: String = list
            .iter()
            .map(|(_, s)| minify(&s.css))
            .filter(|s| !s.is_empty())
            .collect();
        if body.is_empty() {
            continue;
        }
        out.push_str(&format!("@layer {layer} {{\n{body}\n}}\n"));
    }
    Ok(out)
}

/// Minifies CSS without external dependencies: strips `/* ... */` comments (preserving token boundaries),
/// collapses ASCII whitespace runs, trims redundant whitespace around `{`, `}`, `;`, `,`, `>`, and after `:`,
/// and removes redundant `;` immediately before `}`.
///
/// Semantics preserved:
/// - Quoted string literals (`"..."`, `'...'`) and backslash escape sequences are kept verbatim.
/// - Whitespace before `:` is preserved so descendant combinators before pseudo-classes (`.a :focus-visible`) remain intact.
/// - Whitespace around `+`, `-`, `*`, `/`, `(`, `)`, `~` is preserved so `calc()`/`min()`/`max()`/`clamp()`, media queries (`and (`),
///   and sibling combinators stay valid.
/// - Custom property values keep internal spaces and whitespace-only values (`--x: ;`).
pub fn minify(css: &str) -> String {
    let b = css.as_bytes();
    let mut out = String::with_capacity(css.len());
    let mut i = 0;
    let mut pending_space = false;
    let mut last_escaped = false;

    let is_trim_both = |c: u8| matches!(c, b'{' | b'}' | b';' | b',' | b'>');
    let is_prev_token = |c: char| {
        c.is_ascii_alphanumeric()
            || matches!(c, '_' | '-' | '%' | ')' | ']' | '"' | '\'')
            || !c.is_ascii()
    };
    let is_next_token = |c: char| {
        c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '(' | '"' | '\'') || !c.is_ascii()
    };
    let after_custom_prop_colon = |s: &str| -> bool {
        let Some(before_colon) = s.strip_suffix(':') else {
            return false;
        };
        let delim = before_colon.char_indices().rev().find(|&(_, c)| {
            !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii())
        });
        let ident_start = delim.map_or(0, |(pos, ch)| pos + ch.len_utf8());
        let ident = &before_colon[ident_start..];
        if !ident.starts_with("--") {
            return false;
        }
        match delim {
            None => true,
            Some((_, ch)) => matches!(ch, '{' | ';'),
        }
    };

    while i < b.len() {
        // Comments: strip, preserving a space only if adjacent tokens would merge
        if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
            i = css[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2);
            if !pending_space {
                let next_ch = css[i..].chars().next();
                if out.chars().last().is_some_and(is_prev_token)
                    && next_ch.is_some_and(is_next_token)
                {
                    pending_space = true;
                }
            }
            continue;
        }

        // ASCII whitespace: record a pending single space
        if b[i].is_ascii_whitespace() {
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }

        // Quoted strings: copy verbatim including backslash escapes
        if matches!(b[i], b'"' | b'\'') {
            if pending_space {
                let last = out.as_bytes().last().copied();
                if last.is_some_and(|c| !is_trim_both(c) && c != b':') || last_escaped {
                    out.push(' ');
                }
                pending_space = false;
            }
            let quote = b[i];
            out.push(quote as char);
            i += 1;
            while i < b.len() {
                if b[i] == b'\\' {
                    out.push('\\');
                    i += 1;
                    if i < b.len() {
                        let ch = css[i..].chars().next().unwrap();
                        out.push(ch);
                        i += ch.len_utf8();
                    }
                    continue;
                }
                if b[i] == quote {
                    out.push(quote as char);
                    i += 1;
                    break;
                }
                let ch = css[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
            last_escaped = false;
            continue;
        }

        // Backslash escape outside string: copy escape sequence verbatim
        if b[i] == b'\\' {
            if pending_space {
                let last = out.as_bytes().last().copied();
                if last.is_some_and(|c| !is_trim_both(c) && c != b':') || last_escaped {
                    out.push(' ');
                }
                pending_space = false;
            }
            out.push('\\');
            i += 1;
            if i < b.len() {
                let ch = css[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
            last_escaped = true;
            continue;
        }

        let cur = b[i];

        // Remove redundant trailing ';' immediately before '}'
        if cur == b'}' {
            while !last_escaped && out.ends_with(';') {
                out.pop();
            }
            if pending_space && !last_escaped && after_custom_prop_colon(&out) {
                out.push(' ');
            }
            pending_space = false;
            out.push('}');
            last_escaped = false;
            i += 1;
            continue;
        }

        if pending_space {
            let keep_space = if cur == b';' && !last_escaped && after_custom_prop_colon(&out) {
                true
            } else if is_trim_both(cur) {
                false
            } else {
                let last = out.as_bytes().last().copied();
                last_escaped || last.is_some_and(|c| !is_trim_both(c) && c != b':')
            };
            if keep_space {
                out.push(' ');
            }
            pending_space = false;
        }

        let ch = css[i..].chars().next().unwrap();
        out.push(ch);
        last_escaped = false;
        i += ch.len_utf8();
    }

    out
}

/// Minimal checks on `global.css` (2026-11-18, added after review feedback). `global.css` is wrapped in `@layer global { … }`
/// without parsing its content, so if braces are unbalanced, `@layer global` closes there and later rules end up outside the layer.
/// Normal declarations outside any layer beat every layer, so the rule that components and pages can override global would silently flip.
/// - Strings and comments are closed. The depth of `{` and `}` never goes negative and returns to 0 at the end
/// - No `@import`, `@charset`, or `@namespace` (they are invalid inside `@layer` and silently ignored)
/// - Every `url(…)` is a file in `assets/` (or `static/`) (the CSP allows images and fonts of the same site only, and only when the site has them)
pub fn check_global(css: &str, base_path: &str) -> Result<(), String> {
    // Strings and comments are closed, and {} () [] are balanced (stops both an extra } closing @layer global and an unclosed ( swallowing what follows)
    check_brackets(css)?;
    let plain = strip_strings_and_comments(css).to_ascii_lowercase();
    for at in ["@import", "@charset", "@namespace"] {
        if plain.contains(at) {
            return Err(format!(
                "{at} is not allowed (it is invalid inside @layer and would be silently ignored)"
            ));
        }
    }
    // url() names a file in assets/ (or static/), and reaches here after the build has rewritten it to the served path (2026-11-18 for fonts)
    let served = format!("{base_path}/static/");
    for u in static_urls(css)? {
        if !u.path.starts_with(&served) {
            return Err(format!("url({:?}) is not allowed (url() must be a path relative to assets/, or static/ on a site that has that folder, pointing at an image, or at a font inside @font-face; the build rewrites it)", u.path));
        }
    }
    Ok(())
}

/// The checks on the `style.css` of a folder of Markdown (Issue #347), which is wrapped in `@layer markdown { … }` as
/// `global.css` is in its layer, without parsing its content. The error is the line and the reason.
/// - Strings and comments are closed, and `{}`, `()` and `[]` are balanced ([`check_brackets`])
/// - No `@import`, `@charset`, or `@namespace` (they are invalid inside `@layer` and silently ignored)
/// - No `url(…)`: the build does not read the files of `assets/` for this file. A font or an image is named in
///   `src/global.css`
/// - Not the text `</style`, which would end the `<style>` the CSS is written in
///
/// As in [`check_global`], what a string or a comment holds is not read.
pub fn check_folder(css: &str) -> Result<(), String> {
    check_of_folder(css, "style.css")
}

/// [`check_folder`] for the CSS of a `<style>` of the folder's `layout.html`: the same list, and the message names
/// where the CSS is written. The line is one of that `<style>`.
pub fn check_layout_style(css: &str) -> Result<(), String> {
    check_of_folder(css, "the <style> of layout.html")
}

/// The `<style>` elements of a file that [`scope_file`] reads as the file's CSS, each with the line its CSS starts at.
pub fn light_styles(src: &str) -> Result<Vec<(String, usize)>, SyntaxError> {
    scan_html(src).map(|scan| scan.styles)
}

fn check_of_folder(css: &str, written_in: &str) -> Result<(), String> {
    check_brackets(css)?;
    let line = |at: usize| css[..at].matches('\n').count() + 1;
    if let Some(at) = css.to_ascii_lowercase().find("</style") {
        return Err(format!(
            "line {}: the text </style cannot be written here (the CSS goes inside a <style>)",
            line(at)
        ));
    }
    let plain = blank_strings_and_comments(css).to_ascii_lowercase();
    let mut found: Vec<(usize, String)> = Vec::new();
    for at in ["@import", "@charset", "@namespace"] {
        if let Some(i) = plain.find(at) {
            found.push((i, format!("{at} is not allowed (it is invalid inside @layer and would be silently ignored)")));
        }
    }
    if let Some(i) = plain.find("url(") {
        found.push((i, format!("url(…) is not allowed in {written_in}. Name a font or an image in src/global.css, which reads it from assets/")));
    }
    found.sort();
    match found.first() {
        Some((at, why)) => Err(format!("line {}: {why}", line(*at))),
        None => Ok(()),
    }
}

/// `css` with what its strings and comments hold blanked, byte for byte: a position in it is the same position in `css`.
fn blank_strings_and_comments(css: &str) -> String {
    let mut out = css.as_bytes().to_vec();
    let b = css.as_bytes();
    let mut blank = |from: usize, to: usize| {
        for byte in &mut out[from..to.min(b.len())] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    };
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' | b'\'' => {
                let end = string_end(b, i).unwrap_or(b.len());
                blank(i, end);
                i = end;
            }
            b'/' if b[i..].starts_with(b"/*") => {
                let end = css[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2);
                blank(i, end);
                i = end;
            }
            _ => i += 1,
        }
    }
    // Only ASCII bytes were kept or written over whole runs of a string or a comment
    String::from_utf8_lossy(&out).into_owned()
}

/// One `url(…)` in the CSS. The range is from the start of `url(` to just after `)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlRef {
    pub start: usize,
    pub end: usize,
    pub path: String,
    /// Inside a top-level `@font-face { … }`: the file is a font. Anywhere else it is an image
    pub font: bool,
}

// Return the byte after the closing quote. Escaped line endings continue the string.
fn string_end(b: &[u8], start: usize) -> Option<usize> {
    let mut i = start + 1;
    while let Some(&c) = b.get(i) {
        match c {
            b'\\' if b[i..].starts_with(b"\\\r\n") => i += 3,
            b'\\' => i += 2,
            b'\n' | b'\r' | 0x0c => return None,
            _ if c == b[start] => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

/// Finds every `url(…)`, each with whether it is inside a top-level `@font-face { … }` (a font) or not (an image).
/// Only the quoted form is read; an unquoted `url(` is an error. What the path may be is the caller's check: the build
/// rewrites it to a file in `assets/` or `static/` (`rewrite_static_urls`), so fonts and images are served from the same site (plan 11.2).
/// Strings and comments are not read.
pub fn static_urls(css: &str) -> Result<Vec<UrlRef>, String> {
    let b = css.as_bytes();
    let line = |at: usize| css[..at].matches('\n').count() + 1;
    let mut found = Vec::new();
    // The prelude of the open block (the text before `{`)
    let mut stack: Vec<String> = Vec::new();
    let mut prelude = String::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'/' if b[i..].starts_with(b"/*") => {
                i = css[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2);
                continue;
            }
            b'"' | b'\'' => {
                let end = string_end(b, i).unwrap_or(b.len());
                prelude.push_str(&css[i..end]);
                i = end;
                continue;
            }
            // { } ; are not added to the prelude (so the previous } does not leak into the next rule's prelude)
            b'{' => {
                stack.push(prelude.trim().to_ascii_lowercase());
                prelude.clear();
                i += 1;
                continue;
            }
            b'}' => {
                stack.pop();
                prelude.clear();
                i += 1;
                continue;
            }
            b';' => {
                prelude.clear();
                i += 1;
                continue;
            }
            _ if b[i..].len() >= 4
                && b[i..i + 4].eq_ignore_ascii_case(b"url(")
                && (i == 0
                    || !(b[i - 1].is_ascii_alphanumeric() || matches!(b[i - 1], b'-' | b'_'))) =>
            {
                let font = stack.len() == 1 && stack[0] == "@font-face";
                let mut j = i + 4;
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                let Some(&q) = b.get(j).filter(|c| matches!(c, b'"' | b'\'')) else {
                    return Err(format!("line {}: quote the argument of url()", line(i)));
                };
                let Some(close) = css[j + 1..].find(q as char).map(|e| j + 1 + e) else {
                    return Err(format!(
                        "line {}: the quote in url() is not closed",
                        line(i)
                    ));
                };
                let path = css[j + 1..close].to_string();
                let mut k = close + 1;
                while k < b.len() && b[k].is_ascii_whitespace() {
                    k += 1;
                }
                if b.get(k) != Some(&b')') {
                    return Err(format!("line {}: url() is not closed", line(i)));
                }
                found.push(UrlRef {
                    start: i,
                    end: k + 1,
                    path,
                    font,
                });
                i = k + 1;
                continue;
            }
            _ => {}
        }
        let ch = css[i..].chars().next().unwrap();
        prelude.push(ch);
        i += ch.len_utf8();
    }
    Ok(found)
}

/// Separates top-level `@font-face { … }` from the other rules. Returns (`@font-face` only, the rest).
/// Used to put just the font declarations in a separate, cached file (2026-11-19. The comparison in plan 11.2).
/// `{` and `}` inside strings and comments are not counted.
pub fn split_font_faces(css: &str) -> (String, String) {
    let b = css.as_bytes();
    let (mut fonts, mut rest) = (String::new(), String::new());
    let mut depth = 0usize;
    let mut rule_start = 0usize;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'/' if b[i..].starts_with(b"/*") => {
                i = css[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2);
                continue;
            }
            b'"' | b'\'' => {
                i = string_end(b, i).unwrap_or(b.len());
                continue;
            }
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let rule = &css[rule_start..=i];
                    // Skip comments and whitespace before the rule
                    let mut head = rule.trim_start();
                    while let Some(after) = head.strip_prefix("/*") {
                        head = after
                            .find("*/")
                            .map_or("", |e| &after[e + 2..])
                            .trim_start();
                    }
                    if head.to_ascii_lowercase().starts_with("@font-face") {
                        fonts.push_str(rule.trim());
                        fonts.push('\n');
                    } else {
                        rest.push_str(rule);
                    }
                    rule_start = i + 1;
                }
            }
            b';' if depth == 0 => {
                rest.push_str(&css[rule_start..=i]);
                rule_start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    rest.push_str(&css[rule_start..]);
    (fonts, rest)
}

/// What a `url(…)` may name: a path relative to `assets/` (or to `static/`, on a site that still has it), quoted. A font inside `@font-face`, an image anywhere else.
pub const URL_RULE: &str = "url(…) takes a file in assets/ (static/ on a site that has that folder), as a path relative to the folder in quotes: an image (url(\"img/pattern.png\")), or a font inside @font-face in global.css (url(\"fonts/a.woff2\")). Another site and data: are not allowed";

/// Rewrites every `url("…")` (a path relative to `folder`: `assets`, or `static`) to the serving path returned by `resolve(path, font)`:
/// `url("fonts/x.woff2")` in `@font-face`, `url("img/x.png")` anywhere else. An error, with the line in `css`, if
/// `resolve` returns `None` (missing, or not of that kind).
pub fn rewrite_static_urls(
    css: &str,
    folder: &str,
    resolve: &dyn Fn(&str, bool) -> Option<String>,
) -> Result<String, String> {
    let mut out = String::new();
    let mut last = 0;
    for u in static_urls(css)? {
        let Some(to) = resolve(&u.path, u.font) else {
            let line = css[..u.start].matches('\n').count() + 1;
            return Err(if u.font {
                format!("line {line}: the font in url({:?}) is not in {folder}/ (use a path relative to {folder}/, .woff2 or .woff)", u.path)
            } else {
                format!("line {line}: the image in url({:?}) is not in {folder}/ (use a path relative to {folder}/: png, jpg, webp, avif, gif, ico or svg; a font goes inside @font-face)", u.path)
            });
        };
        out.push_str(&css[last..u.start]);
        out.push_str(&format!("url(\"{to}\")"));
        last = u.end;
    }
    out.push_str(&css[last..]);
    Ok(out)
}

/// Whether brackets (`{}`, `()`, `[]`) are balanced (not counting inside strings and comments). For an unclosed `(` or `[`,
/// the browser keeps reading until it closes, so in the combined CSS it can swallow rules from later files
/// (2026-11-18, added after review feedback). If unbalanced, returns a message with the line number.
pub fn check_brackets(css: &str) -> Result<(), String> {
    match bracket_problem(css) {
        None => Ok(()),
        Some((at, msg)) => Err(format!(
            "line {}: {msg}",
            css[..at].matches('\n').count() + 1
        )),
    }
}

/// If brackets are unbalanced, the position (byte offset in `css`) and a message. The caller converts it to a line in the file.
/// The character after `\` is skipped (`\"` in a string, `\(` or `\[` in a name are neither brackets nor quotes. 2026-11-18).
fn bracket_problem(css: &str) -> Option<(usize, String)> {
    let b = css.as_bytes();
    let mut stack: Vec<(u8, usize)> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => {
                i += 2;
                continue;
            }
            b'"' | b'\'' => {
                let Some(end) = string_end(b, i) else {
                    return Some((i, "unclosed string".into()));
                };
                i = end;
                continue;
            }
            b'/' if b[i..].starts_with(b"/*") => {
                let Some(e) = css[i + 2..].find("*/") else {
                    return Some((i, "unclosed comment".into()));
                };
                i += 2 + e + 2;
                continue;
            }
            c @ (b'{' | b'(' | b'[') => stack.push((c, i)),
            c @ (b'}' | b')' | b']') => {
                let open = match c {
                    b'}' => b'{',
                    b')' => b'(',
                    _ => b'[',
                };
                match stack.pop() {
                    Some((o, _)) if o == open => {}
                    Some((o, at)) => {
                        return Some((
                            at,
                            format!(
                                "{1} appears before this {0} is closed",
                                o as char, c as char
                            ),
                        ));
                    }
                    None => return Some((i, format!("unmatched {}", c as char))),
                }
            }
            _ => {}
        }
        i += 1;
    }
    stack.last().map(|(o, at)| (*at, format!("this {} is not closed (browsers keep reading until it closes, swallowing the rules of the files that follow)", *o as char)))
}

/// The file's layer, from its folder (the path relative to src/): a file directly in `components/` whose name starts
/// with `layout` (in any case: `layout.html`, `Layout_wide.html`) is layout; under `pages/` it is pages; everything else
/// is components. A file in a folder under `components/` is a part of that component whatever its name
/// (`components/card/layout_row.html` is components): parts live in their owner's folder, and a name there must not
/// change the layer (2026-11-28).
pub fn layer_of(rel: &str) -> &'static str {
    let direct = rel
        .strip_prefix("components/")
        .filter(|name| !name.contains('/'));
    if direct.is_some_and(|name| {
        name.get(..6)
            .is_some_and(|start| start.eq_ignore_ascii_case("layout"))
    }) {
        "layout"
    } else if rel.starts_with("pages/") {
        "pages"
    } else {
        "components"
    }
}

// ---- HTML side ----

/// Single-pass HTML scan output: stripped HTML, extracted Light DOM styles, kept DSD inline styles,
/// and byte offsets (in `html` coordinates) for quoted `class` values, unquoted `class` attributes,
/// and `<html>`/`<body>` `class` values.
struct HtmlScan {
    html: String,
    styles: Vec<(String, usize)>,
    inline_styles: Vec<String>,
    class_ranges: Vec<(usize, usize)>,
    unquoted_classes: Vec<usize>,
    root_class_ranges: Vec<(usize, usize)>,
}

/// Scans `src` in a single pass with one lowercased copy:
/// - Extracts `<style>` for Light DOM. A `<style>` inside `<template>` is kept if it is declarative Shadow DOM (`shadowrootmode`)
///   (hashed for CSP), and is an error inside an ordinary `<template>` (when cloned, unrenamed styles would end up in Light DOM).
/// - Collects `class` attribute value ranges (quoted), unquoted `class` positions, and `<html>`/`<body>` `class` ranges
///   in `html` coordinates, excluding tags inside declarative Shadow DOM (while still checking the DSD `<template>` start tag itself).
///
/// Tags are read with `html::start_tag` (`<style>` inside an attribute value is text. 2026-11-18).
fn scan_html(src: &str) -> Result<HtmlScan, SyntaxError> {
    let lower = src.to_ascii_lowercase();
    let b = lower.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut styles = Vec::new();
    let mut inline_styles = Vec::new();
    let mut class_ranges = Vec::new();
    let mut unquoted_classes = Vec::new();
    let mut root_class_ranges = Vec::new();
    // For each open <template>, whether it is DSD
    let mut templates: Vec<bool> = Vec::new();
    let mut last = 0;
    let mut i = 0;
    let line_at = |p: usize| src[..p].matches('\n').count() + 1;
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
            templates.pop();
            i = html::end_tag_end(&lower, i);
            continue;
        }
        let Some(tag) = html::start_tag(&lower, i) else {
            i += 1;
            continue;
        };
        if tag.name == "style" {
            let Some(close) = html::find_end_tag(&lower, "style", tag.end) else {
                return Err(SyntaxError {
                    line: line_at(i),
                    msg: "<style> is not closed".into(),
                });
            };
            let Some(end) = html::plain_end_tag_end(&lower, close, "style") else {
                return Err(SyntaxError {
                    line: line_at(close),
                    msg: html::broken_end_tag("style"),
                });
            };
            let body = &src[tag.end..close];
            match templates.last() {
                Some(true) => inline_styles.push(body.to_string()),
                Some(false) => {
                    return Err(SyntaxError { line: line_at(i), msg: "<style> is not allowed inside an ordinary <template> (cloning it would insert untransformed styles)".into() })
                }
                None => {
                    // Reject attributes (any kind of whitespace). <style > with no attributes is allowed
                    if !tag.attrs.is_empty() {
                        return Err(SyntaxError { line: line_at(i), msg: "attributes are not allowed on <style>".into() });
                    }
                    out.push_str(&src[last..i]);
                    // Keep as many newlines as were removed (so template error line numbers do not shift)
                    out.push_str(&"\n".repeat(src[i..end].matches('\n').count()));
                    styles.push((body.to_string(), line_at(tag.end)));
                    last = end;
                }
            }
            i = end;
            continue;
        }
        // Ignore tags inside DSD (when any open template is DSD). The start tag of the DSD template itself is checked
        if !templates.contains(&true) {
            if let Some(class) = tag.attr("class") {
                match class.value {
                    Some((start, end)) if class.quoted => {
                        let range = (start - last + out.len(), end - last + out.len());
                        class_ranges.push(range);
                        if matches!(tag.name, "html" | "body") {
                            root_class_ranges.push(range);
                        }
                    }
                    Some((start, _)) => unquoted_classes.push(start - last + out.len()),
                    None => {}
                }
            }
        }
        if tag.name == "template" {
            templates.push(html::is_dsd(&lower, &tag));
        }
        // Skip other start tags whole, including attribute values (<style> or <template> inside an attribute value is text)
        i = tag.end;
    }
    out.push_str(&src[last..]);
    Ok(HtmlScan {
        html: out,
        styles,
        inline_styles,
        class_ranges,
        unquoted_classes,
        root_class_ranges,
    })
}

/// Renames local classes in a `class` attribute. Other words (`global.css` classes, interpolation) stay as they are.
fn rewrite_class_attrs(
    html: &str,
    ranges: &[(usize, usize)],
    renamed: &HashMap<String, String>,
) -> String {
    let mut out = String::with_capacity(html.len());
    let mut last = 0;
    for &(a, b) in ranges {
        out.push_str(&html[last..a]);
        let value = &html[a..b];
        let mut k = 0;
        // Keep whitespace as is and replace only the words
        while k < value.len() {
            let rest = &value[k..];
            let ws = rest.len()
                - rest
                    .trim_start_matches(|c: char| c.is_ascii_whitespace())
                    .len();
            out.push_str(&rest[..ws]);
            k += ws;
            let rest = &value[k..];
            let word_len = rest
                .find(|c: char| c.is_ascii_whitespace())
                .unwrap_or(rest.len());
            let word = &rest[..word_len];
            if let Some(new_name) = renamed.get(word) {
                out.push_str(new_name);
            } else {
                out.push_str(word);
            }
            k += word_len;
        }
        last = b;
    }
    out.push_str(&html[last..]);
    out
}

// ---- CSS side ----

struct Reader<'a, 'r> {
    s: &'a str,
    b: &'a [u8],
    i: usize,
    line0: usize,
    /// The classes the file puts on its own `<html>` and `<body>`
    root_classes: &'r BTreeSet<&'r str>,
}

impl<'a, 'r> Reader<'a, 'r> {
    /// Returns an error at the line of `pos` (byte offset in the CSS).
    fn err_at(&self, pos: usize, msg: impl Into<String>) -> SyntaxError {
        SyntaxError {
            line: self.line0 + self.s[..pos.min(self.s.len())].matches('\n').count(),
            msg: msg.into(),
        }
    }
    fn err(&self, msg: impl Into<String>) -> SyntaxError {
        SyntaxError {
            line: self.line0 + self.s[..self.i.min(self.s.len())].matches('\n').count(),
            msg: msg.into(),
        }
    }
    /// Skips whitespace and comments
    fn skip(&mut self) -> Result<(), SyntaxError> {
        loop {
            while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
            if self.b[self.i..].starts_with(b"/*") {
                let Some(e) = self.s[self.i + 2..].find("*/") else {
                    return Err(self.err("unclosed comment"));
                };
                self.i += 2 + e + 2;
                continue;
            }
            return Ok(());
        }
    }
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }
    fn ident(&mut self) -> &'a str {
        let start = self.i;
        while self.i < self.b.len()
            && (self.b[self.i].is_ascii_alphanumeric() || matches!(self.b[self.i], b'-' | b'_'))
        {
            self.i += 1;
        }
        &self.s[start..self.i]
    }
    /// Reads until one of `until` (does not look inside strings and comments). An error if `{` comes first (when `stop_at_brace` is false).
    fn scan_until(&mut self, until: &[u8]) -> Result<(usize, usize), SyntaxError> {
        let start = self.i;
        while self.i < self.b.len() {
            let c = self.b[self.i];
            if until.contains(&c) {
                return Ok((start, self.i));
            }
            match c {
                b'"' | b'\'' => {
                    self.i =
                        string_end(self.b, self.i).ok_or_else(|| self.err("unclosed string"))?;
                }
                b'/' if self.b[self.i..].starts_with(b"/*") => {
                    let Some(e) = self.s[self.i + 2..].find("*/") else {
                        return Err(self.err("unclosed comment"));
                    };
                    self.i += 2 + e + 2;
                }
                b'\\' => return Err(self.err("CSS \\ escapes are not allowed")),
                _ => self.i += 1,
            }
        }
        Ok((start, self.i))
    }
}

/// Reads CSS and returns it with local classes renamed by `rename`. Adds `@keyframes` names to `keyframes`.
fn parse_stylesheet(
    css: &str,
    line0: usize,
    root_classes: &BTreeSet<&str>,
    rename: &mut dyn FnMut(&str, ClassOf, &mut String),
    keyframes: &mut BTreeSet<String>,
) -> Result<String, SyntaxError> {
    #[cfg(test)]
    tests::PARSE_STYLESHEET_CALLS.with(|n| n.set(n.get() + 1));
    let mut r = Reader {
        s: css,
        b: css.as_bytes(),
        i: 0,
        line0,
        root_classes,
    };
    let out = parse_items(&mut r, rename, keyframes, false)?;
    if r.i < r.b.len() {
        return Err(r.err("unmatched }"));
    }
    Ok(out)
}

fn parse_items(
    r: &mut Reader,
    rename: &mut dyn FnMut(&str, ClassOf, &mut String),
    keyframes: &mut BTreeSet<String>,
    nested: bool,
) -> Result<String, SyntaxError> {
    let mut out = String::new();
    loop {
        r.skip()?;
        match r.peek() {
            None => {
                if nested {
                    return Err(r.err("{ is not closed"));
                }
                return Ok(out);
            }
            Some(b'}') if nested => return Ok(out),
            Some(b'}') => return Err(r.err("unmatched }")),
            Some(b'@') => {
                r.i += 1;
                let name = r.ident().to_ascii_lowercase();
                match name.as_str() {
                    // Conditional group rules: a condition and the same items inside as at the top. The rules inside are
                    // read as any other rule, so their local classes are renamed (in global.css they could not be named)
                    "media" | "supports" | "container" => {
                        let (a, b) = r.scan_until(b"{;}")?;
                        if r.peek() != Some(b'{') {
                            return Err(r.err(format!("missing {{ after @{name}")));
                        }
                        if let Some((at, msg)) = bracket_problem(&r.s[a..b]) {
                            return Err(r.err_at(a + at, format!("brackets in the @{name} condition: {msg}")));
                        }
                        let prelude = r.s[a..b].trim().to_string();
                        let plain = strip_strings_and_comments(&prelude).to_ascii_lowercase();
                        if plain.contains("url(") {
                            return Err(r.err("url(…) is not allowed"));
                        }
                        // @supports selector(.x): the class inside would not be renamed
                        if name == "supports" && plain.contains("selector(") {
                            return Err(r.err("@supports selector(…) is not allowed (a class inside it is not renamed); test a property: @supports (display: grid)"));
                        }
                        if name == "container" && prelude.is_empty() {
                            return Err(r.err("missing the condition after @container"));
                        }
                        r.i += 1;
                        let inner = parse_items(r, rename, keyframes, true)?;
                        r.i += 1; // }
                        out.push_str(&format!("@{name} {prelude}{{{inner}}}\n"));
                    }
                    // The style an element starts a transition from. Only the form with rules inside (the form inside a rule is nesting)
                    "starting-style" => {
                        r.skip()?;
                        if r.peek() != Some(b'{') {
                            return Err(r.err("missing { after @starting-style"));
                        }
                        r.i += 1;
                        let inner = parse_items(r, rename, keyframes, true)?;
                        r.i += 1; // }
                        out.push_str(&format!("@starting-style{{{inner}}}\n"));
                    }
                    "keyframes" => {
                        r.skip()?;
                        let kname = r.ident().to_string();
                        if kname.is_empty() {
                            return Err(r.err("missing @keyframes name"));
                        }
                        r.skip()?;
                        if r.peek() != Some(b'{') {
                            return Err(r.err("missing { after the @keyframes name"));
                        }
                        let start = r.i;
                        r.i += 1;
                        // The content is a sequence of "from / to / % { declarations }"
                        loop {
                            r.skip()?;
                            match r.peek() {
                                Some(b'}') => {
                                    r.i += 1;
                                    break;
                                }
                                None => return Err(r.err("@keyframes is not closed")),
                                _ => {
                                    let (a, b) = r.scan_until(b"{};")?;
                                    if r.peek() != Some(b'{') || !r.s[a..b].trim().bytes().all(|c| c.is_ascii_alphanumeric() || b"%., ".contains(&c)) {
                                        return Err(r.err("@keyframes may contain only from, to, percentages, and { declarations }"));
                                    }
                                    r.i += 1;
                                    declarations(r)?;
                                    r.i += 1;
                                }
                            }
                        }
                        keyframes.insert(kname.clone());
                        out.push_str(&format!("@keyframes {kname} {}\n", &r.s[start + r.s[start..].find('{').unwrap()..r.i]));
                    }
                    "" => return Err(r.err("missing name after @")),
                    other => {
                        return Err(r.err(format!(
                            "@{other} is not allowed in component and page CSS (only @media, @supports, @container, @starting-style and @keyframes are; the build adds @layer; put @font-face, @property, and the like in global.css; @import, @charset, and @namespace are not allowed anywhere)"
                        )))
                    }
                }
            }
            Some(_) => {
                let (a, b) = r.scan_until(b"{;}")?;
                if r.peek() != Some(b'{') {
                    return Err(r.err("missing { after the selector"));
                }
                let selector = transform_selectors(r, &r.s[a..b], rename)?;
                r.i += 1;
                let decls = declarations(r)?;
                r.i += 1; // }
                out.push_str(&format!("{selector}{{{decls}}}\n"));
            }
        }
    }
}

/// Declarations from after `{` to before `}`. `{` is not allowed inside (nesting). Neither is `!important`. `url(…)` names an image in assets/ (or static/).
fn declarations(r: &mut Reader) -> Result<String, SyntaxError> {
    let (a, b) = r.scan_until(b"{}")?;
    match r.peek() {
        Some(b'{') => {
            return Err(r.err("CSS nesting is not allowed (write selectors at a single level)"))
        }
        None => return Err(r.err("{ is not closed")),
        _ => {}
    }
    let text = &r.s[a..b];
    if let Some((at, msg)) = bracket_problem(text) {
        return Err(r.err_at(a + at, format!("brackets in a declaration: {msg}")));
    }
    let plain = strip_strings_and_comments(text).to_ascii_lowercase();
    // There may be whitespace, newlines, or tabs between ! and important
    if plain
        .split('!')
        .skip(1)
        .any(|rest| rest.trim_start().starts_with("important"))
    {
        return Err(r.err("!important is not allowed in component and page CSS (global.css only; it reverses @layer order, so pages could no longer override shared styles)"));
    }
    // An image in assets/ (or static/), by its path relative to the folder (the build rewrites it to the served path, as it does for fonts)
    if plain.contains("url(") {
        let urls = static_urls(text).map_err(|_| r.err(URL_RULE))?;
        if urls.iter().any(|u| {
            !crate::static_rel_ok(&u.path)
                || !matches!(
                    crate::static_kind(&u.path),
                    Some((crate::StaticKind::Image, _))
                )
        }) {
            return Err(r.err(URL_RULE));
        }
    }
    Ok(text.trim().to_string())
}

fn strip_strings_and_comments(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' | b'\'' => {
                i = string_end(b, i).unwrap_or(b.len());
                out.push_str("\"\"");
            }
            b'/' if b[i..].starts_with(b"/*") => {
                i = s[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2)
            }
            _ => {
                let ch = s[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    out
}

const PSEUDO_CLASSES: &[&str] = &[
    "hover",
    "focus",
    "focus-visible",
    "focus-within",
    "active",
    "visited",
    "link",
    "disabled",
    "enabled",
    "checked",
    "required",
    "optional",
    "invalid",
    "valid",
    "placeholder-shown",
    "empty",
    "first-child",
    "last-child",
    "only-child",
    "first-of-type",
    "last-of-type",
    "only-of-type",
    "target",
    "defined",
    "open",
    "user-invalid",
    "user-valid",
    "in-range",
    "out-of-range",
    "read-only",
    "read-write",
    "indeterminate",
    "default",
    "autofill",
    "popover-open",
    "modal",
    "fullscreen",
    "any-link",
];
const PSEUDO_ELEMENTS: &[&str] = &[
    "before",
    "after",
    "placeholder",
    "marker",
    "selection",
    "first-line",
    "first-letter",
    "backdrop",
    "file-selector-button",
    "details-content",
    "cue",
    "target-text",
    "spelling-error",
    "grammar-error",
];
/// Pseudo-classes that take names and not a selector: `:state(open)` (a custom element's state), `:dir(rtl)`, `:lang(en, fr)`
const PSEUDO_NAME_FUNCTIONS: &[&str] = &["state", "dir", "lang"];

/// Where a selector is read: at the top of a rule, or inside `:not(…)`, `:has(…)`, `:is(…)` or `:where(…)`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Within {
    /// A branch of a rule's selector list: its first compound has a local class
    Rule,
    /// An argument of `:not()`: one compound, no combinator
    Not,
    /// An argument of `:has()`: may start with `>`
    Has,
    /// An argument of `:is()` or `:where()` on a part of the file: one compound, no combinator
    Any,
    /// An argument of `:is()` or `:where()` that is a condition on the page (`:where(html.dark, body.dark) .card`): `html`,
    /// `body` or `:root`, with classes and attributes. Its classes are the page's, not the file's, and are not renamed
    Page,
}

/// Whose class a selector names: the file's own (a local class, renamed), or the page's, in a condition on the page.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ClassOf {
    File,
    Page,
}

/// The elements a condition on the page can name: the document's root and its body.
const PAGE_ROOTS: &[&str] = &["html", "body", ":root"];

/// `html`, `body` or `:root` at the start of `part`, as a whole name (`html.dark`, not `htmlx`), in any letter case
/// (`HTML.dark`, `:ROOT`: an element name and a pseudo-class are ASCII case-insensitive in an HTML document).
fn starts_with_page_root(part: &str) -> bool {
    PAGE_ROOTS.iter().any(|root| {
        part.get(..root.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(root))
            && !part[root.len()..]
                .starts_with(|c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    })
}
const PSEUDO_FUNCTIONS: &[&str] = &[
    "nth-child",
    "nth-last-child",
    "nth-of-type",
    "nth-last-of-type",
];

/// Reads a selector list and returns it with local classes renamed.
fn transform_selectors(
    r: &Reader,
    text: &str,
    rename: &mut dyn FnMut(&str, ClassOf, &mut String),
) -> Result<String, SyntaxError> {
    // Remove comments (not replaced with whitespace: .card/**/:hover is the card's own hover, not a descendant). Split the list on , only outside [ ], ( ), and quotes
    let text =
        remove_comments(text).map_err(|msg| r.err(format!("selector {:?}: {msg}", text.trim())))?;
    let mut out = Vec::new();
    for branch in split_top_level_commas(&text) {
        out.push(transform_branch(r, branch.trim(), rename, Within::Rule)?);
    }
    Ok(out.join(", "))
}

/// Removes comments from a selector (strings are left alone). A comment is not whitespace, so surrounding whitespace is kept as is
/// (2026-11-18, fixed after review feedback. Before, it was replaced with whitespace and .card/**/:hover became a descendant hover).
/// Forms where removing the comment joins two names (.card/**/h2 becomes .cardh2) change the meaning, so they are rejected.
fn remove_comments(s: &str) -> Result<String, String> {
    let name =
        |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' | b'\'' => {
                let end = string_end(b, i).ok_or("unclosed string")?;
                out.push_str(&s[i..end]);
                i = end;
            }
            b'/' if b[i..].starts_with(b"/*") => {
                let end = s[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2);
                if name(out.chars().last()) && name(s[end..].chars().next()) {
                    return Err("a comment used to separate names is not supported (removing it would join the names; add a space)".into());
                }
                i = end;
            }
            _ => {
                let ch = s[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    Ok(out)
}

/// Splits on `,` outside `[ ]`, `( )`, and quotes.
fn split_top_level_commas(s: &str) -> Vec<&str> {
    let b = s.as_bytes();
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut start = 0;
    for (i, &c) in b.iter().enumerate() {
        match (quote, c) {
            (Some(_), _) if escaped => escaped = false,
            (Some(_), b'\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(c),
            (None, b'[' | b'(') => depth += 1,
            (None, b']' | b')') => depth -= 1,
            (None, b',') if depth == 0 => {
                parts.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

const SIBLING_WITHOUT_CLASS: &str = "the part after + or ~ has no local class (the element beside a component can belong to the template around it; give the element a class of this file: .row + .row)";

fn transform_branch(
    r: &Reader,
    sel: &str,
    rename: &mut dyn FnMut(&str, ClassOf, &mut String),
    within: Within,
) -> Result<String, SyntaxError> {
    let err = |msg: String| r.err(format!("selector {sel:?}: {msg}"));
    if sel.is_empty() {
        return Err(err("empty".into()));
    }
    let b = sel.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    let mut first_compound = true;
    let mut first_has_class = false;
    // The compound being read has a local class; the one being read comes after + or ~
    let mut compound_has_class = false;
    let mut after_sibling = false;
    // The compound just read is a condition on the page (`:where(html.dark)`), and one was read before
    let mut page_condition = false;
    let mut had_page_condition = false;
    let read_ident = |i: &mut usize| -> &str {
        let start = *i;
        while *i < b.len() && (b[*i].is_ascii_alphanumeric() || matches!(b[*i], b'-' | b'_')) {
            *i += 1;
        }
        &sel[start..*i]
    };
    while i < b.len() {
        // `html.dark .card`, `body[data-wide] > .card`: the first part names html, body or :root and something follows. It is
        // a condition on the page, the same as `:where(html.dark) .card`
        if within == Within::Rule
            && first_compound
            && (out.is_empty() || out.ends_with(' '))
            && starts_with_page_root(&sel[i..])
        {
            let end = compound_end(sel, i);
            // A file that is a whole document can have the class on its own <html> or <body> (<html class="shell">,
            // `html.shell .card`). That is a local class on the first part, read as any other: the file's element, not a
            // condition on a page around it
            if end < b.len() && !names_class_of(&sel[i..end], r.root_classes) {
                if had_page_condition {
                    return Err(err("two conditions on the page in a row (write them as one: html.dark[data-wide])".into()));
                }
                out.push_str(&transform_branch(r, &sel[i..end], rename, Within::Page)?);
                page_condition = true;
                had_page_condition = true;
                i = end;
                continue;
            }
        }
        match b[i] {
            c if c.is_ascii_whitespace() || matches!(c, b'>' | b'+' | b'~') => {
                // Combinators: whitespace (descendant), > (child), + and ~ (siblings)
                if within == Within::Not {
                    return Err(err("a combinator is not allowed inside :not() (write one compound: :not(.a), :not([data-open]))".into()));
                }
                if matches!(within, Within::Any | Within::Page) {
                    return Err(err("a combinator is not allowed inside :is() or :where() (write one compound in each alternative: :is(.a, .b), :where(html.dark, body.dark))".into()));
                }
                let mut symbol: Option<u8> = None;
                while i < b.len()
                    && (b[i].is_ascii_whitespace() || matches!(b[i], b'>' | b'+' | b'~'))
                {
                    if !b[i].is_ascii_whitespace() {
                        if symbol.is_some() {
                            return Err(err("two combinators in a row".into()));
                        }
                        symbol = Some(b[i]);
                    }
                    i += 1;
                }
                if symbol.is_some() && i >= b.len() {
                    return Err(err("nothing after the combinator".into()));
                }
                if page_condition {
                    // The condition is on an ancestor outside the file. The part after it is the rule's first part: it needs
                    // a local class as any first part does, so `first_compound` stays
                    if matches!(symbol, Some(b'+' | b'~')) {
                        return Err(err("+ or ~ after a condition on the page (the file's elements are inside html and body: write a space or >)".into()));
                    }
                    page_condition = false;
                    out.push_str(if symbol.is_some() { " > " } else { " " });
                    continue;
                }
                if within == Within::Rule && first_compound && !first_has_class {
                    return Err(err("the first compound has no local class (component CSS must start from a class of the same file; put site-wide rules in global.css)".into()));
                }
                if after_sibling && !compound_has_class {
                    return Err(err(SIBLING_WITHOUT_CLASS.into()));
                }
                first_compound = false;
                compound_has_class = false;
                // A descendant or a child is inside the element before it, so it is inside the file's own elements. The element
                // after + or ~ is beside it, and may be an element of the template around the component: it needs a local class
                // of its own. Inside :has() a sibling only decides whether the element with :has() matches
                after_sibling = within == Within::Rule && matches!(symbol, Some(b'+' | b'~'));
                // `:has(> b)`: nothing before the combinator
                match symbol {
                    Some(c) if out.is_empty() => out.push_str(&format!("{} ", c as char)),
                    Some(c) => out.push_str(&format!(" {} ", c as char)),
                    None => out.push(' '),
                }
            }
            b'.' => {
                i += 1;
                let name = read_ident(&mut i);
                if name.is_empty() {
                    return Err(err("missing class name after .".into()));
                }
                if first_compound {
                    first_has_class = true;
                }
                compound_has_class = true;
                out.push('.');
                // A class of html or body is the page's: no file has it as a local class
                // In a condition on the page, a class is the page's, unless the file has it on its own <html> or <body>
                let page = within == Within::Page && !r.root_classes.contains(name);
                rename(
                    name,
                    if page { ClassOf::Page } else { ClassOf::File },
                    &mut out,
                );
            }
            b'#' => return Err(err("ID selectors are not allowed (use a class)".into())),
            b'*' if within == Within::Page => {
                return Err(err(
                    "* is not allowed in a condition on the page (name html, body or :root)".into(),
                ))
            }
            b'*' => {
                out.push('*');
                i += 1;
            }
            b'[' => {
                // Look for a ] outside quotes (so a value like [data-sep="]"] is not cut in the middle)
                let Some(end) = attr_end(sel, i) else {
                    return Err(err("[ is not closed".into()));
                };
                let inner = &sel[i + 1..end];
                let name: String = inner
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                    .collect();
                if name.is_empty() {
                    return Err(err("missing attribute name".into()));
                }
                if name.eq_ignore_ascii_case("class") {
                    return Err(err("attribute selectors on class are not allowed (the string inside is not renamed, so the CSS would stop matching; express state with data-* or aria-*)".into()));
                }
                let rest = inner[name.len()..].trim();
                if !rest.is_empty() {
                    let ops = ["~=", "|=", "^=", "$=", "*=", "="];
                    let Some(op) = ops.iter().find(|o| rest.starts_with(**o)) else {
                        return Err(err(format!("unsupported attribute operator {rest:?}")));
                    };
                    let value = rest[op.len()..].trim();
                    let value = value
                        .strip_suffix(" i")
                        .or_else(|| value.strip_suffix(" s"))
                        .unwrap_or(value)
                        .trim();
                    let quoted = (value.starts_with('"') && value.ends_with('"')
                        || value.starts_with('\'') && value.ends_with('\''))
                        && value.len() >= 2;
                    let ident = !value.is_empty()
                        && value
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
                    if !quoted && !ident {
                        return Err(err(format!("quote the attribute value {value:?}")));
                    }
                    if quoted && value[1..value.len() - 1].contains([']', '\\']) {
                        return Err(err("] and \\ are not allowed in an attribute value".into()));
                    }
                }
                out.push_str(&sel[i..=end]);
                i = end + 1;
            }
            b':' => {
                let element = b.get(i + 1) == Some(&b':');
                i += if element { 2 } else { 1 };
                let name = read_ident(&mut i).to_ascii_lowercase();
                if element && within == Within::Any {
                    // A pseudo-element is not valid in :is() or :where(): the browser drops the alternative, and the rule
                    // would match nothing without a word
                    return Err(err(format!("the pseudo-element ::{name} is not allowed inside :is() or :where() (write it after: .card:is(.big)::before)")));
                }
                if within == Within::Page
                    && (element || name != "root" || b.get(i) == Some(&b'(') || !out.is_empty())
                {
                    return Err(err(format!("a condition on the page takes html, body or :root with classes and attributes, not :{name}")));
                }
                if within == Within::Page {
                    out.push_str(":root");
                } else if element && name == "highlight" {
                    // ::highlight(name) (CSS Custom Highlight API. 2026-11-18). The name is registered in JS CSS.highlights and is a
                    // page-wide name, so it is not renamed like a local class. Only one identifier is allowed in the parentheses
                    if b.get(i) != Some(&b'(') {
                        return Err(err(
                            "::highlight must be written as ::highlight(name)".into()
                        ));
                    }
                    let Some(end) = sel[i..].find(')').map(|e| i + e) else {
                        return Err(err("( is not closed".into()));
                    };
                    let arg = sel[i + 1..end].trim();
                    let ident = arg
                        .bytes()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_' || c == b'-')
                        && arg
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-');
                    if !ident {
                        return Err(err(format!("::highlight() takes a single name (starting with a letter; only alphanumerics, -, and _): {arg:?}")));
                    }
                    out.push_str(&format!("::highlight({arg})"));
                    i = end + 1;
                } else if element && name == "part" {
                    // ::part(name …): the parts a custom element with a shadow root names with part="…". Page-wide names, not renamed
                    if b.get(i) != Some(&b'(') {
                        return Err(err("::part must be written as ::part(name)".into()));
                    }
                    let Some(end) = sel[i..].find(')').map(|e| i + e) else {
                        return Err(err("( is not closed".into()));
                    };
                    let arg = sel[i + 1..end].trim();
                    if arg.is_empty()
                        || !arg
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b' '))
                    {
                        return Err(err(format!(
                            "::part() takes names (alphanumerics, -, and _): {arg:?}"
                        )));
                    }
                    out.push_str(&format!("::part({arg})"));
                    i = end + 1;
                } else if element {
                    if !PSEUDO_ELEMENTS.contains(&name.as_str()) {
                        return Err(err(format!(
                            "the pseudo-element ::{name} is not supported yet"
                        )));
                    }
                    out.push_str(&format!("::{name}"));
                } else if b.get(i) == Some(&b'(') && (name == "not" || name == "has") {
                    // :not(…) and :has(…) only narrow what the compound they are on matches, so the scope stays. The classes
                    // inside are local classes and are renamed; they do not count as the local class of the first compound
                    if within != Within::Rule {
                        return Err(err(format!(
                            ":{name}() inside :not(), :has(), :is() or :where() is not supported"
                        )));
                    }
                    let Some(end) = paren_end(sel, i) else {
                        return Err(err("( is not closed".into()));
                    };
                    let inner = if name == "not" {
                        Within::Not
                    } else {
                        Within::Has
                    };
                    let mut parts = Vec::new();
                    for part in split_top_level_commas(&sel[i + 1..end]) {
                        parts.push(transform_branch(r, part.trim(), rename, inner)?);
                    }
                    out.push_str(&format!(":{name}({})", parts.join(", ")));
                    i = end + 1;
                } else if b.get(i) == Some(&b'(') && (name == "is" || name == "where") {
                    if within != Within::Rule {
                        return Err(err(format!(
                            ":{name}() inside :not(), :has(), :is() or :where() is not supported"
                        )));
                    }
                    let Some(end) = paren_end(sel, i) else {
                        return Err(err("( is not closed".into()));
                    };
                    let alternatives: Vec<&str> = split_top_level_commas(&sel[i + 1..end])
                        .into_iter()
                        .map(str::trim)
                        .collect();
                    let roots = alternatives
                        .iter()
                        .filter(|a| starts_with_page_root(a))
                        .count();
                    // Alone as the first part and followed by a combinator, with html, body or :root in it: a condition on the
                    // page around the file (a theme on <html>). It names an ancestor outside the file, so the part after it
                    // must have a local class. Anywhere else the alternatives only narrow what the part they are on matches,
                    // as :not() does: the scope stays, and a class inside is a local class
                    let alone = first_compound
                        && (out.is_empty() || out.ends_with(' '))
                        && sel[end + 1..].starts_with(|c: char| {
                            c.is_ascii_whitespace() || matches!(c, '>' | '+' | '~')
                        });
                    let inner = if roots > 0 && alone {
                        if roots < alternatives.len() {
                            return Err(err(format!("in :{name}() as a condition on the page, every alternative names html, body or :root (:where(html.dark, body.dark))")));
                        }
                        if had_page_condition {
                            return Err(err("two conditions on the page in a row (write them as one: :where(html.dark[data-wide]))".into()));
                        }
                        page_condition = true;
                        had_page_condition = true;
                        Within::Page
                    } else {
                        Within::Any
                    };
                    let mut parts = Vec::new();
                    for part in alternatives {
                        parts.push(transform_branch(r, part, rename, inner)?);
                    }
                    out.push_str(&format!(":{name}({})", parts.join(", ")));
                    i = end + 1;
                } else if b.get(i) == Some(&b'(') && PSEUDO_NAME_FUNCTIONS.contains(&name.as_str())
                {
                    let Some(end) = sel[i..].find(')').map(|e| i + e) else {
                        return Err(err("( is not closed".into()));
                    };
                    let arg = sel[i + 1..end].trim();
                    if arg.is_empty()
                        || !arg.bytes().all(|c| {
                            c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b',' | b' ')
                        })
                    {
                        return Err(err(format!(
                            ":{name}() takes names (alphanumerics, -, and _): {arg:?}"
                        )));
                    }
                    out.push_str(&format!(":{name}({arg})"));
                    i = end + 1;
                } else if b.get(i) == Some(&b'(') {
                    if !PSEUDO_FUNCTIONS.contains(&name.as_str()) {
                        return Err(err(format!(":{name}() is not supported yet")));
                    }
                    let Some(end) = sel[i..].find(')').map(|e| i + e) else {
                        return Err(err("( is not closed".into()));
                    };
                    let arg = sel[i + 1..end].trim();
                    if arg.is_empty()
                        || !arg
                            .bytes()
                            .all(|c| c.is_ascii_digit() || b"n+- ".contains(&c))
                            && arg != "odd"
                            && arg != "even"
                    {
                        return Err(err(format!(
                            ":{name}() takes only an An+B expression (2n+1, odd, even, and so on)"
                        )));
                    }
                    out.push_str(&format!(":{name}({arg})"));
                    i = end + 1;
                } else {
                    if !PSEUDO_CLASSES.contains(&name.as_str()) {
                        return Err(err(format!(
                            "the pseudo-class :{name} is not supported yet"
                        )));
                    }
                    out.push_str(&format!(":{name}"));
                }
            }
            c if c.is_ascii_alphabetic() => {
                let name = read_ident(&mut i);
                if within == Within::Page
                    && (!(name.eq_ignore_ascii_case("html") || name.eq_ignore_ascii_case("body"))
                        || !out.is_empty())
                {
                    return Err(err(format!(
                        "a condition on the page takes html, body or :root, not {name}"
                    )));
                }
                out.push_str(name);
            }
            b'\\' => return Err(err("\\ escapes are not allowed".into())),
            c => return Err(err(format!("unexpected {:?}", c as char))),
        }
    }
    if after_sibling && !compound_has_class {
        return Err(err(SIBLING_WITHOUT_CLASS.into()));
    }
    if within == Within::Rule && first_compound && !first_has_class {
        return Err(err("no local class (component CSS must start from a class of the same file; put site-wide rules in global.css)".into()));
    }
    Ok(out)
}

/// Whether the compound has a `.class` that is in `classes` (outside `[ ]`, `( )` and quotes).
fn names_class_of(compound: &str, classes: &BTreeSet<&str>) -> bool {
    if classes.is_empty() {
        return false;
    }
    let b = compound.as_bytes();
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut depth = 0usize;
    let mut k = 0;
    while k < b.len() {
        let c = b[k];
        match (quote, c) {
            (Some(_), _) if escaped => escaped = false,
            (Some(_), b'\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(c),
            (None, b'[' | b'(') => depth += 1,
            (None, b']' | b')') => depth = depth.saturating_sub(1),
            (None, b'.') if depth == 0 => {
                let start = k + 1;
                let mut end = start;
                while end < b.len()
                    && (b[end].is_ascii_alphanumeric() || matches!(b[end], b'-' | b'_'))
                {
                    end += 1;
                }
                if classes.contains(&compound[start..end]) {
                    return true;
                }
                k = end;
                continue;
            }
            _ => {}
        }
        k += 1;
    }
    false
}

/// From `start`, the position where the compound ends: the first combinator (whitespace, `>`, `+`, `~`) outside quotes,
/// `[ ]` and `( )`, or the end of the selector.
fn compound_end(sel: &str, start: usize) -> usize {
    let b = sel.as_bytes();
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut depth = 0usize;
    for (k, &c) in b.iter().enumerate().skip(start) {
        match (quote, c) {
            (Some(_), _) if escaped => escaped = false,
            (Some(_), b'\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(c),
            (None, b'[' | b'(') => depth += 1,
            (None, b']' | b')') => depth = depth.saturating_sub(1),
            (None, c)
                if depth == 0 && (c.is_ascii_whitespace() || matches!(c, b'>' | b'+' | b'~')) =>
            {
                return k
            }
            _ => {}
        }
    }
    b.len()
}

/// From the position of `(`, finds the position of the `)` that closes it (outside quotes and `[ ]`, counting `( )` inside).
fn paren_end(sel: &str, open: usize) -> Option<usize> {
    let b = sel.as_bytes();
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let (mut depth, mut square) = (0usize, 0usize);
    for (k, &c) in b.iter().enumerate().skip(open + 1) {
        match (quote, c) {
            (Some(_), _) if escaped => escaped = false,
            (Some(_), b'\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(c),
            (None, b'[') => square += 1,
            (None, b']') => square = square.saturating_sub(1),
            (None, b'(') if square == 0 => depth += 1,
            (None, b')') if square == 0 && depth == 0 => return Some(k),
            (None, b')') if square == 0 => depth -= 1,
            _ => {}
        }
    }
    None
}

/// From the position of `[`, finds the position of the `]` outside quotes.
fn attr_end(sel: &str, open: usize) -> Option<usize> {
    let b = sel.as_bytes();
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    for (k, &c) in b.iter().enumerate().skip(open + 1) {
        match (quote, c) {
            (Some(_), _) if escaped => escaped = false,
            (Some(_), b'\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(c),
            (None, b']') => return Some(k),
            _ => {}
        }
    }
    None
}

/// The names of the `@keyframes` of CSS that is not parsed (`global.css`, and the `style.css` of a folder of Markdown),
/// each as a browser reads it, so that two spellings of one name are one name:
/// - The word after `@` is in any case (`@KEYFRAMES`), and `@-webkit-keyframes` is the same rule.
/// - The name is an identifier or a string, and both name the same animation (`appear` and `"appear"`). Its case is
///   kept (`appear` and `APPEAR` are two animations), and an escape is the character it stands for (`app\65 ar`).
/// - A string or a comment anywhere else is not read.
pub fn unchecked_keyframes(css: &str) -> BTreeSet<String> {
    let b = css.as_bytes();
    let mut names = BTreeSet::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'/' if b[i..].starts_with(b"/*") => i = comment_end(css, i),
            b'"' | b'\'' => i = loose_string(css, i).1,
            b'\\' => i = loose_escape(css, i + 1, false).1,
            b'@' => {
                let (word, end) = loose_ident(css, i + 1);
                i = end;
                if !matches!(
                    word.to_ascii_lowercase().as_str(),
                    "keyframes" | "-webkit-keyframes"
                ) {
                    continue;
                }
                loop {
                    match b.get(i) {
                        Some(c) if c.is_ascii_whitespace() => i += 1,
                        Some(b'/') if b[i..].starts_with(b"/*") => i = comment_end(css, i),
                        _ => break,
                    }
                }
                let (name, end) = if matches!(b.get(i), Some(b'"' | b'\'')) {
                    loose_string(css, i)
                } else {
                    loose_ident(css, i)
                };
                i = end;
                // No name before the {: not a rule a browser keeps, and nothing to compare
                if !name.is_empty() {
                    names.insert(name);
                }
            }
            _ => i += 1,
        }
    }
    names
}

/// The byte after the comment that starts at `i` (the end of the text when it is not closed).
fn comment_end(css: &str, i: usize) -> usize {
    css[i + 2..].find("*/").map_or(css.len(), |e| i + 2 + e + 2)
}

/// The identifier at `i` as CSS reads it, and the byte after it: its escapes are the characters they stand for. Empty
/// when no identifier starts there.
fn loose_ident(css: &str, mut i: usize) -> (String, usize) {
    let b = css.as_bytes();
    let mut out = String::new();
    while i < b.len() {
        match b[i] {
            c if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_') => {
                out.push(c as char);
                i += 1;
            }
            c if c >= 0x80 => {
                let ch = css[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
            // A backslash before a line break is not an escape, and the identifier ends there
            b'\\' if !matches!(b.get(i + 1), Some(b'\n' | b'\r' | 0x0c)) => {
                let (ch, end) = loose_escape(css, i + 1, false);
                out.extend(ch);
                i = end;
            }
            _ => break,
        }
    }
    (out, i)
}

/// The string whose quote is at `i` as CSS reads it, and the byte after its closing quote. A string that is not closed
/// ends at the end of its line.
fn loose_string(css: &str, i: usize) -> (String, usize) {
    let b = css.as_bytes();
    let quote = b[i];
    let mut out = String::new();
    let mut k = i + 1;
    while k < b.len() {
        match b[k] {
            c if c == quote => return (out, k + 1),
            b'\n' | b'\r' | 0x0c => return (out, k),
            b'\\' => {
                let (ch, end) = loose_escape(css, k + 1, true);
                out.extend(ch);
                k = end;
            }
            _ => {
                let ch = css[k..].chars().next().unwrap();
                out.push(ch);
                k += ch.len_utf8();
            }
        }
    }
    (out, k)
}

/// What the escape whose backslash is before `i` stands for, and the byte after it: one to six hex digits with the
/// one white space after them, or the character itself. In a string, a backslash before a line break is nothing.
fn loose_escape(css: &str, i: usize, in_string: bool) -> (Option<char>, usize) {
    let b = css.as_bytes();
    let Some(&first) = b.get(i) else {
        return (if in_string { None } else { Some('\u{fffd}') }, i);
    };
    if first.is_ascii_hexdigit() {
        let mut k = i;
        while k < b.len() && k < i + 6 && b[k].is_ascii_hexdigit() {
            k += 1;
        }
        let code = u32::from_str_radix(&css[i..k], 16).unwrap_or(0);
        if b[k..].starts_with(b"\r\n") {
            k += 2;
        } else if b.get(k).is_some_and(|c| c.is_ascii_whitespace()) {
            k += 1;
        }
        return (
            Some(
                char::from_u32(code)
                    .filter(|c| *c != '\0')
                    .unwrap_or('\u{fffd}'),
            ),
            k,
        );
    }
    if in_string && matches!(first, b'\n' | b'\r' | 0x0c) {
        return (
            None,
            if b[i..].starts_with(b"\r\n") {
                i + 2
            } else {
                i + 1
            },
        );
    }
    let ch = css[i..].chars().next().unwrap();
    (Some(ch), i + ch.len_utf8())
}

/// Loosely collects `global.css` class names and `@keyframes` names (global.css is not checked and is included as is, so this reads it only to detect name collisions).
fn lenient_names(css: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let text = strip_strings_and_comments(css);
    let b = text.as_bytes();
    let mut classes = BTreeSet::new();
    let mut prelude_start = 0;
    // Only look at "the chunk before {" (a selector or @ rule). A . inside declarations is ignored
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'{' => {
                let prelude = text[prelude_start..i].trim();
                if !prelude.starts_with('@') {
                    let pb = prelude.as_bytes();
                    let mut k = 0;
                    while k < pb.len() {
                        if pb[k] == b'.'
                            && pb.get(k + 1).is_some_and(|c| {
                                c.is_ascii_alphabetic() || *c == b'_' || *c == b'-'
                            })
                        {
                            let s = k + 1;
                            k += 1;
                            while k < pb.len()
                                && (pb[k].is_ascii_alphanumeric() || matches!(pb[k], b'-' | b'_'))
                            {
                                k += 1;
                            }
                            classes.insert(prelude[s..k].to_string());
                        } else {
                            k += 1;
                        }
                    }
                }
                prelude_start = i + 1;
            }
            b'}' => {
                prelude_start = i + 1;
            }
            b';' => prelude_start = i + 1,
            _ => {}
        }
        i += 1;
    }
    (classes, unchecked_keyframes(css))
}

#[cfg(test)]
mod tests {
    /// The @keyframes of CSS that is not parsed are read as a browser reads them: two spellings of a name are one
    /// name, and two names are never one
    #[test]
    fn the_keyframes_of_unparsed_css_are_read_as_a_browser_reads_them() {
        let names = |css: &str| unchecked_keyframes(css).into_iter().collect::<Vec<_>>();
        // One name, however it is written
        for css in [
            "@keyframes appear { to { opacity: 1 } }",
            "@keyframes \"appear\" { to { opacity: 1 } }",
            "@keyframes 'appear'{ to { opacity: 1 } }",
            "@KEYFRAMES appear { to { opacity: 1 } }",
            "@KeyFrames/* a */appear/* b */{ to { opacity: 1 } }",
            "@-webkit-keyframes appear { to { opacity: 1 } }",
            "@keyframes app\\65 ar { to { opacity: 1 } }",
            "@keyframes \"app\\000065ar\" { to { opacity: 1 } }",
            "@keyframes \\61ppear { to { opacity: 1 } }",
            "@\\6b eyframes appear { to { opacity: 1 } }",
            "@media (min-width: 40em) { @supports (display: grid) { @keyframes\n\tappear { to { opacity: 1 } } } }",
        ] {
            assert_eq!(names(css), ["appear"], "{css}");
        }
        // The case of a name is kept, and a name in quotes is its own
        assert_eq!(names("@keyframes APPEAR { to { opacity: 1 } }"), ["APPEAR"]);
        assert_eq!(names("@keyframes \"global-fade\" { to { opacity: .5 } }\n@keyframes \"blog-slide\" { to { opacity: .8 } }"), ["blog-slide", "global-fade"]);
        assert_eq!(names("@keyframes \"a b\" {} @keyframes 'it\\'s' {} @keyframes \u{e9}t\u{e9} {} @keyframes a\\{b {}"), ["a b", "a{b", "it's", "\u{e9}t\u{e9}"]);
        // What is in a string or a comment is not a rule, and neither is another at-rule or an escaped @
        assert_eq!(names("/* @keyframes a {} */ .x::before { content: \"@keyframes b {}\" } .y::after { content: '\\'@keyframes c {}' }"), [] as [&str; 0]);
        assert_eq!(names("@font-face { font-family: keyframes } @keyframesx d {} .a\\@keyframes e {} @keyframes { }"), [] as [&str; 0]);
        // Text that ends early is read to its end
        for css in [
            "@keyframes",
            "@keyframes \"ab",
            "@keyframes a\\",
            "/* @keyframes a",
            "@",
        ] {
            unchecked_keyframes(css);
        }
        assert_eq!(names("@keyframes \"ab"), ["ab"]);

        // The check of the site's CSS has the names in one spelling, and the message has the name itself
        let file = |rel: &str, css: &str| {
            (
                rel.to_string(),
                Scoped {
                    html: String::new(),
                    css: String::new(),
                    classes: BTreeSet::new(),
                    keyframes: unchecked_keyframes(css),
                    inline_styles: Vec::new(),
                },
            )
        };
        for style in [
            "@keyframes \"appear\" { to { opacity: .3 } }",
            "@KEYFRAMES appear { to { opacity: .3 } }",
            "@-webkit-keyframes appear { to { opacity: .3 } }",
        ] {
            assert_eq!(name_problems(&[file("content/blog/style.css", style)], Some("@keyframes appear { to { opacity: .9 } }")), ["content/blog/style.css: @keyframes appear has the same name as one in global.css"], "{style}");
            assert_eq!(name_problems(&[file("content/blog/style.css", "@keyframes appear { to { opacity: .9 } }")], Some(style)), ["content/blog/style.css: @keyframes appear has the same name as one in global.css"], "{style}");
        }
        assert_eq!(
            name_problems(
                &[file(
                    "content/blog/style.css",
                    "@keyframes APPEAR { to { opacity: .3 } }"
                )],
                Some("@keyframes appear { to { opacity: .9 } }")
            ),
            [] as [&str; 0]
        );
        assert_eq!(
            name_problems(
                &[file(
                    "content/blog/style.css",
                    "@keyframes \"blog-slide\" { to { opacity: .8 } }"
                )],
                Some("@keyframes \"global-fade\" { to { opacity: .5 } }")
            ),
            [] as [&str; 0]
        );
    }

    /// The style.css of a folder of Markdown: what is refused comes with its line, and strings and comments are not read
    #[test]
    fn the_css_of_a_folder_of_markdown_is_checked() {
        assert_eq!(check_folder("h1 { color: green }\n/* url(a.png) @import */\n.a::before { content: \"@import url(x)\" }\n"), Ok(()));
        assert_eq!(check_folder("h1 { color: green }\n@IMPORT \"a.css\";\n").unwrap_err(), "line 2: @import is not allowed (it is invalid inside @layer and would be silently ignored)");
        assert_eq!(check_folder("@charset \"utf-8\";").unwrap_err(), "line 1: @charset is not allowed (it is invalid inside @layer and would be silently ignored)");
        for css in [
            "\n\nbody { background: url(\"bg.png\") }",
            "\n\nbody { background: URL(bg.png) }",
            "/* é */\n\n@font-face { font-family: A; src: url('a.woff2') }",
        ] {
            assert_eq!(check_folder(css).unwrap_err(), "line 3: url(…) is not allowed in style.css. Name a font or an image in src/global.css, which reads it from assets/", "{css}");
        }
        assert!(check_folder("h1 { color: green }\n}\n")
            .unwrap_err()
            .starts_with("line 2: unmatched }"));
        assert!(check_folder("h1 { color: green\n")
            .unwrap_err()
            .starts_with("line 1: this { is not closed"));
        assert_eq!(
            check_folder(".a { }\n/* </STYLE> */").unwrap_err(),
            "line 2: the text </style cannot be written here (the CSS goes inside a <style>)"
        );
    }

    use super::*;

    fn scope(src: &str) -> Result<Scoped, SyntaxError> {
        scope_file("components/Counter.html", src)
    }

    #[test]
    fn scopes_classes_in_css_and_html() {
        let s = scope("<style>\n.counter { display: flex }\n.counter button, .counter > .label { min-width: 2rem }\n</style>\n<div class=\"counter big\"><span class=\"label\">{x}</span><button>-</button></div>").unwrap();
        let c = local_class_name("components/Counter.html", "counter");
        let l = local_class_name("components/Counter.html", "label");
        assert!(c.starts_with("counter_") && c.len() == "counter_".len() + 6);
        assert!(!s.html.contains("<style"), "{}", s.html);
        assert!(s.html.contains(&format!("class=\"{c} big\"")), "{}", s.html);
        assert!(s.html.contains(&format!("class=\"{l}\"")), "{}", s.html);
        assert!(s.html.contains("{x}"), "interpolation is kept as is");
        assert!(
            s.css.contains(&format!(".{c}{{display: flex}}")),
            "{}",
            s.css
        );
        assert!(
            s.css.contains(&format!(".{c} button, .{c} > .{l}{{")),
            "{}",
            s.css
        );
        assert_eq!(
            s.classes,
            ["counter", "label"].into_iter().map(String::from).collect()
        );
        // Same file and same class always give the same name (they match even if the macros and the build call it separately)
        assert_eq!(
            scope("<style>.counter{a:b}</style><p class=\"counter\">")
                .unwrap()
                .html,
            format!("<p class=\"{c}\">")
        );
        // A different file gives a different name
        assert_ne!(local_class_name("components/Other.html", "counter"), c);
    }

    #[test]
    fn keeps_dsd_styles_and_placeholders() {
        let s = scope("<x-c><template shadowrootmode=\"open\"><style>:host{display:block}</style><b class=\"in\"></b></template></x-c><style>.box{a:b}</style><p class=\"box {kind}\"></p>").unwrap();
        assert_eq!(s.inline_styles, vec![":host{display:block}".to_string()]);
        assert!(
            s.html.contains("<style>:host{display:block}</style>"),
            "the DSD <style> is kept"
        );
        assert!(
            s.html.contains("class=\"in\""),
            "classes inside DSD are not renamed"
        );
        assert!(
            s.html.contains(&format!(
                "class=\"{} {{kind}}\"",
                local_class_name("components/Counter.html", "box")
            )),
            "{}",
            s.html
        );
        // Classes inside an ordinary <template> are renamed, because it is cloned into Light DOM
        let t =
            scope("<style>.row{a:b}</style><template><li class=\"row\"></li></template>").unwrap();
        assert!(t
            .html
            .contains(&local_class_name("components/Counter.html", "row")));
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        for (bad, why) in [
            ("<style>.c{color:red !important}</style><p class=c>", "!important"),
            ("<style>.c{background:url(x.png)}</style><p class=\"c\">", "url without quotes"),
            ("<style>.c{background:url(\"https://other.example/x.png\")}</style><p class=\"c\">", "url of another site"),
            ("<style>.c{background:url(\"//other.example/x.png\")}</style><p class=\"c\">", "url of another site, without the scheme"),
            ("<style>.c{background:url(\"data:image/png;base64,AAAA\")}</style><p class=\"c\">", "data: url"),
            ("<style>.c{background:url(\"/static/img/x.png\")}</style><p class=\"c\">", "a path that is not relative to static/"),
            ("<style>.c{background:url(\"../x.png\")}</style><p class=\"c\">", "a path that leaves static/"),
            ("<style>.c{background:url(\"img/x.png?v=1\")}</style><p class=\"c\">", "a query"),
            ("<style>.c{src:url(\"fonts/a.woff2\")}</style><p class=\"c\">", "a font outside @font-face"),
            ("<style>.c{background:url(\"img/x.html\")}</style><p class=\"c\">", "not an image"),
            ("<style>.c{background:image-set(url(\"img/x.png\") 1x, url(x2.png) 2x)}</style><p class=\"c\">", "one of two without quotes"),
            ("<style>@media (min-width: url(\"img/x.png\")){.c{a:b}}</style><p class=\"c\">", "url in a condition"),
            ("<style>button{a:b}</style>", "no local class in the first compound"),
            ("<style>.c, button{a:b}</style><p class=\"c\">", "one branch has no local class"),
            ("<style>div .c{a:b}</style><p class=\"c\">", "no local class in the first compound"),
            ("<style>.c + p{a:b}</style><p class=\"c\">", "the element after + has no local class"),
            ("<style>.c ~ p{a:b}</style><p class=\"c\">", "the element after ~ has no local class"),
            ("<style>.c ~ p .d{a:b}</style><p class=\"c d\">", "a class further in does not make up for it"),
            ("<style>.c + :not(.d){a:b}</style><p class=\"c d\">", "a class inside :not() is not the element's class"),
            ("<style>.c + [data-x]{a:b}</style><p class=\"c\">", "an attribute is not a local class"),
            ("<style>.c + > .d{a:b}</style><p class=\"c d\">", "two combinators in a row"),
            ("<style>.c +{a:b}</style><p class=\"c\">", "nothing after +"),
            ("<style>+ .c{a:b}</style><p class=\"c\">", "nothing before +"),
            ("<style>.c:not(.d + .d){a:b}</style><p class=\"c d\">", "combinator inside :not()"),
            ("<style>#x{a:b}</style>", "ID"),
            ("<style>.c[class~=\"c\"]{a:b}</style><p class=\"c\">", "attribute selector on class"),
            ("<style>.c:nth-child(.d){a:b}</style><p class=\"c d\">", "selector inside :nth-child"),
            ("<style>.c{a:b; .d{e:f}}</style><p class=\"c d\">", "nesting"),
            ("<style>@import \"x.css\";</style>", "@import"),
            ("<style>@layer x{.c{a:b}}</style><p class=\"c\">", "@layer"),
            ("<style>@font-face{font-family:x}</style>", "@font-face"),
            ("<style>.c{a:b}</style><p class=\"other\">", "class in the CSS but not in any class attribute"),
            ("<style>.c.open{a:b}</style><p class=\"c\">", "class meant to be toggled by JS"),
            ("<style>.c{a:b}", "<style> not closed"),
            ("<style>.c{a:b}</style><template><style>.d{}</style></template><p class=\"c\">", "<style> inside an ordinary <template>"),
            ("<style>.c\\:x{a:b}</style>", "escape"),
            ("<style media=\"print\">.c{a:b}</style><p class=\"c\">", "<style> attribute"),
            ("<style>.c{a:b}}</style><p class=\"c\">", "extra }"),
        ] {
            assert!(scope(bad).is_err(), "{why}: {bad}");
        }
    }

    #[test]
    fn conditional_group_rules_rename_the_classes_inside() {
        let c = local_class_name("components/Counter.html", "c");
        let s = scope(
            "<style>.c{container-type:inline-size}\n@container (min-width: 30em){.c b{a:b}}\n@container card (width > 30em){.c{a:b}}\n@supports (display: grid) and (not (display: inline-grid)){.c{display:grid}}\n@starting-style{.c{opacity:0}}\n@media (min-width: 1px){@supports (a: b){.c{a:b}}}</style><p class=\"c\">",
        )
        .unwrap();
        for want in [
            format!("@container (min-width: 30em){{.{c} b{{a:b}}"),
            format!("@container card (width > 30em){{.{c}{{a:b}}"),
            format!(
                "@supports (display: grid) and (not (display: inline-grid)){{.{c}{{display:grid}}"
            ),
            format!("@starting-style{{.{c}{{opacity:0}}"),
            format!("@media (min-width: 1px){{@supports (a: b){{.{c}{{a:b}}"),
        ] {
            assert!(s.css.contains(&want), "{want}: {}", s.css);
        }
        for (bad, why) in [
            (
                "<style>@container (min-width: 1px){b{a:b}}</style>",
                "a rule inside still starts from a local class",
            ),
            (
                "<style>@supports selector(.c:has(b)){.c{a:b}}</style><p class=\"c\">",
                "a class inside selector() is not renamed",
            ),
            (
                "<style>@supports (background: url(x.png)){.c{a:b}}</style><p class=\"c\">",
                "url in a condition",
            ),
            (
                "<style>@container {.c{a:b}}</style><p class=\"c\">",
                "@container without a condition",
            ),
            (
                "<style>@container (min-width: 1px;{.c{a:b}}</style><p class=\"c\">",
                "condition not closed",
            ),
            (
                "<style>@starting-style (x){.c{a:b}}</style><p class=\"c\">",
                "@starting-style takes no condition",
            ),
            (
                "<style>.c{a:b; @starting-style{opacity:0}}</style><p class=\"c\">",
                "@starting-style inside a rule is nesting",
            ),
            (
                "<style>@supports (a: b){.c{a:b}</style><p class=\"c\">",
                "not closed",
            ),
            (
                "<style>@scope (.c){b{a:b}}</style><p class=\"c\">",
                "@scope",
            ),
            (
                "<style>@property --x{syntax:\"*\";inherits:false}</style>",
                "@property belongs in global.css",
            ),
        ] {
            assert!(scope(bad).is_err(), "{why}: {bad}");
        }
    }

    /// `:is()` and `:where()` (2026-12-08). On a part of the file they only narrow, as `:not()` does. Alone as the first part,
    /// with `html`, `body` or `:root`, they are a condition on the page, and the part after them is the rule's first part.
    #[test]
    fn is_and_where_narrow_or_name_the_page() {
        let name = |c: &str| local_class_name("components/Counter.html", c);
        let (c, d) = (name("c"), name("d"));
        let s = scope(
            "<style>.c:is(.d, [data-open]){a:b}\n.c:where(:hover, :focus-visible){a:b}\n.c :is(h2, h3){a:b}\n:where(html.dark, body.dark) .c{a:b}\n:is(:root[data-theme=\"dark\"]) > .c b{a:b}\n:where(html.dark) .c:is(.d) b, .c{a:b}\nhtml.dark .c{a:b}\nbody[data-wide=\"a b\"] > .c b{a:b}\n:root .c{a:b}\nHTML.dark > .c{a:b}\n:where(:ROOT, Body.dark) .c{a:b}</style><p class=\"c d\">",
        )
        .unwrap();
        for want in [
            format!(".{c}:is(.{d}, [data-open]){{"),
            format!(".{c}:where(:hover, :focus-visible){{"),
            format!(".{c} :is(h2, h3){{"),
            // The page's classes keep their names
            format!(":where(html.dark, body.dark) .{c}{{"),
            format!(":is(:root[data-theme=\"dark\"]) > .{c} b{{"),
            format!(":where(html.dark) .{c}:is(.{d}) b, .{c}{{"),
            // The same condition written without :where()
            format!("html.dark .{c}{{"),
            format!("body[data-wide=\"a b\"] > .{c} b{{"),
            format!(":root .{c}{{"),
            // Any letter case: the class is the page's here too
            format!("HTML.dark > .{c}{{"),
            format!(":where(:root, Body.dark) .{c}{{"),
        ] {
            assert!(s.css.contains(&want), "{want}: {}", s.css);
        }
        // A class named only in a condition on the page is not a local class of the file
        assert!(scope("<style>:where(html.dark) .c{a:b}</style><p class=\"c\">").is_ok());
        for (bad, why) in [
            (
                "<style>:is(.c, .d){a:b}</style><p class=\"c d\">",
                "classes inside :is() are not the local class of the first compound",
            ),
            (
                "<style>:is(.c, p) b{a:b}</style><p class=\"c\">",
                "p matches an element of any file",
            ),
            (
                "<style>:where(html.dark){a:b}</style>",
                "a condition on the page with nothing after it",
            ),
            (
                "<style>:where(html.dark) p{a:b}</style>",
                "the part after the condition has no local class",
            ),
            (
                "<style>:where(html.dark) p .c{a:b}</style><p class=\"c\">",
                "a class further in does not make up for it",
            ),
            (
                "<style>:where(html.dark, .c) .c{a:b}</style><p class=\"c\">",
                "an alternative that is not html, body or :root",
            ),
            (
                "<style>:where(html.dark, main) .c{a:b}</style><p class=\"c\">",
                "an element that is not html or body",
            ),
            (
                "<style>:where(htmlx) .c{a:b}</style><p class=\"c\">",
                "a name that only starts with html",
            ),
            (
                "<style>:where(html:hover) .c{a:b}</style><p class=\"c\">",
                "a pseudo-class in a condition on the page",
            ),
            (
                "<style>:where(html main) .c{a:b}</style><p class=\"c\">",
                "a combinator in a condition on the page",
            ),
            (
                "<style>:where(html.dark) + .c{a:b}</style><p class=\"c\">",
                "a sibling of html",
            ),
            (
                "<style>:where(html.dark) :where(body.wide) .c{a:b}</style><p class=\"c\">",
                "two conditions in a row",
            ),
            (
                "<style>:where(html#x) .c{a:b}</style><p class=\"c\">",
                "ID in a condition on the page",
            ),
            (
                "<style>:where(html[data-x]body) .c{a:b}</style><p class=\"c\">",
                "two elements in one alternative",
            ),
            (
                "<style>html.dark p{a:b}</style>",
                "the part after the condition has no local class",
            ),
            (
                "<style>HTML.dark .c{a:b}\n.dark{a:b}</style><p class=\"c dark\">",
                "one name as a class of the page and of the file, with HTML in capitals",
            ),
            (
                "<style>html.dark body.wide .c{a:b}</style><p class=\"c\">",
                "two conditions in a row, written plainly",
            ),
            (
                "<style>:where(html.dark) body .c{a:b}</style><p class=\"c\">",
                "two conditions in a row, mixed",
            ),
            (
                "<style>html.dark + .c{a:b}</style><p class=\"c\">",
                "a sibling of html, written plainly",
            ),
            (
                "<style>html:hover .c{a:b}</style><p class=\"c\">",
                "a pseudo-class on html",
            ),
            (
                "<style>html.dark .c{a:b}\n.dark{a:b}</style><p class=\"c dark\">",
                "one name as a class of the page and of the file",
            ),
            (
                "<style>:where(html.c) .c{a:b}</style><p class=\"c\">",
                "one name as a class of the page and of the file, in one rule",
            ),
            (
                "<style>:where(html:root) .c{a:b}</style><p class=\"c\">",
                ":root after html",
            ),
            (
                "<style>:where(html[class~=\"dark\"]) .c{a:b}</style><p class=\"c\">",
                "attribute selector on class",
            ),
            (
                "<style>.c:is(.d b){a:b}</style><p class=\"c d\">",
                "combinator inside :is()",
            ),
            (
                "<style>.c:is(:where(.d)){a:b}</style><p class=\"c d\">",
                ":where() inside :is()",
            ),
            (
                "<style>.c:not(:is(.d)){a:b}</style><p class=\"c d\">",
                ":is() inside :not()",
            ),
            (
                "<style>.c:is(.e){a:b}</style><p class=\"c\">",
                "a class inside :is() that no class attribute has",
            ),
            ("<style>.c:is(){a:b}</style><p class=\"c\">", "empty :is()"),
            (
                "<style>.c:is(#x){a:b}</style><p class=\"c\">",
                "ID inside :is()",
            ),
            (
                "<style>.c:is(::before){a:b}</style><p class=\"c\">",
                "a pseudo-element inside :is()",
            ),
            (
                "<style>.c:where(::before){a:b}</style><p class=\"c\">",
                "a pseudo-element inside :where()",
            ),
            (
                "<style>.c:is(.d::after){a:b}</style><p class=\"c d\">",
                "a pseudo-element after a class inside :is()",
            ),
            (
                "<style>.c:where(::part(label)){a:b}</style><p class=\"c\">",
                "::part() inside :where()",
            ),
        ] {
            assert!(scope(bad).is_err(), "{why}: {bad}");
        }
    }

    /// A template that is a whole document can have the class on its own `<html>` or `<body>`. A selector that starts there
    /// is read as before `:is()` and `:where()` came: a local class on the first part, renamed in the HTML and in every rule.
    #[test]
    fn a_class_on_the_files_own_html_or_body_stays_local() {
        let name = |c: &str| local_class_name("components/Counter.html", c);
        let (shell, card, page) = (name("shell"), name("card"), name("page"));
        let s = scope(
            "<style>html.shell .card{a:b}\n.shell{a:b}\nhtml.shell p{a:b}\nhtml.shell:hover b{a:b}\nbody.page > .card{a:b}\n:where(html.shell, body.page) .card{a:b}\nhtml.dark .card{a:b}</style><html class=\"shell\"><head></head><body class=\"page\"><p class=\"card\">",
        )
        .unwrap();
        for want in [
            format!("html.{shell} .{card}{{"),
            format!(".{shell}{{"),
            // As before: the first part has a local class, so what follows needs none, and a pseudo-class is read
            format!("html.{shell} p{{"),
            format!("html.{shell}:hover b{{"),
            format!("body.{page} > .{card}{{"),
            format!(":where(html.{shell}, body.{page}) .{card}{{"),
            // A class the file does not put there is still the page's (a theme a script sets)
            format!("html.dark .{card}{{"),
        ] {
            assert!(s.css.contains(&want), "{want}: {}", s.css);
        }
        assert!(
            s.html.contains(&format!("<html class=\"{shell}\">"))
                && s.html.contains(&format!("<body class=\"{page}\">")),
            "{}",
            s.html
        );
        // On another element the class does not make the selector the file's own root
        assert!(scope("<style>html.shell .card{a:b}\n.shell{a:b}</style><div class=\"shell\"><p class=\"card\">").is_err());
    }

    #[test]
    fn not_and_has_narrow_and_rename() {
        let name = |c: &str| local_class_name("components/Counter.html", c);
        let (c, d) = (name("c"), name("d"));
        let s = scope(
            "<style>.c:not([data-open]){a:b}\n.c:not(.d, :hover){a:b}\n.c:has(> img, .d b){a:b}\n.c li:not(:first-child){a:b}\n.c:has([data-x=\")\"]) b{a:b}\n.c:user-invalid, .c:popover-open, .c:state(open), .c:dir(rtl), .c:lang(en, fr){a:b}\n.c::part(label):hover, .c::file-selector-button{a:b}</style><p class=\"c d\">",
        )
        .unwrap();
        for want in [
            format!(".{c}:not([data-open]){{"),
            format!(".{c}:not(.{d}, :hover){{"),
            format!(".{c}:has(> img, .{d} b){{"),
            format!(".{c} li:not(:first-child){{"),
            format!(".{c}:has([data-x=\")\"]) b{{"),
            format!(".{c}:user-invalid, .{c}:popover-open, .{c}:state(open), .{c}:dir(rtl), .{c}:lang(en, fr){{"),
            format!(".{c}::part(label):hover, .{c}::file-selector-button{{"),
        ] {
            assert!(s.css.contains(&want), "{want}: {}", s.css);
        }
        for (bad, why) in [
            (
                "<style>:not(.c){a:b}</style><p class=\"c\">",
                "a class inside :not() is not the local class of the first compound",
            ),
            (
                "<style>:has(.c){a:b}</style><p class=\"c\">",
                "a class inside :has() is not the local class of the first compound",
            ),
            (
                "<style>p:not(.c) b{a:b}</style><p class=\"c\">",
                "the first compound has no local class of its own",
            ),
            (
                "<style>.c:not(.d b){a:b}</style><p class=\"c d\">",
                "combinator inside :not()",
            ),
            (
                "<style>.c:not(:not(.d)){a:b}</style><p class=\"c d\">",
                ":not() inside :not()",
            ),
            (
                "<style>.c:has(:not(.d)){a:b}</style><p class=\"c d\">",
                ":not() inside :has()",
            ),
            (
                "<style>.c:not(#x){a:b}</style><p class=\"c\">",
                "ID inside :not()",
            ),
            (
                "<style>.c:not([class~=\"d\"]){a:b}</style><p class=\"c\">",
                "attribute selector on class inside :not()",
            ),
            (
                "<style>.c:not(.e){a:b}</style><p class=\"c\">",
                "a class inside :not() that no class attribute has",
            ),
            (
                "<style>.c:not(){a:b}</style><p class=\"c\">",
                "empty :not()",
            ),
            (
                "<style>.c:not(.d{a:b}</style><p class=\"c d\">",
                ":not( not closed",
            ),
            (
                "<style>.c:state(a.b){a:b}</style><p class=\"c\">",
                "a selector inside :state()",
            ),
            (
                "<style>.c::part(.d){a:b}</style><p class=\"c d\">",
                "a selector inside ::part()",
            ),
            (
                "<style>.c:no-such{a:b}</style><p class=\"c\">",
                "a pseudo-class that does not exist",
            ),
        ] {
            assert!(scope(bad).is_err(), "{why}: {bad}");
        }
    }

    #[test]
    fn reads_what_it_promises() {
        let s = scope(
            "<style>/* comment */\n.c::before{content:\"} { !important url(\"}\n.c[data-open], .c[aria-expanded=\"true\"] > span:first-child{a:b}\n.c li:nth-child(2n+1):hover{a:b}\n@media (min-width: 40em){.c{a:b}}\n@keyframes spin{from{transform:rotate(0)}to{transform:rotate(1turn)}}\n.c *{a:b}\n</style><ul class=\"c\"></ul>",
        )
        .unwrap();
        assert!(s.keyframes.contains("spin"));
        let c = local_class_name("components/Counter.html", "c");
        assert!(
            s.css.contains(&format!(
                ".{c}[data-open], .{c}[aria-expanded=\"true\"] > span:first-child"
            )),
            "{}",
            s.css
        );
        assert!(s.css.contains("@media (min-width: 40em){"), "{}", s.css);
        assert!(
            s.css.contains("content:\"} { !important url(\""),
            "strings are neither rewritten nor checked: {}",
            s.css
        );
    }

    #[test]
    fn review_cases_2026_11_18() {
        let c = local_class_name("components/Counter.html", "card");
        // Comments in selectors and , inside attribute values can be read
        let s = scope("<style>.card /* heading */ h2{a:b}\n.card,\n/* note */\n.card p{a:b}\n.card[data-sep=\",\"]{a:b}</style><div class=\"card\">").unwrap();
        assert!(s.css.contains(&format!(".{c} h2{{")), "{}", s.css);
        assert!(s.css.contains(&format!(".{c}, .{c} p{{")), "{}", s.css);
        assert!(
            s.css.contains(&format!(".{c}[data-sep=\",\"]{{")),
            "{}",
            s.css
        );
        // !important does not slip through with whitespace between ! and important (newlines, tabs, two or more)
        for bad in [
            "!\nimportant",
            "!\timportant",
            "!  important",
            "! IMPORTANT",
        ] {
            assert!(
                scope(&format!(
                    "<style>.card{{color:red {bad}}}</style><p class=\"card\">"
                ))
                .is_err(),
                "{bad:?}"
            );
        }
        assert!(
            scope("<style>@media (URL(x)){.card{a:b}}</style><p class=\"card\">").is_err(),
            "URL( in @media, uppercase too"
        );
        // <style> attributes are rejected regardless of the kind of whitespace. <style > with no attributes is allowed
        assert!(scope("<style\nmedia=\"print\">.card{a:b}</style><p class=\"card\">").is_err());
        assert!(scope("<style\tid=\"x\">.card{a:b}</style><p class=\"card\">").is_err());
        assert!(scope("<style >.card{a:b}</style><p class=\"card\">").is_ok());
        // </styles> is not an end tag (reads up to the </style> after it)
        assert!(scope("<style>.card{content:\"</styles>\"}</style><p class=\"card\">").is_ok());
        // Unquoted class attributes are rejected (they cannot be rewritten, so styles would stop applying)
        assert!(
            scope("<style>.card{a:b}</style><div class=\"card\"><p class=card></p></div>").is_err()
        );
    }

    #[test]
    fn comments_do_not_change_what_a_selector_matches() {
        let c = local_class_name("components/Counter.html", "card");
        // A comment is not whitespace: .card/**/:hover is the card's own hover (not a descendant)
        let s = scope("<style>.card/**/:hover{a:b}\n.card /**/ h2{a:b}\n.card/* x */ > p{a:b}</style><div class=\"card\">").unwrap();
        assert!(s.css.contains(&format!(".{c}:hover{{")), "{}", s.css);
        assert!(s.css.contains(&format!(".{c} h2{{")), "{}", s.css);
        assert!(s.css.contains(&format!(".{c} > p{{")), "{}", s.css);
        // Joining names with a comment changes the meaning, so it is rejected (.card/**/h2 is not .cardh2)
        assert!(scope("<style>.card/**/h2{a:b}</style><div class=\"card\">").is_err());
    }

    #[test]
    fn dsd_is_read_from_the_attribute() {
        // Declarative Shadow DOM only when the shadowrootmode attribute is open or closed
        let note = scope("<style>.row{a:b}</style><template data-note=\"shadowrootmode\"><li class=\"row\"></li></template>").unwrap();
        assert!(
            note.html
                .contains(&local_class_name("components/Counter.html", "row")),
            "classes inside an ordinary <template> are renamed: {}",
            note.html
        );
        assert!(
            scope("<template data-note=\"shadowrootmode\"><style>.x{}</style></template>").is_err(),
            "<style> inside an ordinary <template> is rejected"
        );
        assert!(
            scope("<template shadowrootmode=\"bogus\"><style>.x{}</style></template>").is_err(),
            "a value other than open or closed means an ordinary <template>"
        );
        for dsd in [
            "<template shadowrootmode=\"open\">",
            "<template shadowrootmode='closed'>",
            "<template SHADOWROOTMODE=OPEN>",
            "<template data-a=\"1\" shadowrootmode=\"open\">",
        ] {
            let s = scope(&format!(
                "<x-c>{dsd}<style>:host{{}}</style><b class=\"in\"></b></template></x-c>"
            ))
            .unwrap();
            assert_eq!(s.inline_styles, vec![":host{}".to_string()], "{dsd}");
            assert!(s.html.contains("class=\"in\""), "{dsd}");
        }
    }

    #[test]
    fn unbalanced_parens_and_brackets_are_refused() {
        // An unclosed ( or [ makes the browser read on until it closes, which can swallow rules from later files in the combined CSS
        for bad in [
            "<style>.card{color:rgb(0,0,0;}</style><p class=\"card\">",
            "<style>.card{width:calc((1px + 2px);}</style><p class=\"card\">",
            "<style>.card{grid-template-areas:[a;}</style><p class=\"card\">",
            "<style>.card{width:calc(1px));}</style><p class=\"card\">",
            "<style>@media (min-width: 40em{.card{a:b}}</style><p class=\"card\">",
        ] {
            assert!(scope(bad).is_err(), "{bad}");
        }
        assert!(
            scope("<style>.card{color:rgb(0,0,0);content:\"(\"}</style><p class=\"card\">").is_ok(),
            "( inside a string is not counted"
        );
        let files = vec![(
            String::from("pages/A.html"),
            scope_file("pages/A.html", "<style>.x{a:b}</style><p class=\"x\">").unwrap(),
        )];
        for bad in ["body{color:rgb(0,0,0;}", "a{b:[c}", "a{b:c)}"] {
            assert!(
                site_css(&files, Some(bad), "").is_err(),
                "global.css: {bad}"
            );
        }
        assert!(site_css(&files, Some("a::before{content:\"(\"}"), "").is_ok());
    }

    #[test]
    fn bracket_check_reads_escapes_and_reports_the_file_line() {
        let files = vec![(
            String::from("pages/A.html"),
            scope_file("pages/A.html", "<style>.x{a:b}</style><p class=\"x\">").unwrap(),
        )];
        // The character after \ is neither a bracket nor a quote (only global.css can use \)
        assert!(site_css(&files, Some(r#"a::before{content:"\"("}"#), "").is_ok());
        assert!(site_css(&files, Some(r".w-\[1px\]{width:1px} .a\({b:c}"), "").is_ok());
        assert!(site_css(&files, Some(r#"a{b:rgb(0,0,0;}"#), "").is_err());
        // The line is the file line of the unclosed ( (not a line inside the declaration block or the line where the block ends)
        let e = scope_file(
            "pages/A.html",
            "<p class=\"c\"></p>\n<style>\n.c{\n  a:b;\n  color:rgb(0,0,0;\n}\n</style>",
        )
        .unwrap_err();
        assert_eq!(e.line, 5, "{e:?}");
        assert!(!e.msg.contains("line "), "only one line number: {e:?}");
        let e = scope_file(
            "pages/A.html",
            "<p class=\"c\"></p>\n<style>\n@media (min-width:\n  40em{.c{a:b}}\n</style>",
        )
        .unwrap_err();
        assert_eq!(e.line, 3, "{e:?}");
    }

    #[test]
    fn style_text_inside_attribute_values_is_not_css() {
        // <style> inside an attribute value is text to an HTML parser. It is not extracted as CSS
        let s = scope("<style>.card{a:b}</style><p class=\"card\" title=\"example <style>.card{color:red}</style>\">x</p>").unwrap();
        assert!(
            s.html
                .contains("title=\"example <style>.card{color:red}</style>\""),
            "{}",
            s.html
        );
        assert!(!s.css.contains("color:red"), "{}", s.css);
        // <template shadowrootmode> inside an attribute value is not a tag either
        let t = scope("<style>.row{a:b}</style><p title='<template shadowrootmode=\"open\">'></p><li class=\"row\"></li>").unwrap();
        assert!(
            t.html
                .contains(&local_class_name("components/Counter.html", "row")),
            "{}",
            t.html
        );
    }

    #[test]
    fn global_css_is_checked() {
        let f = |rel: &str, src: &str| (rel.to_string(), scope_file(rel, src).unwrap());
        let files = vec![f("pages/A.html", "<style>.x{a:b}</style><p class=\"x\">")];
        assert!(site_css(&files, Some("body{margin:0}\n@supports (display:grid){.g{display:grid}}\n@font-face{font-family:x;src:local(x)}"), "").is_ok());
        for (bad, why) in [
            (
                "body{margin:0}}\na{color:red}",
                "extra } (@layer global closes early and the rest ends up outside the layer)",
            ),
            ("body{margin:0", "{ not closed"),
            ("body{margin:0} /* forgot to close", "comment not closed"),
            ("a::before{content:\"x}", "string not closed"),
            ("@import \"x.css\";", "@import"),
            ("@charset \"utf-8\";", "@charset"),
            ("@namespace svg url(x);", "@namespace"),
            ("@font-face{font-family:x;src:url(x.woff2)}", "url("),
            ("body{background:URL(x.png)}", "URL("),
        ] {
            assert!(site_css(&files, Some(bad), "").is_err(), "{why}: {bad}");
        }
    }

    #[test]
    fn font_face_urls_only() {
        // Only quoted url() inside @font-face. The build rewrites it to a static/ path (2026-11-18)
        let css = "@font-face { font-family: \"Serif\"; src: url(\"fonts/a.woff2\") format(\"woff2\"), url( 'fonts/b.woff' ); unicode-range: U+3000-30FF; }\nbody { font-family: Serif; }";
        let resolve = |p: &str| match p {
            "fonts/a.woff2" => Some("/static/fonts/a.0123456789abcdef.woff2".to_string()),
            "fonts/b.woff" => Some("/static/fonts/b.0123456789abcdef.woff".to_string()),
            _ => None,
        };
        let resolve = |p: &str, font: bool| {
            if font {
                resolve(p)
            } else {
                (p == "img/a.png").then(|| "/static/img/a.0123456789abcdef.png".to_string())
            }
        };
        let out = rewrite_static_urls(css, "static", &resolve).unwrap();
        assert!(
            out.contains("url(\"/static/fonts/a.0123456789abcdef.woff2\") format(\"woff2\")")
                && out.contains("url(\"/static/fonts/b.0123456789abcdef.woff\");"),
            "{out}"
        );
        assert!(check_global(&out, "").is_ok());
        // The form before rewriting (a relative path) is stopped by check_global (it is not shipped without going through the build)
        assert!(check_global(css, "").is_err());
        // An image: anywhere but in a top-level @font-face (2026-12-07)
        let image = "body { background: url(\"img/a.png\") repeat; }\n@media print { .x { mask-image: url('img/a.png'); } }";
        let out = rewrite_static_urls(image, "static", &resolve).unwrap();
        assert_eq!(
            out.matches("url(\"/static/img/a.0123456789abcdef.png\")")
                .count(),
            2,
            "{out}"
        );
        assert!(check_global(&out, "").is_ok() && check_global(image, "").is_err());
        assert_eq!(
            static_urls(image)
                .unwrap()
                .iter()
                .map(|u| u.font)
                .collect::<Vec<_>>(),
            [false, false]
        );
        // A font outside @font-face, an image inside it, nested @font-face, unquoted, missing file, not closed, another site
        for bad in [
            "body { background: url(\"fonts/a.woff2\"); }",
            "@font-face { src: url(\"img/a.png\"); }",
            "body { background: url(\"img/none.png\"); }",
            "body { background: url(\"https://evil.example/a.png\"); }",
            "body { background: url(\"data:image/png;base64,AAAA\"); }",
            "body { background: url(img/a.png); }",
            "@media screen { @font-face { src: url(\"fonts/a.woff2\"); } }",
            "@font-face { src: url(fonts/a.woff2); }",
            "@font-face { src: url(\"fonts/none.woff2\"); }",
            "@font-face { src: url(\"fonts/a.woff2\"; }",
            "@font-face { src: URL(\"https://evil.example/a.woff2\"); }",
        ] {
            assert!(
                rewrite_static_urls(bad, "static", &resolve).is_err(),
                "{bad}"
            );
        }
        // Two @font-face in a row are read correctly (the previous } does not leak into the next prelude)
        let two = "@font-face { src: url(\"fonts/a.woff2\"); }\n@font-face { src: url(\"fonts/b.woff\"); }";
        assert_eq!(
            static_urls(two)
                .unwrap()
                .iter()
                .map(|u| u.font)
                .collect::<Vec<_>>(),
            [true, true]
        );
        // url( inside strings and comments is not read
        assert!(
            static_urls("/* url(x) */ a::after { content: \"url(x)\"; }")
                .unwrap()
                .is_empty()
        );
        // In a file's CSS: an image by its path relative to static/, left as written for the build to rewrite
        let s = scope("<style>.c{background:url(\"img/a.png\") repeat; mask-image: URL( 'img/b.svg' )}</style><p class=\"c\">").unwrap();
        assert!(
            s.css.contains("url(\"img/a.png\") repeat") && s.css.contains("URL( 'img/b.svg' )"),
            "{}",
            s.css
        );
        let out = rewrite_static_urls(&s.css, "static", &|p, font| {
            (!font && p.starts_with("img/")).then(|| format!("/static/{p}"))
        })
        .unwrap();
        assert!(
            out.contains("url(\"/static/img/a.png\") repeat")
                && out.contains("url(\"/static/img/b.svg\")"),
            "{out}"
        );
    }

    #[test]
    fn blanking_keeps_offsets_across_escaped_line_endings() {
        for newline in ["\n", "\r\n"] {
            let css = format!("\"a\\{newline}b\\\"c\" @import");
            let plain = blank_strings_and_comments(&css);
            assert_eq!(plain.find('\n'), css.find('\n'));
            assert_eq!(plain.find("@import"), css.find("@import"));
            assert!(plain.trim_start().starts_with("@import"));
            assert!(check_of_folder(&format!("\"a{newline}b\""), "test.css").is_err());
        }
    }

    #[test]
    fn escaped_quotes_keep_the_string_boundary() {
        let value = r#"content: "a\"b, { text }"; color: red"#;
        assert_eq!(
            strip_strings_and_comments(value),
            r#"content: ""; color: red"#
        );
        assert_eq!(remove_comments(value).unwrap(), value);
        assert_eq!(split_top_level_commas(value), [value]);
        scope(r#"<style>.c{content:"a\"b"; color:red}</style><p class="c">"#).unwrap();
        assert!(
            scope(r#"<style>.c{content:"a\"b"; color:red !important}</style><p class="c">"#)
                .unwrap_err()
                .msg
                .contains("!important")
        );
    }

    #[test]
    fn split_font_faces_only_top_level() {
        let css = "/* c { } */\n@font-face { font-family: A; src: url(\"/static/a.woff2\"); }\nbody { content: \"}\"; }\n@media print { body { color: red; } }\n@font-face{font-family:B}";
        let (fonts, rest) = split_font_faces(css);
        assert_eq!(fonts.matches("@font-face").count(), 2, "{fonts}");
        assert!(
            !rest.contains("@font-face")
                && rest.contains("body { content: \"}\"; }")
                && rest.contains("@media print"),
            "{rest}"
        );
    }

    #[test]
    fn highlight_pseudo_element() {
        // Component CSS can use ::highlight(name) too. The name is not renamed (to match the CSS.highlights name. 2026-11-18)
        let s = scope_file("pages/A.html", "<p class=\"body\">x</p><style>.body::highlight(hl-yellow) { background: #ff0; } .body ::highlight( hl_2 ) { color: red; }</style>").unwrap();
        let body = local_class_name("pages/A.html", "body");
        assert!(
            s.css.contains(&format!(".{body}::highlight(hl-yellow)")),
            "{}",
            s.css
        );
        assert!(
            s.css.contains(&format!(".{body} ::highlight(hl_2)")),
            "{}",
            s.css
        );
        assert!(
            !s.css.contains("::highlight(hl-yellow_"),
            "the name is not renamed: {}",
            s.css
        );
        // Only one name inside the parentheses
        for bad in [
            "::highlight",
            "::highlight()",
            "::highlight(a, b)",
            "::highlight(.a)",
            "::highlight(1a)",
            "::highlight(a b)",
            "::highlight(\"a\")",
            "::highlight(a",
        ] {
            let src = format!("<p class=\"body\">x</p><style>.body{bad} {{ color: red; }}</style>");
            assert!(scope_file("pages/A.html", &src).is_err(), "{bad}");
        }
        // global.css could already use it (its selectors are not parsed)
        assert!(check_global("::highlight(hl-yellow) { background: #ff0; }", "").is_ok());
    }

    #[test]
    fn site_css_layers_and_conflicts() {
        let f = |rel: &str, src: &str| (rel.to_string(), scope_file(rel, src).unwrap());
        let files = vec![
            f(
                "pages/List.html",
                "<style>.grid{a:b}</style><div class=\"grid\">",
            ),
            f(
                "components/Layout.html",
                "<style>.frame{a:b}</style><div class=\"frame\">",
            ),
            f(
                "components/Toc.html",
                "<style>.toc{a:b}</style><nav class=\"toc\">",
            ),
        ];
        let css = site_css(&files, Some("body{margin:0}\n.btn{a:b}\n@media (prefers-reduced-motion: reduce){*{animation:none !important}}"), "").unwrap();
        let at = |s: &str| css.find(s).unwrap_or_else(|| panic!("{s} missing: {css}"));
        assert!(css.starts_with("@layer global, layout, components, pages;"));
        assert!(
            at("@layer global {") < at("@layer layout {")
                && at("@layer layout {") < at("@layer components {")
                && at("@layer components {") < at("@layer pages {")
        );
        assert!(
            at("frame_") > at("@layer layout {")
                && at("toc_") > at("@layer components {")
                && at("grid_") > at("@layer pages {")
        );
        // A local class and a global.css class with the same name
        let clash = vec![f(
            "components/Buy.html",
            "<style>.btn{a:b}</style><button class=\"btn\">",
        )];
        assert!(site_css(&clash, Some(".btn{a:b}"), "")
            .unwrap_err()
            .contains(".btn"));
        // Overlapping @keyframes names
        let k = |rel: &str| {
            f(
                rel,
                "<style>@keyframes spin{from{a:b}}.x{animation:spin 1s}</style><p class=\"x\">",
            )
        };
        assert!(
            site_css(&[k("components/A.html"), k("components/B.html")], None, "")
                .unwrap_err()
                .contains("spin")
        );
        assert!(site_css(
            &[k("components/A.html")],
            Some("@keyframes spin{from{a:b}}"),
            ""
        )
        .unwrap_err()
        .contains("spin"));
        // The layer comes from the folder: directly in components/, a name that starts with layout (in any case) is layout
        assert_eq!(layer_of("components/LayoutWide.html"), "layout");
        assert_eq!(layer_of("components/layout.html"), "layout");
        assert_eq!(layer_of("components/layout_wide.html"), "layout");
        assert_eq!(layer_of("components/Badge.html"), "components");
        assert_eq!(layer_of("components/shop/cart.html"), "components");
        // A part in a component's folder is that component's, whatever its name: only files directly in components/ are layout
        assert_eq!(layer_of("components/card/layout_row.html"), "components");
        assert_eq!(layer_of("components/layout/row.html"), "components");
        assert_eq!(layer_of("pages/product.html"), "pages");
        // A page called layout is still a page (only components/ has the layout layer)
        assert_eq!(layer_of("pages/layout.html"), "pages");
    }

    /// Sibling combinators (~, +): rejected in a component <style> (scoped), but allowed in global.css (2026-11-21. Requested by learn-workers-rs;
    /// checked with the JS-free menu `.nav-toggle:checked ~ .renderer .sidebar`). global.css selectors are output as is (names are not renamed).
    /// A class defined in a component <style> gets renamed, so targeting it by the same name from global.css stops the build as a name collision
    /// (rather than silently not matching). To target something, use a class defined in global.css or an element name
    #[test]
    fn sibling_combinator_in_global_css() {
        let f = |rel: &str, src: &str| (rel.to_string(), scope_file(rel, src).unwrap());
        let menu = ".nav-toggle:checked ~ .renderer .sidebar{display:block}\n.nav-toggle + label{cursor:pointer}";
        assert!(check_global(menu, "").is_ok());
        // If it does not overlap a component class (frame), it is output as is
        let files = vec![f(
            "components/Layout.html",
            "<style>.frame{a:b}</style><div class=\"frame\">",
        )];
        let css = site_css(&files, Some(menu), "").unwrap();
        assert!(
            css.contains(".nav-toggle:checked ~ .renderer .sidebar{display:block}"),
            "{css}"
        );
        assert!(css.contains(".nav-toggle + label{cursor:pointer}"), "{css}");
        // If a component <style> defines sidebar, it collides with .sidebar in global.css and the build stops
        let clash = vec![f(
            "components/Layout.html",
            "<style>.sidebar{a:b}</style><aside class=\"sidebar\">",
        )];
        assert!(site_css(&clash, Some(menu), "")
            .unwrap_err()
            .contains(".sidebar"));
        // In a component <style>, the element after the sibling combinator has a local class of the file
        let c = |name: &str| local_class_name("components/Menu.html", name);
        let ok = scope_file(
            "components/Menu.html",
            "<style>.a ~ .b{a:b}\n.a+.a{a:b}\n.a:checked + .b span{a:b}\n.a > li.b ~ p.b:hover{a:b}\n.a:has(+ p, ~ .b){a:b}</style><p class=\"a b\">",
        )
        .unwrap();
        for want in [
            format!(".{} ~ .{}{{", c("a"), c("b")),
            format!(".{0} + .{0}{{", c("a")),
            format!(".{}:checked + .{} span{{", c("a"), c("b")),
            format!(".{0} > li.{1} ~ p.{1}:hover{{", c("a"), c("b")),
            format!(".{}:has(+ p, ~ .{}){{", c("a"), c("b")),
        ] {
            assert!(ok.css.contains(&want), "{want}: {}", ok.css);
        }
        assert!(scope_file(
            "components/Menu.html",
            "<style>.a ~ p{a:b}</style><p class=\"a\">"
        )
        .is_err());
    }

    #[test]
    fn minify_strips_comments_and_preserves_css_semantics() {
        // Comments stripped without merging adjacent identifiers
        assert_eq!(
            minify("/* header */\nbody { /* inner */ margin: 0; }"),
            "body{margin:0}"
        );
        assert_eq!(
            minify("p { padding: 10px/*c*/20px; }"),
            "p{padding:10px 20px}"
        );
        assert_eq!(
            minify("p { border: 1px solid/*c*/#fff; }"),
            "p{border:1px solid#fff}"
        );
        assert_eq!(
            minify(".card/**/#featured { color: red; }"),
            ".card#featured{color:red}"
        );
        assert_eq!(
            minify(".card /**/ #featured { color: red; }"),
            ".card #featured{color:red}"
        );
        assert_eq!(
            minify(".card/**/ #featured { color: red; }"),
            ".card #featured{color:red}"
        );
        assert_eq!(
            minify(".card /**/#featured { color: red; }"),
            ".card #featured{color:red}"
        );
        assert_eq!(
            minify(":is(.a)/**/#featured { color: red; }"),
            ":is(.a)#featured{color:red}"
        );
        assert_eq!(
            minify(".card/**/:hover { color: red; }"),
            ".card:hover{color:red}"
        );
        assert_eq!(minify("a/*c*/.b { color: red; }"), "a.b{color:red}");
        assert_eq!(
            minify("@media screen and/*c*/(min-width: 720px) { body { margin: 0; } }"),
            "@media screen and (min-width:720px){body{margin:0}}"
        );

        // Quoted strings and escape sequences stay intact
        assert_eq!(
            minify(
                r#"a::before { content: "a  /* not a comment */  ; } \" "; font-family: 'IBM Plex Mono', monospace; }"#
            ),
            r#"a::before{content:"a  /* not a comment */  ; } \" ";font-family:'IBM Plex Mono',monospace}"#
        );
        assert_eq!(
            minify(r".w-\[1px\] { width: 1px; }"),
            r".w-\[1px\]{width:1px}"
        );

        // Whitespace collapsing, trimming around { } : ; , >, and trailing ; removal
        assert_eq!(
            minify("h1,  h2 > span {\n  color:  red;\n  margin:  0;;\n}"),
            "h1,h2>span{color:red;margin:0}"
        );
        // Descendant combinator before pseudo-class is preserved
        assert_eq!(
            minify(".hm-on-accent :focus-visible { outline-color: var(--on-accent); }"),
            ".hm-on-accent :focus-visible{outline-color:var(--on-accent)}"
        );

        // calc(), min(), max(), clamp() operator spacing preserved
        assert_eq!(
            minify(".x { width: calc(100% + 4px - 2rem); padding: max(var(--gutter), env(safe-area-inset-left, 0px)); font-size: clamp(32px, 4.6vw, 56px); height: min(100vh - 20px, 500px); }"),
            ".x{width:calc(100% + 4px - 2rem);padding:max(var(--gutter),env(safe-area-inset-left,0px));font-size:clamp(32px,4.6vw,56px);height:min(100vh - 20px,500px)}"
        );

        // Media query conditions keep required spacing
        assert_eq!(
            minify("@media (prefers-color-scheme: light) and (min-width: 720px) {\n  :root:not([data-theme=\"dark\"]) { color-scheme: light; }\n}"),
            "@media (prefers-color-scheme:light) and (min-width:720px){:root:not([data-theme=\"dark\"]){color-scheme:light}}"
        );

        // Custom property values (multi-token, whitespace-only toggle, and non-ASCII names) preserved
        assert_eq!(
            minify(":root { --empty: ; --last:  ; --shadow: 0 2px 8px rgba(0, 0, 0, 0.2); }"),
            ":root{--empty: ;--last: ;--shadow:0 2px 8px rgba(0,0,0,0.2)}"
        );
        assert_eq!(minify(":root { --only:  }"), ":root{--only: }");
        assert_eq!(minify(":root { --色: ; }"), ":root{--色: }");
        assert_eq!(minify(":root { --色:  }"), ":root{--色: }");
        assert_eq!(
            minify(":root { --a: 1; --色-bg: ; --accent: blue; }"),
            ":root{--a:1;--色-bg: ;--accent:blue}"
        );
    }

    #[test]
    fn site_css_minifies_and_omits_file_comments() {
        let f = |rel: &str, src: &str| (rel.to_string(), scope_file(rel, src).unwrap());
        let files = vec![
            f("components/Layout.html", "<style>/* layout comment */\n.frame { max-width: calc(100% - 2rem); }\n</style><div class=\"frame\">"),
            f("pages/Home.html", "<style>.hero > h1 {\n  color: var(--accent);\n}\n</style><div class=\"hero\"><h1>Hi</h1></div>"),
        ];
        let global = "/* global comment */\n@font-face {\n  font-family: \"Geist\";\n  src: url(\"/static/fonts/geist.0123456789abcdef.woff2\") format(\"woff2\");\n}\n.hm-on-accent :focus-visible {\n  outline-color: var(--on-accent);\n}\n";
        let css = site_css(&files, Some(global), "").unwrap();
        assert!(!css.contains("/*"), "no comments remain: {css}");
        assert!(
            !css.contains("components/Layout.html"),
            "no file header comments remain: {css}"
        );
        assert!(
            css.starts_with("@layer global, layout, components, pages;"),
            "{css}"
        );
        assert!(
            css.contains("url(\"/static/fonts/geist.0123456789abcdef.woff2\") format(\"woff2\")"),
            "{css}"
        );
        assert!(
            css.contains(".hm-on-accent :focus-visible{outline-color:var(--on-accent)}"),
            "{css}"
        );
        assert!(css.contains("max-width:calc(100% - 2rem)"), "{css}");
        assert!(css.contains(">h1{color:var(--accent)}"), "{css}");
    }

    #[test]
    fn split_site_css_separates_base_and_layer_ordered_scoped_entries() {
        let f = |rel: &str, src: &str| (rel.to_string(), scope_file(rel, src).unwrap());
        let files = vec![
            f(
                "pages/Z.html",
                "<style>.z{color:purple}</style><div class=\"z\"></div>",
            ),
            f(
                "components/Card.html",
                "<style>.card{padding:1rem}</style><div class=\"card\"></div>",
            ),
            f(
                "components/Layout.html",
                "<style>.frame{max-width:60rem}</style><div class=\"frame\"></div>",
            ),
            f(
                "pages/A.html",
                "<style>.a{color:red}</style><div class=\"a\"></div>",
            ),
        ];
        let global = "body { margin: 0; }";
        let split = split_site_css(&files, Some(global), "").unwrap();
        assert_eq!(
            split.base,
            "@layer global, layout, components, pages;\n@layer global {\nbody{margin:0}\n}\n"
        );
        let order: Vec<(&str, &str)> = split
            .scoped
            .iter()
            .map(|s| (s.layer, s.rel.as_str()))
            .collect();
        assert_eq!(
            order,
            vec![
                ("layout", "components/Layout.html"),
                ("components", "components/Card.html"),
                ("pages", "pages/A.html"),
                ("pages", "pages/Z.html"),
            ]
        );
        assert_eq!(
            split.scoped[0].classes,
            vec![local_class_name("components/Layout.html", "frame")]
        );
        assert!(split.scoped[0].css.starts_with("@layer layout {\n."));
        assert_eq!(
            split.scoped[1].classes,
            vec![local_class_name("components/Card.html", "card")]
        );
        assert!(split.scoped[1].css.starts_with("@layer components {\n."));
        assert_eq!(
            split.scoped[2].classes,
            vec![local_class_name("pages/A.html", "a")]
        );
        assert!(split.scoped[2].css.starts_with("@layer pages {\n."));

        // Editing a component style leaves base completely unchanged
        let mut edited = files.clone();
        edited[1] = f(
            "components/Card.html",
            "<style>.card{padding:2rem;border:1px solid}</style><div class=\"card\"></div>",
        );
        let split2 = split_site_css(&edited, Some(global), "").unwrap();
        assert_eq!(split2.base, split.base);
        assert_ne!(split2.scoped[1].css, split.scoped[1].css);
        assert_eq!(split2.scoped[0].css, split.scoped[0].css);
        assert_eq!(split2.scoped[2].css, split.scoped[2].css);

        // Collision checks still run in split_site_css
        let clash = vec![f(
            "components/Btn.html",
            "<style>.btn{color:red}</style><button class=\"btn\"></button>",
        )];
        assert!(split_site_css(&clash, Some(".btn{color:blue}"), "")
            .unwrap_err()
            .contains(".btn"));
    }

    #[test]
    fn split_site_css_keeps_keyframes_in_base_sheet() {
        let f = |rel: &str, src: &str| (rel.to_string(), scope_file(rel, src).unwrap());
        let files = vec![
            // Component with both a class rule and @keyframes (top-level + inside @media)
            f(
                "components/Spinner.html",
                "<style>@keyframes spin{from{transform:rotate(0)}to{transform:rotate(1turn)}} @media (prefers-reduced-motion: no-preference){@keyframes pulse{to{opacity:.5}} .spinner{animation:spin 1s}} .spinner::before{content:\"}\"}</style><div class=\"spinner\"></div>",
            ),
            // Keyframes-only component (no class rules) should live entirely in base and emit no scoped sheet
            f("components/Anim.html", "<style>@keyframes fade{from{opacity:0}to{opacity:1}}</style><p>hi</p>"),
        ];
        let split = split_site_css(&files, Some(".other{animation:spin 2s}"), "").unwrap();
        // All @keyframes are hoisted into base under @layer components so any page/file can use them
        assert!(
            split.base.contains("@keyframes spin{"),
            "base missing spin: {}",
            split.base
        );
        assert!(
            split
                .base
                .contains("@media (prefers-reduced-motion:no-preference){@keyframes pulse{"),
            "base missing media pulse: {}",
            split.base
        );
        assert!(
            split.base.contains("@keyframes fade{"),
            "base missing fade: {}",
            split.base
        );
        assert!(
            !split.base.contains("spinner_"),
            "scoped class rule must not move into base: {}",
            split.base
        );

        // Only Spinner.html produces a scoped stylesheet, and it contains no @keyframes
        assert_eq!(split.scoped.len(), 1, "{:?}", split.scoped);
        assert_eq!(split.scoped[0].rel, "components/Spinner.html");
        assert!(
            !split.scoped[0].css.contains("@keyframes"),
            "scoped sheet must not duplicate @keyframes: {}",
            split.scoped[0].css
        );
        assert!(
            split.scoped[0].css.contains("animation:spin 1s"),
            "scoped class rule kept: {}",
            split.scoped[0].css
        );
        assert!(
            split.scoped[0].css.contains("content:\"}\""),
            "brace inside string preserved: {}",
            split.scoped[0].css
        );
    }

    #[test]
    fn interleaved_light_styles_and_class_attrs_preserve_offsets_and_root_classes() {
        let src = concat!(
            "<html class=\"shell\">\n",
            "<style>\n.shell .a { color: red; }\n</style>\n",
            "<div class=\"a global\">one</div>\n",
            "<style>\n.b { font-weight: bold; }\n.b:hover { opacity: 0.8; }\n</style>\n",
            "<body class=\"doc\">\n",
            "<p class=\"  b   a  {dyn}\">two</p>\n",
            "<style>\nbody.doc .c { margin: 0; }\n</style>\n",
            "<span class=\"c\">three</span>\n",
            "</body></html>",
        );
        let rel = "components/Layout.html";
        let scoped = scope_file(rel, src).unwrap();
        let shell = local_class_name(rel, "shell");
        let doc = local_class_name(rel, "doc");
        let a = local_class_name(rel, "a");
        let b = local_class_name(rel, "b");
        let c = local_class_name(rel, "c");

        assert_eq!(
            scoped.classes,
            BTreeSet::from([
                "a".into(),
                "b".into(),
                "c".into(),
                "doc".into(),
                "shell".into()
            ])
        );
        assert!(
            scoped.html.contains(&format!("<html class=\"{shell}\">")),
            "{}",
            scoped.html
        );
        assert!(
            scoped
                .html
                .contains(&format!("<div class=\"{a} global\">one</div>")),
            "{}",
            scoped.html
        );
        assert!(
            scoped.html.contains(&format!("<body class=\"{doc}\">")),
            "{}",
            scoped.html
        );
        assert!(
            scoped
                .html
                .contains(&format!("<p class=\"  {b}   {a}  {{dyn}}\">two</p>")),
            "{}",
            scoped.html
        );
        assert!(
            scoped
                .html
                .contains(&format!("<span class=\"{c}\">three</span>")),
            "{}",
            scoped.html
        );
        assert!(!scoped.html.contains("<style>"), "{}", scoped.html);
        assert_eq!(
            scoped.html.matches('\n').count(),
            src.matches('\n').count(),
            "line count preserved"
        );
        assert!(
            scoped.css.contains(&format!(".{shell} .{a}")),
            "{}",
            scoped.css
        );
        assert!(
            scoped.css.contains(&format!(".{b}:hover")),
            "{}",
            scoped.css
        );
        assert!(
            scoped.css.contains(&format!("body.{doc} .{c}")),
            "{}",
            scoped.css
        );
    }

    #[test]
    fn dsd_template_tag_class_is_scoped_while_dsd_inner_is_ignored_and_nested_ordinary_template_style_errors(
    ) {
        let rel = "components/Card.html";
        let src = concat!(
            "<style>.host { display: block; } .after { color: blue; }</style>",
            "<template shadowrootmode=\"open\" class=\"host\">",
            "<style>.inner { color: green; }</style>",
            "<div class=\"inner host\" class=unquoted_ignored>inside</div>",
            "<span class=also_ignored>still inside</span>",
            "</template>",
            "<p class=\"after\">outside</p>",
        );
        let scoped = scope_file(rel, src).unwrap();
        let host = local_class_name(rel, "host");
        let after = local_class_name(rel, "after");
        assert!(
            scoped.html.contains(&format!(
                "<template shadowrootmode=\"open\" class=\"{host}\">"
            )),
            "{}",
            scoped.html
        );
        assert!(
            scoped
                .html
                .contains("<div class=\"inner host\" class=unquoted_ignored>inside</div>"),
            "{}",
            scoped.html
        );
        assert!(
            scoped
                .html
                .contains("<span class=also_ignored>still inside</span>"),
            "{}",
            scoped.html
        );
        assert!(
            scoped
                .html
                .contains(&format!("<p class=\"{after}\">outside</p>")),
            "{}",
            scoped.html
        );
        assert_eq!(
            scoped.inline_styles,
            vec![".inner { color: green; }".to_string()]
        );

        // An ordinary <template> nested inside a DSD <template> still rejects <style>
        let nested_err = scope_file(
            rel,
            "<template shadowrootmode=\"open\"><template><style>.x{color:red}</style></template></template>",
        )
        .unwrap_err();
        assert!(
            nested_err.msg.contains("ordinary <template>"),
            "{nested_err:?}"
        );
    }

    #[test]
    fn unquoted_class_error_line_after_removed_light_styles() {
        let src = concat!(
            "<style>\n",
            ".card {\n",
            "  color: red;\n",
            "}\n",
            "</style>\n",
            "<div class=\"card\">\n",
            "  <span class=bad>oops</span>\n",
            "</div>\n",
        );
        let err = scope_file("components/Card.html", src).unwrap_err();
        assert_eq!(err.line, 7, "{err:?}");
        assert!(err.msg.contains("quote the class attribute"), "{err:?}");

        // Also rejected when there are no local classes at all (empty <style> / no <style>)
        let err_no_style = scope_file(
            "components/Plain.html",
            "<div>\n\n<span class=bad>x</span>\n</div>",
        )
        .unwrap_err();
        assert_eq!(err_no_style.line, 3, "{err_no_style:?}");
        assert!(
            err_no_style.msg.contains("quote the class attribute"),
            "{err_no_style:?}"
        );
    }

    #[test]
    fn style_and_css_errors_take_precedence_over_unquoted_class_errors() {
        // Light DOM <style> attribute error wins even when unquoted class appears earlier in the file
        let err = scope_file(
            "components/A.html",
            "<div class=early></div>\n<style media=\"screen\">.a{color:red}</style>",
        )
        .unwrap_err();
        assert_eq!(err.line, 2, "{err:?}");
        assert!(
            err.msg.contains("attributes are not allowed on <style>"),
            "{err:?}"
        );

        // Unclosed <style> wins over earlier unquoted class
        let err = scope_file(
            "components/A.html",
            "<div class=early></div>\n<style>.a{color:red}",
        )
        .unwrap_err();
        assert_eq!(err.line, 2, "{err:?}");
        assert!(err.msg.contains("<style> is not closed"), "{err:?}");

        // page_classes conflict wins over unquoted class
        let err = scope_file(
            "components/A.html",
            "<style>.dark { color: black; }\n:where(html.dark) .dark { color: white; }</style><div class=early></div>",
        )
        .unwrap_err();
        assert!(
            err.msg
                .contains("is a class of this file in one rule and a class of the page"),
            "{err:?}"
        );
    }

    thread_local! {
        pub(super) static PARSE_STYLESHEET_CALLS: std::cell::Cell<usize> =
            const { std::cell::Cell::new(0) };
        pub(super) static LOCAL_CLASS_NAME_CALLS: std::cell::Cell<usize> =
            const { std::cell::Cell::new(0) };
    }

    fn count_scope_file(rel: &str, src: &str) -> (Result<Scoped, SyntaxError>, usize, usize) {
        PARSE_STYLESHEET_CALLS.with(|n| n.set(0));
        LOCAL_CLASS_NAME_CALLS.with(|n| n.set(0));
        let res = scope_file(rel, src);
        let parses = PARSE_STYLESHEET_CALLS.with(|n| n.get());
        let hashes = LOCAL_CLASS_NAME_CALLS.with(|n| n.get());
        (res, parses, hashes)
    }

    #[test]
    fn scope_file_parses_each_style_block_and_hashes_each_local_class_once() {
        // Styled template with 3 Light DOM <style> blocks, 1 Shadow DOM <style>, repeated local
        // classes across rules/media queries/blocks, and a page class condition (html.dark).
        let src = concat!(
            "<style>\n",
            ".card { padding: 1rem; }\n",
            ".card.featured { border-color: #333; }\n",
            "html.dark .card { background: #111; }\n",
            "</style>\n",
            "<div class=\"card featured\"><span class=\"badge\">New</span></div>\n",
            "<template shadowrootmode=\"open\"><style>.shadow { color: green; }</style><div class=\"shadow\">S</div></template>\n",
            "<style>\n",
            ".badge { font-size: 0.75rem; }\n",
            ".card .badge { font-weight: 700; }\n",
            "</style>\n",
            "<style>\n",
            "@media (min-width: 720px) { .card { padding: 2rem; } .featured { margin: 1rem; } }\n",
            "</style>\n",
        );
        let (res, parses, hashes) = count_scope_file("pages/Catalog.html", src);
        let scoped = res.unwrap();
        assert_eq!(
            parses, 3,
            "expected 1 parse_stylesheet call per Light DOM <style> block"
        );
        assert_eq!(
            hashes, 3,
            "expected 1 local_class_name call per unique local class (card, featured, badge)"
        );
        assert_eq!(scoped.classes.len(), 3);
        assert_eq!(scoped.inline_styles, vec![".shadow { color: green; }"]);
        let card = local_class_name("pages/Catalog.html", "card");
        let featured = local_class_name("pages/Catalog.html", "featured");
        let badge = local_class_name("pages/Catalog.html", "badge");
        assert!(scoped.css.contains(&format!("html.dark .{card}")));
        assert!(scoped.css.contains(&format!(".{card}.{featured}")));
        assert!(scoped.css.contains(&format!(".{card} .{badge}")));
        assert!(scoped
            .html
            .contains(&format!("class=\"{card} {featured}\"")));
        assert!(scoped.html.contains(&format!("class=\"{badge}\"")));

        // Keyframes-only <style> blocks (empty local classes branch) must also parse once per block.
        let kf_src = concat!(
            "<style>@keyframes fade { from { opacity: 0; } to { opacity: 1; } }</style>\n",
            "<style>@keyframes slide { from { transform: translateX(0); } to { transform: translateX(4px); } }</style>\n",
            "<div>Hello</div>\n",
        );
        let (res, parses, hashes) = count_scope_file("pages/Anim.html", kf_src);
        let scoped = res.unwrap();
        assert_eq!(
            parses, 2,
            "expected 1 parse_stylesheet call per keyframes-only <style> block"
        );
        assert_eq!(
            hashes, 0,
            "expected 0 local_class_name calls when there are no local classes"
        );
        assert!(scoped.classes.is_empty());
        assert_eq!(scoped.keyframes.len(), 2);
        assert!(scoped.css.contains("@keyframes fade"));
        assert!(scoped.css.contains("@keyframes slide"));

        // Plain HTML without <style> blocks must not invoke parse_stylesheet or local_class_name.
        let (res, parses, hashes) =
            count_scope_file("pages/Plain.html", "<div class=\"plain\">Hello</div>");
        assert!(res.is_ok());
        assert_eq!(parses, 0);
        assert_eq!(hashes, 0);
    }

    #[test]
    #[ignore]
    fn scope_file_bench() {
        use std::hint::black_box;
        use std::time::Instant;

        let mut styled = String::with_capacity(16 * 1024);
        styled.push_str(
            "<style>\n\
             .page { display: grid; gap: 1rem; }\n\
             .header { display: flex; justify-content: space-between; }\n\
             .title { font-size: 1.5rem; font-weight: 700; }\n\
             .grid { display: grid; grid-template-columns: repeat(3, 1fr); gap: 1rem; }\n\
             </style>\n\
             <section class=\"page\">\n\
             <header class=\"header\"><h1 class=\"title\">Catalog</h1></header>\n\
             <div class=\"grid\">\n",
        );
        for i in 0..60 {
            styled.push_str(&format!(
                "<article class=\"card featured\" data-id=\"{i}\">\
                 <div class=\"card-head\"><span class=\"badge\">New</span><h2 class=\"card-title\">Item {i}</h2></div>\
                 <p class=\"card-body\">Description for item {i} with realistic markup.</p>\
                 <footer class=\"card-foot\"><a class=\"btn primary\" href=\"/item/{i}\">View</a><span class=\"meta\">In stock</span></footer>\
                 </article>\n"
            ));
        }
        styled.push_str(
            "</div>\n\
             <style>\n\
             .card { border: 1px solid #ddd; padding: 1rem; }\n\
             .card.featured { border-color: #333; }\n\
             .card-head { display: flex; gap: 0.5rem; }\n\
             .badge { font-size: 0.75rem; }\n\
             .card-title { margin: 0; }\n\
             .card-body { color: #444; }\n\
             .card-foot { display: flex; justify-content: space-between; }\n\
             </style>\n\
             <template shadowrootmode=\"open\"><style>.shadow { color: green; }</style><div class=\"shadow\">Shadow</div></template>\n\
             <style>\n\
             .btn { padding: 0.5rem 1rem; }\n\
             .btn.primary { background: #111; color: #fff; }\n\
             .btn.primary:hover { opacity: 0.9; }\n\
             .meta { font-size: 0.875rem; }\n\
             @media (min-width: 720px) { .card { padding: 1.5rem; } .grid { gap: 1.5rem; } }\n\
             </style>\n\
             </section>\n",
        );

        let mut plain = String::with_capacity(12 * 1024);
        plain.push_str("<main class=\"wrap\">");
        for i in 0..80 {
            plain.push_str(&format!("<div class=\"row item\" data-i=\"{i}\"><span class=\"label\">Label {i}</span><span class=\"val\">Value {i}</span></div>\n"));
        }
        plain.push_str("</main>");

        let iters = 1000;
        for _ in 0..20 {
            black_box(scope_file("pages/Catalog.html", black_box(&styled)).unwrap());
            black_box(scope_file("pages/Plain.html", black_box(&plain)).unwrap());
        }

        let t0 = Instant::now();
        for _ in 0..iters {
            black_box(scope_file("pages/Catalog.html", black_box(&styled)).unwrap());
        }
        let d_styled = t0.elapsed();

        let t1 = Instant::now();
        for _ in 0..iters {
            black_box(scope_file("pages/Plain.html", black_box(&plain)).unwrap());
        }
        let d_plain = t1.elapsed();

        eprintln!(
            "scope_file_bench (iters={iters}): styled={}B -> {:.2}ms ({:.2}us/iter); plain={}B -> {:.2}ms ({:.2}us/iter)",
            styled.len(),
            d_styled.as_secs_f64() * 1000.0,
            d_styled.as_secs_f64() * 1_000_000.0 / iters as f64,
            plain.len(),
            d_plain.as_secs_f64() * 1000.0,
            d_plain.as_secs_f64() * 1_000_000.0 / iters as f64,
        );
    }
}
