//! Rules for static generation (`Page::prerender` and `Page::prerender_each` and static generation in `hermet build`; plan 5.8, 6.1). Used by both the runtime (Gate) and the generator.
//!
//! - Mapping between generated URLs and the files placed in Static Assets (`output_file`, `served_url`)
//! - Checks on the final HTML actually served and on `_headers` (`check_page`, `headers_problems`)

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    ops::ControlFlow,
};

/// Limits on Static Assets `_headers` (a Cloudflare Workers limit. Checked against the docs on 2026-11-21)
pub const HEADERS_MAX_RULES: usize = 100;
pub const HEADERS_MAX_LINE: usize = 2000;
/// Maps a URL to generate (`/guide/a/` etc.) to a file in `.hermet/public`.
/// If it ends with `/`, `<path>/index.html` (Static Assets serves it at `/<path>/` and redirects `/<path>` there with 307),
/// otherwise `<path>.html` (served at `/<path>`). `/` is `index.html`.
///
/// Allowed characters are alphanumerics, `-._~`, and `/` as the segment separator. Empty segments, segments starting with `.`, and segments Hermet uses (`assets`, `static`, `__hermet`) are not allowed.
pub fn output_file(path: &str) -> Result<String, String> {
    if path == "/" {
        return Ok("index.html".to_string());
    }
    let Some(rest) = path.strip_prefix('/') else {
        return Err(format!("{path:?} does not start with /"));
    };
    let (body, dir) = match rest.strip_suffix('/') {
        Some(b) => (b, true),
        None => (rest, false),
    };
    for seg in body.split('/') {
        if seg.is_empty() {
            return Err(format!("{path:?} has an empty segment"));
        }
        if seg.starts_with('.') {
            return Err(format!("{path:?} has a segment starting with ."));
        }
        if !seg
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._~".contains(&c))
        {
            return Err(format!("{path:?} contains a character that is not allowed (only alphanumerics, -._~, and /)"));
        }
    }
    let first = body.split('/').next().unwrap_or("");
    if ["assets", "static", "__hermet"].contains(&first) {
        return Err(format!(
            "{path:?} is under a path reserved by Hermet (/assets/, /static/, /__hermet/)"
        ));
    }
    if !dir && body.ends_with(".html") {
        return Err(format!("{path:?} ends with .html (Static Assets redirects to the URL without .html, so write that URL)"));
    }
    // /docs/index would be written to docs/index.html, the file of /docs/: Static Assets serves it there and redirects
    // /docs/index to it, while the page's _headers rule is written for /docs/index. The check of the finished pages then
    // found no rule for /docs/ and said so without naming this URL (2026-11-30)
    if !dir && body.rsplit('/').next() == Some("index") {
        let folder = body.strip_suffix("index").unwrap_or_default();
        return Err(format!("{path:?} ends with index (Static Assets serves that file as its folder, so write /{folder})"));
    }
    Ok(if dir {
        format!("{body}/index.html")
    } else {
        format!("{body}.html")
    })
}

/// Maps an HTML file in `.hermet/public` to the URL Static Assets serves it at (the inverse of `output_file`). `None` if it is not HTML.
pub fn served_url(file: &str) -> Option<String> {
    let file = file.trim_start_matches('/');
    if file == "index.html" {
        return Some("/".to_string());
    }
    if let Some(dir) = file.strip_suffix("/index.html") {
        return Some(format!("/{dir}/"));
    }
    file.strip_suffix(".html").map(|p| format!("/{p}"))
}

/// A `_headers` rule: the URL and the list of headers.
pub type Rule = (String, Vec<(String, String)>);

/// URL pattern of the rule for serving SVG (matches `.svg` at any depth. One rule covers it, so it does not use up the 100-rule `_headers` limit).
pub const SVG_RULE_URL: &str = "/*.svg";
/// The CSP added to SVG (2026-11-23. Checked in a local Chromium). Opened directly by URL, an SVG is a document that can run script on the
/// same origin as the site (it does not run when loaded as `<img>` or a favicon). `default-src 'none'` blocks script and external loads,
/// `style-src 'unsafe-inline'` allows only `<style>` and `style` attributes inside the SVG, and `sandbox` blocks script in the directly opened
/// document and isolates its origin.
pub const SVG_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; sandbox";

/// The SVG rule (in `_headers` syntax). Hermet adds this same rule for SVG in `assets/` and for SVG placed by static generation.
pub fn svg_rule() -> String {
    format_rule(
        SVG_RULE_URL,
        &[
            ("Content-Security-Policy".into(), SVG_CSP.into()),
            ("X-Content-Type-Options".into(), "nosniff".into()),
        ],
    )
}

/// URL pattern of the rule for serving XML (`.xml` at any depth, in one rule).
pub const XML_RULE_URL: &str = "/*.xml";
/// The CSP added to XML. Opened directly by URL, XML is a document: elements in the XHTML namespace run script on the site's origin
/// (`<script xmlns="http://www.w3.org/1999/xhtml">`), and a stylesheet instruction loads XSLT. `default-src 'none'` blocks both and
/// `sandbox` isolates the document from the site's origin. Programs that read the file (crawlers, feed readers) do not apply a CSP.
pub const XML_CSP: &str = "default-src 'none'; sandbox";

/// The XML rule (in `_headers` syntax). Hermet adds it for XML in `public/` and for XML placed by static generation.
pub fn xml_rule() -> String {
    format_rule(
        XML_RULE_URL,
        &[
            ("Content-Security-Policy".into(), XML_CSP.into()),
            ("X-Content-Type-Options".into(), "nosniff".into()),
        ],
    )
}

/// Matches a normalized path or segment against a pattern (`*` matches any characters, `:name` matches one non-empty segment without `/`).
fn wildcard_matches(pattern: &str, path: &str) -> bool {
    if pattern.is_ascii() && path.is_ascii() {
        fn go_ascii(p: &[u8], s: &[u8]) -> bool {
            match p.first() {
                None => s.is_empty(),
                Some(b'*') => (0..=s.len()).rev().any(|i| go_ascii(&p[1..], &s[i..])),
                Some(b':') if p.get(1).is_some_and(|c| c.is_ascii_alphabetic()) => {
                    let name = 1 + p[2..]
                        .iter()
                        .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
                        .count();
                    let seg = s.iter().take_while(|c| **c != b'/').count();
                    (1..=seg).rev().any(|i| go_ascii(&p[1 + name..], &s[i..]))
                }
                Some(c) => s.first() == Some(c) && go_ascii(&p[1..], &s[1..]),
            }
        }
        return go_ascii(pattern.as_bytes(), path.as_bytes());
    }
    fn go(p: &[char], s: &[char]) -> bool {
        match p.first() {
            None => s.is_empty(),
            Some('*') => (0..=s.len()).rev().any(|i| go(&p[1..], &s[i..])),
            Some(':') if p.get(1).is_some_and(|c| c.is_ascii_alphabetic()) => {
                let name = 1 + p[2..]
                    .iter()
                    .take_while(|c| c.is_ascii_alphanumeric() || **c == '_')
                    .count();
                let seg = s.iter().take_while(|c| **c != '/').count();
                (1..=seg).rev().any(|i| go(&p[1 + name..], &s[i..]))
            }
            Some(c) => s.first() == Some(c) && go(&p[1..], &s[1..]),
        }
    }
    go(
        &pattern.chars().collect::<Vec<_>>(),
        &path.chars().collect::<Vec<_>>(),
    )
}

/// Whether a `_headers` rule URL pattern matches the path (same rules as Cloudflare serving: `*` matches any number of characters,
/// `:name` (starts with a letter, followed by alphanumerics and `_`) matches one segment without `/`). Patterns starting with `https://` (with a host) are treated as not matching here.
pub fn rule_matches(pattern: &str, path: &str) -> bool {
    pattern.starts_with('/') && wildcard_matches(pattern, path)
}

/// Whether a normalized rule path contains a `*` wildcard or `:name` parameter segment.
fn is_pattern_path(path: &str) -> bool {
    path.contains('*')
        || path
            .as_bytes()
            .windows(2)
            .any(|w| w[0] == b':' && w[1].is_ascii_alphabetic())
}

/// The path part of a rule with a host (normalized `https://host/path`). `None` if it has no host.
fn host_rule_path(key: &str) -> Option<&str> {
    let rest = key.strip_prefix("https://")?;
    Some(rest.find('/').map_or("/", |i| &rest[i..]))
}

/// The normalization Wrangler applies to the path of a rule URL (same as `new URL("//" + path, "relative://").pathname`. 2026-11-23. Checked with Node 26).
/// Drops tabs and newlines, drops everything from `?` and `#`, collapses `.` and `..` segments, and percent-encodes whitespace, `"`, `<`, `>`, `^`, `` ` ``, `{`, `}`, control characters, and non-ASCII.
fn normalize_path(path: &str) -> String {
    let path: String = path
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let path = if path.starts_with('/') {
        path
    } else {
        format!("/{path}")
    };
    let end = path.find(['?', '#']).unwrap_or(path.len());
    let segs: Vec<&str> = path[1..end].split('/').collect();
    let mut out: Vec<String> = Vec::new();
    for (i, seg) in segs.iter().enumerate() {
        let last = i + 1 == segs.len();
        let lower = seg.to_ascii_lowercase();
        if matches!(lower.as_str(), ".." | ".%2e" | "%2e." | "%2e%2e") {
            out.pop();
            if last {
                out.push(String::new());
            }
        } else if matches!(lower.as_str(), "." | "%2e") {
            if last {
                out.push(String::new());
            }
        } else {
            let mut enc = String::new();
            for c in seg.chars() {
                if (c as u32) < 0x20 || (c as u32) > 0x7e || " \"<>^`{}".contains(c) {
                    let mut buf = [0u8; 4];
                    for b in c.encode_utf8(&mut buf).bytes() {
                        enc.push_str(&format!("%{b:02X}"));
                    }
                } else {
                    enc.push(c);
                }
            }
            out.push(enc);
        }
    }
    format!("/{}", out.join("/"))
}

/// Maps a file (path from the public directory with a leading `/`, not encoded) to the only URL path at which Cloudflare Static Assets
/// returns 200 (same as asset-worker's encodePath: encodeURIComponent per segment; `#` becomes `%23`, a space `%20`).
/// Other spellings (`/favicon.%73vg` etc.) are redirected to this path with 307, so rules only need to be matched against this path (2026-11-23. Checked with wrangler dev).
pub fn served_pathname(file: &str) -> String {
    let encode = |seg: &str| -> String {
        seg.bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect()
    };
    file.split('/').map(encode).collect::<Vec<_>>().join("/")
}

/// The rule URL Wrangler uses (normalized). `None` if Wrangler or Cloudflare serving drops the whole rule:
/// does not start with `/` or `https://`, a host with a port, two or more `*`, both `*` and `:splat`, or two or more `:name` with the same name.
fn rule_key(line: &str) -> Option<String> {
    let key = if let Some(rest) = line.strip_prefix("https://") {
        let rest = rest.trim_start_matches('/');
        let i = rest.find('/').unwrap_or(rest.len());
        let (host, path) = (&rest[..i], rest.get(i + 1..).unwrap_or(""));
        let port = host
            .rsplit_once(':')
            .is_some_and(|(_, p)| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
        if host.is_empty() || port {
            return None;
        }
        format!("https://{host}{}", normalize_path(path))
    } else if line.starts_with('/') {
        normalize_path(line)
    } else {
        return None;
    };
    let stars = key.matches('*').count();
    let mut names: Vec<String> = Vec::new();
    let chars: Vec<char> = key.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if *c == ':' && chars.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic()) {
            names.push(
                chars[i + 1..]
                    .iter()
                    .take_while(|c| c.is_ascii_alphanumeric() || **c == '_')
                    .collect(),
            );
        }
    }
    if stars > 1 || (stars == 1 && names.iter().any(|n| n == "splat")) {
        return None;
    }
    let n = names.len();
    names.sort();
    names.dedup();
    (names.len() == n).then_some(key)
}

/// One `_headers` rule: from a URL line up to just before the next URL line.
#[derive(Debug, Clone)]
pub struct HeaderBlock {
    /// The URL line (with surrounding whitespace removed).
    pub url: String,
    /// Range of lines (0-based; indices into `text.lines()`). From the URL line up to just before the next URL line.
    pub lines: std::ops::Range<usize>,
    /// The URL Wrangler uses (normalized). `None` if the whole rule is dropped.
    key: Option<String>,
    /// Headers to add (as in Wrangler, names are lowercase; repeated names are joined with `, `).
    set: Vec<(String, String)>,
    /// Headers to remove (`! name`, as accepted by Wrangler).
    unset: Vec<String>,
    /// All names on lines starting with `!` (lowercase). Includes forms Wrangler does not accept (so the checks are not loosened).
    detach_any: Vec<String>,
}

/// Splits `_headers` into rules using the same rules as Wrangler (2026-11-23. Checked against Wrangler 4.162.0's parseHeaders and
/// miniflare's asset-worker; 4.172.1's parseHeaders reads the same way, 2026-12-09). Cleanup (removing the previous run's rules) uses the same splitting.
/// - Lines are read with surrounding whitespace removed (indentation does not matter). Empty lines, `#` lines, and lines over 2,000 characters are skipped
/// - A line starting with `/` or `something://` is a URL. If the URL is invalid, the lines up to the next URL are not used
/// - A line containing `:` is `name: value` (not used if the name has whitespace or the name or value is empty). `! name` is a removal line
/// - URLs after the rule count reaches 100 are not used
pub fn header_blocks(text: &str) -> Vec<HeaderBlock> {
    read_blocks(text, HEADERS_MAX_RULES)
}

/// The URL of a `_headers` line that starts a rule, as Wrangler reads the line: without surrounding whitespace it starts
/// with `/`, or is `something://…` with no whitespace before the `://`. `None` for every other line: a header whose
/// value has a URL after a space (`Content-Security-Policy: script-src https://example.com`) is a header, and empty
/// lines, `#` lines and lines over 2,000 characters are skipped.
pub fn rule_url(raw: &str) -> Option<&str> {
    let line = raw.trim();
    if line.is_empty() || line.starts_with('#') || line.encode_utf16().count() > HEADERS_MAX_LINE {
        return None;
    }
    (line.starts_with('/')
        || line
            .split_once("://")
            .is_some_and(|(scheme, _)| !scheme.is_empty() && !scheme.contains(char::is_whitespace)))
    .then_some(line)
}

/// The body of [`header_blocks`]. URLs after reaching `limit` rules are not used (Wrangler's rule). When folding rules, the rules
/// are compared exactly as written, so they are not cut at the limit (the limit is checked separately after folding).
fn read_blocks(text: &str, limit: usize) -> Vec<HeaderBlock> {
    let mut blocks: Vec<HeaderBlock> = Vec::new();
    let mut used = 0;
    let mut stopped = false;
    let lines: Vec<&str> = text.lines().collect();
    for (i, raw) in lines.iter().enumerate() {
        let line = raw.trim();
        if line.is_empty()
            || line.starts_with('#')
            || line.encode_utf16().count() > HEADERS_MAX_LINE
        {
            continue;
        }
        if rule_url(raw).is_some() {
            if let Some(prev) = blocks.last_mut() {
                prev.lines.end = i;
            }
            if used >= limit {
                stopped = true;
            }
            if blocks
                .last()
                .is_some_and(|b| b.key.is_some() && (!b.set.is_empty() || !b.unset.is_empty()))
            {
                used += 1;
            }
            let key = if stopped { None } else { rule_key(line) };
            blocks.push(HeaderBlock {
                url: line.to_string(),
                lines: i..lines.len(),
                key,
                set: Vec::new(),
                unset: Vec::new(),
                detach_any: Vec::new(),
            });
            continue;
        }
        let Some(b) = blocks.last_mut() else { continue };
        if b.key.is_none() {
            continue;
        }
        if let Some(name) = line.strip_prefix('!') {
            b.detach_any.push(
                name.split(':')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase(),
            );
        }
        match line.split_once(':') {
            None => {
                if let Some(name) = line.strip_prefix("! ") {
                    b.unset.push(name.to_string());
                }
            }
            Some((name, value)) => {
                let (name, value) = (name.trim().to_ascii_lowercase(), value.trim());
                if name.is_empty() || name.contains(' ') || value.is_empty() {
                    continue;
                }
                match b.set.iter_mut().find(|(k, _)| *k == name) {
                    Some((_, v)) => *v = format!("{v}, {value}"),
                    None => b.set.push((name, value.to_string())),
                }
            }
        }
    }
    blocks
}

/// One deduplicated `_headers` rule in [`ConfiguredRules`].
struct IndexedRule<'a> {
    host: Option<&'a str>,
    path: &'a str,
    block: &'a HeaderBlock,
}

/// Classification of a single `/`-delimited segment in a non-`*` parameter pattern.
enum SegmentKind {
    Literal,
    PureParam,
    PartialParam,
}

fn classify_segment(seg: &str) -> SegmentKind {
    let b = seg.as_bytes();
    if b.first() == Some(&b':')
        && b.get(1).is_some_and(u8::is_ascii_alphabetic)
        && b[2..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'_')
    {
        return SegmentKind::PureParam;
    }
    if b.windows(2)
        .any(|w| w[0] == b':' && w[1].is_ascii_alphabetic())
    {
        SegmentKind::PartialParam
    } else {
        SegmentKind::Literal
    }
}

/// Segment trie node for indexing non-`*` parameter patterns (such as `:p` and `:folder/:page`).
#[derive(Default)]
struct ParamTrieNode<'a> {
    literal: HashMap<&'a str, usize>,
    param: Option<usize>,
    partial: Vec<(&'a str, usize)>,
    rules: Vec<usize>,
}

/// Segment trie indexing non-`*` parameter patterns by `/`-separated path segments.
#[derive(Default)]
struct ParamTrie<'a> {
    nodes: Vec<ParamTrieNode<'a>>,
}

impl<'a> ParamTrie<'a> {
    fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    fn insert(&mut self, path: &'a str, rule_idx: usize) {
        let Some(rest) = path.strip_prefix('/') else {
            return;
        };
        if self.nodes.is_empty() {
            self.nodes.push(ParamTrieNode::default());
        }
        let mut node = 0;
        for seg in rest.split('/') {
            let next = match classify_segment(seg) {
                SegmentKind::Literal => {
                    if let Some(&child) = self.nodes[node].literal.get(seg) {
                        child
                    } else {
                        let child = self.nodes.len();
                        self.nodes.push(ParamTrieNode::default());
                        self.nodes[node].literal.insert(seg, child);
                        child
                    }
                }
                SegmentKind::PureParam => {
                    if let Some(child) = self.nodes[node].param {
                        child
                    } else {
                        let child = self.nodes.len();
                        self.nodes.push(ParamTrieNode::default());
                        self.nodes[node].param = Some(child);
                        child
                    }
                }
                SegmentKind::PartialParam => {
                    if let Some(&(_, child)) =
                        self.nodes[node].partial.iter().find(|(p, _)| *p == seg)
                    {
                        child
                    } else {
                        let child = self.nodes.len();
                        self.nodes.push(ParamTrieNode::default());
                        self.nodes[node].partial.push((seg, child));
                        child
                    }
                }
            };
            node = next;
        }
        self.nodes[node].rules.push(rule_idx);
    }

    fn collect_matches(
        &self,
        rest: &str,
        rules: &[IndexedRule<'a>],
        scope: &HostScope,
        matched: &mut Vec<usize>,
    ) {
        if self.nodes.is_empty() {
            return;
        }
        fn go<'a>(
            nodes: &[ParamTrieNode<'a>],
            node_idx: usize,
            rest: Option<&str>,
            rules: &[IndexedRule<'a>],
            scope: &HostScope,
            matched: &mut Vec<usize>,
        ) {
            let node = &nodes[node_idx];
            let Some(rem) = rest else {
                for &idx in &node.rules {
                    if scope.matches_host(rules[idx].host) {
                        matched.push(idx);
                    }
                }
                return;
            };
            let (seg, next) = match rem.split_once('/') {
                Some((s, tail)) => (s, Some(tail)),
                None => (rem, None),
            };
            if let Some(&child) = node.literal.get(seg) {
                go(nodes, child, next, rules, scope, matched);
            }
            if !seg.is_empty() {
                if let Some(child) = node.param {
                    go(nodes, child, next, rules, scope, matched);
                }
            }
            for &(p_seg, child) in &node.partial {
                if wildcard_matches(p_seg, seg) {
                    go(nodes, child, next, rules, scope, matched);
                }
            }
        }
        go(&self.nodes, 0, Some(rest), rules, scope, matched);
    }
}

/// Indexed view of the rules Wrangler passes to Cloudflare (normalized URL and its rule).
/// Invalid rules and rules without headers are excluded. A later rule with the same normalized URL
/// replaces an earlier one at its first-seen slot. Rules are partitioned into an exact-path map,
/// a segment trie for non-`*` parameter patterns, and a fallback list for `*` wildcards.
struct ConfiguredRules<'a> {
    rules: Vec<IndexedRule<'a>>,
    exact: HashMap<&'a str, Vec<usize>>,
    param_trie: ParamTrie<'a>,
    wildcards: Vec<usize>,
}

impl<'a> ConfiguredRules<'a> {
    fn from_blocks(blocks: &'a [HeaderBlock]) -> Self {
        Self::from_block_slices(blocks, &[])
    }

    fn from_block_slices(first: &'a [HeaderBlock], second: &'a [HeaderBlock]) -> Self {
        let total = first.len() + second.len();
        let mut rules: Vec<IndexedRule<'a>> = Vec::new();
        let mut by_key: HashMap<&'a str, usize> = HashMap::with_capacity(total);
        let mut exact: HashMap<&'a str, Vec<usize>> = HashMap::new();
        let mut param_trie = ParamTrie::default();
        let mut wildcards: Vec<usize> = Vec::new();
        for b in first.iter().chain(second.iter()) {
            let Some(key) = b.key.as_deref() else {
                continue;
            };
            if b.set.is_empty() && b.unset.is_empty() {
                continue;
            }
            if let Some(&idx) = by_key.get(key) {
                rules[idx].block = b;
            } else {
                let idx = rules.len();
                let host = rule_host(key);
                let path = host_rule_path(key).unwrap_or(key);
                by_key.insert(key, idx);
                rules.push(IndexedRule {
                    host,
                    path,
                    block: b,
                });
                if !is_pattern_path(path) {
                    exact.entry(path).or_default().push(idx);
                } else if path.contains('*') {
                    wildcards.push(idx);
                } else {
                    param_trie.insert(path, idx);
                }
            }
        }
        Self {
            rules,
            exact,
            param_trie,
            wildcards,
        }
    }

    /// All cases to check: no host's rules match, for each host only that host's rules match, and all match.
    fn host_scopes(&self) -> Vec<HostScope> {
        let mut out = vec![HostScope::None];
        let mut seen: HashSet<&str> = HashSet::new();
        for r in &self.rules {
            if let Some(h) = r.host {
                if seen.insert(h) {
                    out.push(HostScope::Only(h.to_string()));
                }
            }
        }
        if out.len() > 1 {
            out.push(HostScope::All);
        }
        out
    }

    /// Headers `_headers` attaches when serving the file at `path` (names lowercase, in the order attached).
    #[cfg(test)]
    fn served_headers(&self, path: &str, scope: &HostScope) -> Vec<(String, String)> {
        self.served_headers_at(&served_pathname(path), scope)
    }

    /// Same as [`Self::served_headers`], but `req` is passed in the form matched against rules when serving (the encoded path).
    fn served_headers_at(&self, req: &str, scope: &HostScope) -> Vec<(String, String)> {
        let mut matched: Vec<usize> = Vec::new();
        if let Some(exact_indices) = self.exact.get(req) {
            for &idx in exact_indices {
                if scope.matches_host(self.rules[idx].host) {
                    matched.push(idx);
                }
            }
        }
        if !self.param_trie.is_empty() {
            if let Some(rest) = req.strip_prefix('/') {
                self.param_trie
                    .collect_matches(rest, &self.rules, scope, &mut matched);
            }
        }
        for &idx in &self.wildcards {
            let r = &self.rules[idx];
            if scope.matches_host(r.host) && rule_matches(r.path, req) {
                matched.push(idx);
            }
        }
        if matched.len() > 1 {
            matched.sort_unstable();
        }
        apply_matched_blocks(matched.into_iter().map(|idx| self.rules[idx].block))
    }
}

/// Applies matched `_headers` blocks in order, implementing Cloudflare's removal and replace-then-append semantics.
fn apply_matched_blocks<'a>(
    blocks: impl Iterator<Item = &'a HeaderBlock>,
) -> Vec<(String, String)> {
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for b in blocks {
        for name in &b.unset {
            let name = name.trim();
            headers.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
        }
        for (k, v) in &b.set {
            if !seen.contains(&k.as_str()) {
                headers.retain(|(h, _)| h != k);
                seen.push(k.as_str());
            }
            headers.push((k.clone(), v.clone()));
        }
    }
    headers
}

/// Evaluates [`served_rules`] using a pre-built [`ConfiguredRules`] index.
fn served_rules_from_index(index: &ConfiguredRules<'_>, urls: &[String]) -> Vec<Rule> {
    let scopes = index.host_scopes();
    let mut out: Vec<Rule> = Vec::with_capacity(urls.len());
    let mut seen_by_url: HashMap<&str, Vec<usize>> = HashMap::with_capacity(urls.len());
    for url in urls {
        let req = served_pathname(url);
        for scope in &scopes {
            let headers = index.served_headers_at(&req, scope);
            let entry = seen_by_url.entry(url.as_str()).or_default();
            if !entry.iter().any(|&i| out[i].1 == headers) {
                entry.push(out.len());
                out.push((url.clone(), headers));
            }
        }
    }
    out
}

/// For each served URL (not encoded; `/guide/a/` etc.), the headers actually attached. Passed to the page CSP check ([`check_page`]).
/// Additions and removal lines (`! name`) from other rules are included too. Rules with a host are added once per case in [`ConfiguredRules::host_scopes`] (once if identical).
pub fn served_rules(text: &str, urls: &[String]) -> Vec<Rule> {
    let blocks = header_blocks(text);
    let index = ConfiguredRules::from_blocks(&blocks);
    served_rules_from_index(&index, urls)
}

/// Which rules with a host are treated as matching. A request has one host, so each host is checked separately
/// (a header added by another host's rule is not treated as undoing a header removed by one host's rule. 2026-11-23. Review of 2635681).
#[derive(Debug, Clone, PartialEq)]
enum HostScope {
    /// None match (a host not written in any rule)
    None,
    /// Only rules whose host part equals this string match
    Only(String),
    /// All match (for when a `:name` host overlaps other hosts)
    All,
}

impl HostScope {
    fn matches_host(&self, host: Option<&str>) -> bool {
        match host {
            None => true,
            Some(h) => match self {
                HostScope::None => false,
                HostScope::Only(only) => h == only.as_str(),
                HostScope::All => true,
            },
        }
    }
}

/// The host part of a rule with a host (normalized `https://host/path`).
fn rule_host(key: &str) -> Option<&str> {
    let rest = key.strip_prefix("https://")?;
    Some(&rest[..rest.find('/').unwrap_or(rest.len())])
}

/// Headers `_headers` attaches when serving the file at `path` (names lowercase, in the order attached). As in Cloudflare's asset-worker,
/// matching rules are applied in order: removal lines delete, and add lines replace the first time a name is added and append after that.
/// `scope`: which rules with a host are treated as matching.
#[cfg(test)]
fn served_headers(blocks: &[HeaderBlock], path: &str, scope: &HostScope) -> Vec<(String, String)> {
    ConfiguredRules::from_blocks(blocks).served_headers(path, scope)
}

/// Whether the restrictions a directly opened document (SVG, XML) needs take effect with the served headers: one of the CSPs is `csp`, and every `X-Content-Type-Options` value is `nosniff`.
/// Browsers only look at the first `X-Content-Type-Options` value. The order in which Cloudflare applies rules is not necessarily the order in `_headers`
/// (2026-11-23, checked in production: when both /x/a/ and /x/* add it, production puts the wildcard's value first), so to work whichever value comes first,
/// this passes only when all of them are `nosniff`.
fn document_headers_ok(headers: &[(String, String)], csp: &str) -> bool {
    let values = |name: &str| {
        headers
            .iter()
            .filter(|(k, _)| k == name)
            .flat_map(|(_, v)| v.split(','))
            .map(|v| v.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
    };
    let nosniff = values("x-content-type-options");
    values("content-security-policy")
        .iter()
        .any(|p| p.eq_ignore_ascii_case(csp))
        && !nosniff.is_empty()
        && nosniff.iter().all(|v| v.eq_ignore_ascii_case("nosniff"))
}

/// If any rule in pre-parsed `blocks` that may match the page (`url` is the unencoded served URL) removes its CSP (`! Content-Security-Policy`), the reason.
pub fn csp_detach_problem_in(url: &str, blocks: &[HeaderBlock]) -> Option<String> {
    let req = served_pathname(url);
    blocks.iter().find_map(|b| {
        let key = b.key.as_deref()?;
        (b.detach_any.iter().any(|n| n == "content-security-policy") && rule_matches(host_rule_path(key).unwrap_or(key), &req)).then(|| {
            format!("{url}: the _headers rule {} removes content-security-policy (Cloudflare does not apply rules in a fixed order, so it can be removed even if another rule adds it back)", b.url)
        })
    })
}

/// Pre-parsed `_headers` validator that avoids re-parsing `_headers` or linearly scanning all rules for each page, SVG, or XML file.
pub struct HeaderValidator {
    blocks: Vec<HeaderBlock>,
    /// Deduplicated indices into `blocks` (matching [`ConfiguredRules`]: invalid/empty rules excluded, later duplicate key replaces earlier at its first-seen slot).
    rules: Vec<usize>,
    /// Exact rule path -> indices into `rules` (ascending order).
    exact: HashMap<String, Vec<usize>>,
    /// Pattern rule indices into `rules` (ascending order).
    patterns: Vec<usize>,
    /// Precomputed host scopes across `rules`.
    host_scopes: Vec<HostScope>,
    /// Earliest block index removing `content-security-policy` for each exact path.
    csp_detach_exact: HashMap<String, usize>,
    /// Block indices removing `content-security-policy` whose path is a wildcard/parameter pattern (ascending order).
    csp_detach_patterns: Vec<usize>,
    /// Earliest block index and detached header name (`content-security-policy` or `x-content-type-options`) for each exact path.
    doc_detach_exact: HashMap<String, (usize, &'static str)>,
    /// Block indices and detached header names (`content-security-policy` or `x-content-type-options`) for pattern paths (ascending order).
    doc_detach_patterns: Vec<(usize, &'static str)>,
}

impl HeaderValidator {
    /// Parses `_headers` once and indexes configured rules, host scopes, and CSP / `X-Content-Type-Options` removal rules.
    pub fn new(headers_text: &str) -> Self {
        let blocks = header_blocks(headers_text);
        let mut rules: Vec<usize> = Vec::new();
        let mut by_key: HashMap<&str, usize> = HashMap::with_capacity(blocks.len());
        let mut exact: HashMap<String, Vec<usize>> = HashMap::new();
        let mut patterns: Vec<usize> = Vec::new();
        let mut csp_detach_exact: HashMap<String, usize> = HashMap::new();
        let mut csp_detach_patterns: Vec<usize> = Vec::new();
        let mut doc_detach_exact: HashMap<String, (usize, &'static str)> = HashMap::new();
        let mut doc_detach_patterns: Vec<(usize, &'static str)> = Vec::new();

        for (block_idx, b) in blocks.iter().enumerate() {
            let Some(key) = b.key.as_deref() else {
                continue;
            };
            let path = host_rule_path(key).unwrap_or(key);
            let is_pattern = is_pattern_path(path);

            if b.detach_any.iter().any(|n| n == "content-security-policy") {
                if is_pattern {
                    csp_detach_patterns.push(block_idx);
                } else {
                    csp_detach_exact
                        .entry(path.to_string())
                        .or_insert(block_idx);
                }
            }
            if let Some(name) = b.detach_any.iter().find_map(|n| match n.as_str() {
                "content-security-policy" => Some("content-security-policy"),
                "x-content-type-options" => Some("x-content-type-options"),
                _ => None,
            }) {
                if is_pattern {
                    doc_detach_patterns.push((block_idx, name));
                } else {
                    doc_detach_exact
                        .entry(path.to_string())
                        .or_insert((block_idx, name));
                }
            }

            if b.set.is_empty() && b.unset.is_empty() {
                continue;
            }
            if let Some(&rule_idx) = by_key.get(key) {
                rules[rule_idx] = block_idx;
            } else {
                let rule_idx = rules.len();
                by_key.insert(key, rule_idx);
                rules.push(block_idx);
                if is_pattern {
                    patterns.push(rule_idx);
                } else {
                    exact.entry(path.to_string()).or_default().push(rule_idx);
                }
            }
        }

        let mut host_scopes = vec![HostScope::None];
        let mut seen_hosts: HashSet<&str> = HashSet::new();
        for &block_idx in &rules {
            let key = blocks[block_idx].key.as_deref().unwrap();
            if let Some(h) = rule_host(key) {
                if seen_hosts.insert(h) {
                    host_scopes.push(HostScope::Only(h.to_string()));
                }
            }
        }
        if host_scopes.len() > 1 {
            host_scopes.push(HostScope::All);
        }

        Self {
            blocks,
            rules,
            exact,
            patterns,
            host_scopes,
            csp_detach_exact,
            csp_detach_patterns,
            doc_detach_exact,
            doc_detach_patterns,
        }
    }

    fn served_headers_at(&self, req: &str, scope: &HostScope) -> Vec<(String, String)> {
        let mut matched: Vec<usize> = Vec::new();
        if let Some(exact_indices) = self.exact.get(req) {
            for &rule_idx in exact_indices {
                let key = self.blocks[self.rules[rule_idx]].key.as_deref().unwrap();
                if scope.matches_host(rule_host(key)) {
                    matched.push(rule_idx);
                }
            }
        }
        let exact_len = matched.len();
        for &rule_idx in &self.patterns {
            let key = self.blocks[self.rules[rule_idx]].key.as_deref().unwrap();
            let path = host_rule_path(key).unwrap_or(key);
            if scope.matches_host(rule_host(key)) && rule_matches(path, req) {
                matched.push(rule_idx);
            }
        }
        if exact_len > 0 && matched.len() > exact_len {
            matched.sort_unstable();
        }
        apply_matched_blocks(
            matched
                .into_iter()
                .map(|rule_idx| &self.blocks[self.rules[rule_idx]]),
        )
    }

    /// Computes [`served_rules`] from the pre-parsed index without re-parsing `_headers` or rebuilding `ConfiguredRules`.
    pub fn served_rules(&self, urls: &[String]) -> Vec<Rule> {
        let mut out: Vec<Rule> = Vec::with_capacity(urls.len());
        let mut seen_by_url: HashMap<&str, Vec<usize>> = HashMap::with_capacity(urls.len());
        for url in urls {
            let req = served_pathname(url);
            for scope in &self.host_scopes {
                let headers = self.served_headers_at(&req, scope);
                let entry = seen_by_url.entry(url.as_str()).or_default();
                if !entry.iter().any(|&i| out[i].1 == headers) {
                    entry.push(out.len());
                    out.push((url.clone(), headers));
                }
            }
        }
        out
    }

    /// Same as [`csp_detach_problem`], using the pre-parsed index in O(1) time when no CSP removal rules match.
    pub fn csp_detach_problem(&self, url: &str) -> Option<String> {
        if self.csp_detach_exact.is_empty() && self.csp_detach_patterns.is_empty() {
            return None;
        }
        let req = served_pathname(url);
        let mut best: Option<usize> = self.csp_detach_exact.get(&req).copied();
        for &idx in &self.csp_detach_patterns {
            if best.is_some_and(|b| idx >= b) {
                break;
            }
            let key = self.blocks[idx].key.as_deref().unwrap();
            if rule_matches(host_rule_path(key).unwrap_or(key), &req) {
                best = Some(idx);
                break;
            }
        }
        best.map(|idx| {
            format!(
                "{url}: the _headers rule {} removes content-security-policy (Cloudflare does not apply rules in a fixed order, so it can be removed even if another rule adds it back)",
                self.blocks[idx].url
            )
        })
    }

    /// Same as [`svg_problem`], reusing the pre-parsed `_headers` index and host scopes.
    pub fn svg_problem(&self, path: &str) -> Option<String> {
        self.document_problem(path, &SVG_RESTRICTED)
    }

    /// Same as [`xml_problem`], reusing the pre-parsed `_headers` index and host scopes.
    pub fn xml_problem(&self, path: &str) -> Option<String> {
        self.document_problem(path, &XML_RESTRICTED)
    }

    fn document_problem(&self, path: &str, kind: &Restricted) -> Option<String> {
        let Restricted {
            what,
            ext,
            url,
            csp,
            rule,
        } = kind;
        // Rule URLs are case-sensitive, so the rule (/*.svg) does not match .SVG
        if !path.ends_with(ext) {
            return Some(format!("{path}: use a lowercase {ext} extension (otherwise the {what} rule {url} does not match)"));
        }
        let req = served_pathname(path);
        if !self.doc_detach_exact.is_empty() || !self.doc_detach_patterns.is_empty() {
            let mut best: Option<(usize, &'static str)> = self.doc_detach_exact.get(&req).copied();
            for &(idx, name) in &self.doc_detach_patterns {
                if best.is_some_and(|(b, _)| idx >= b) {
                    break;
                }
                let key = self.blocks[idx].key.as_deref().unwrap();
                if rule_matches(host_rule_path(key).unwrap_or(key), &req) {
                    best = Some((idx, name));
                    break;
                }
            }
            if let Some((idx, name)) = best {
                return Some(format!("{path}: the _headers rule {} removes {name} (an {what} opened directly is a document in which scripts can run, so it must not be removed)", self.blocks[idx].url));
            }
        }
        if self
            .host_scopes
            .iter()
            .any(|scope| !document_headers_ok(&self.served_headers_at(&req, scope), csp))
        {
            return Some(format!(
                "{path}: the required restriction is not applied to this {what} (no rule, an invalid rule URL, replaced by a later rule with the same URL, another rule setting X-Content-Type-Options to a value other than nosniff, and so on). _headers needs the following rule (Hermet's build and static generation add it automatically):\n{}",
                rule()
            ));
        }
        None
    }
}

/// If any rule that may match the page (`url` is the unencoded served URL) removes its CSP (`! Content-Security-Policy`), the reason.
/// The order in which Cloudflare applies rules is not fixed, so the CSP can be removed even if another rule adds it back (2026-11-23).
/// Rules with a host are counted as possibly matching on any host.
pub fn csp_detach_problem(url: &str, headers_text: &str) -> Option<String> {
    csp_detach_problem_in(url, &header_blocks(headers_text))
}

const SVG_RESTRICTED: Restricted = Restricted {
    what: "SVG",
    ext: ".svg",
    url: SVG_RULE_URL,
    csp: SVG_CSP,
    rule: svg_rule,
};
const XML_RESTRICTED: Restricted = Restricted {
    what: "XML",
    ext: ".xml",
    url: XML_RULE_URL,
    csp: XML_CSP,
    rule: xml_rule,
};

/// Checks that the required restrictions apply to a published SVG (`path` is the path from the public directory with a leading `/`, not encoded). If not, the reason.
/// Required: with the headers actually attached under Wrangler and Cloudflare rules, [`SVG_CSP`] and `nosniff` take effect (for rules with a host,
/// in every per-host case; [`host_scopes`]). Also, no rule that may match removes either of them (`! name`).
/// Other rules may add a different CSP on top (browsers enforce every CSP, so it only gets stricter).
pub fn svg_problem(path: &str, headers_text: &str) -> Option<String> {
    document_problem(path, headers_text, &SVG_RESTRICTED)
}

/// The same check as [`svg_problem`] for a published XML file: [`XML_CSP`] and `nosniff` take effect, and no rule removes them.
pub fn xml_problem(path: &str, headers_text: &str) -> Option<String> {
    document_problem(path, headers_text, &XML_RESTRICTED)
}

/// A kind of file that is a document when opened directly, and the rule Hermet serves it with.
struct Restricted {
    what: &'static str,
    ext: &'static str,
    url: &'static str,
    csp: &'static str,
    rule: fn() -> String,
}

fn document_problem(path: &str, headers_text: &str, kind: &Restricted) -> Option<String> {
    if !path.ends_with(kind.ext) {
        return Some(format!(
            "{path}: use a lowercase {} extension (otherwise the {} rule {} does not match)",
            kind.ext, kind.what, kind.url
        ));
    }
    HeaderValidator::new(headers_text).document_problem(path, kind)
}

/// The URLs (not encoded) Static Assets answers for a file in the public directory (`rel` is the path from the public directory).
/// For an HTML page, the page's URL (200) and URLs that redirect to it (307: the form of the default html_handling auto-trailing-slash, and
/// other forms that can occur, repeated `/`). For other files, only `/<rel>`. Redirects from other `%` spellings (`/x/%61/`) are not included
/// ([`fold_page_rules`] allows exactly that difference).
fn answered_urls(rel: &str) -> (Vec<String>, Option<String>) {
    let Some(url) = served_url(rel) else {
        return (vec![format!("/{rel}")], None);
    };
    let mut v = vec![url.clone()];
    if url == "/" {
        v.extend([
            "/index.html".to_string(),
            "/index".to_string(),
            "//".to_string(),
        ]);
    } else if let Some(base) = url.strip_suffix('/') {
        let last = base.rfind('/').unwrap_or(0);
        v.extend([
            base.to_string(),
            format!("{url}index.html"),
            format!("{url}index"),
            format!("{url}/"),
            format!("{}/{}", &base[..=last], &url[last + 1..]),
        ]);
    } else {
        v.extend([format!("{url}.html"), format!("{url}/")]);
    }
    (v, Some(url))
}

/// Headers allowed in folded rules: only the ones Hermet adds to page responses (the 4 of the Gate and `write_prerendered`, and the version of
/// the site's Service Worker that static generation writes into the rules of the pages it stores). Rules with headers the site
/// added in middleware (`permissions-policy` etc.) are not folded (to limit headers that can be attached to redirects to these).
pub const FOLDABLE_HEADERS: [&str; 5] = [
    "content-security-policy",
    "x-content-type-options",
    "referrer-policy",
    "cache-control",
    "hermet-sw-version",
];

/// Redirect sources in `_redirects` (fixed URLs only; in the form matched against rules when serving = the normalized, still-encoded path). As in Wrangler 4.162.0's parseRedirects, a trailing ` # …`
/// is dropped, `/` is prepended if missing, and the same normalization as `_headers` URLs is applied (drop from `?` and `#`, collapse `.` and `..`)
/// (2026-11-23, fixed after review. Before, they were compared as written and `/g/extra/../old/` redirecting `/g/old/` was missed).
/// `Err` with the source as written if any source is a wildcard (`*`), `:name`, or absolute URL (it cannot be determined which URLs redirect,
/// so rules are not folded).
pub(crate) fn redirect_sources(text: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line
            .find(" #")
            .or_else(|| line.find("\t#"))
            .map_or(line, |i| &line[..i]);
        let Some(from) = line.split_whitespace().next() else {
            continue;
        };
        if from.contains("://") {
            return Err(from.to_string());
        }
        let written = from;
        let from = normalize_path(from);
        if from.contains(['*', ':']) {
            return Err(written.to_string());
        }
        // Encoding is not undone (/g/old%2F/ is matched against rules as the single segment /g/old%2F/ when serving. 2026-11-23, fixed after review)
        out.push(from);
    }
    Ok(out)
}

/// Returns `staged` (this run's `_headers`) with per-page static-generation rules that are in the same parent folder and attach the same headers
/// folded into one `/parent/:p/` rule (2026-11-23. lw2 step 5. `_headers` allows at most 100 rules; generation calls this only when there are
/// more than 100 rules). `current` is the `_headers` already in the public directory, `files` is every file in the public directory after applying
/// (paths from the public directory, excluding `_headers` and `_redirects`), and `redirects` is the content of `_redirects` (the existing one and
/// this run's).
///
/// The only change in served responses is that redirects from URLs pointing at a page with another `%` spelling (`/x/%61/` → 307 to `/x/a/`) get the page headers:
/// - Folded rules are rules for exactly the page URL of pages ending in `/` (`<URL>index.html`) that only add [`FOLDABLE_HEADERS`]
///   (no removal lines). No other rule may match that page or its redirect URLs (the order in which Cloudflare applies rules is
///   not fixed, so overlaps could change the order of values)
/// - A header value containing the pattern's placeholder text would be rewritten by Static Assets, so its rule stays separate.
/// - `:p` only matches one segment without `/`, so it matches the page's 200 but not the URLs that redirect to it (307 for `/x/a` or `/x/a//`),
///   non-page files, or deeper pages (a `*` pattern would also attach to redirects for repeated `/`)
/// - If `_redirects` has a wildcard, `:name`, or host-qualified source, nothing is folded. Fixed-URL sources are added to the URLs compared
/// - Response headers for every URL Static Assets answers (all files, page redirects, `_redirects` sources) are compared before and after folding, down to values and
///   order (per host case). If any differ, that group keeps its individual rules. URLs with no static file are answered by the Worker, and
///   `_headers` does not apply (checked in production)
pub fn fold_page_rules(current: &str, staged: &str, files: &[String], redirects: &str) -> String {
    fold_page_rules_why(current, staged, files, redirects).0
}

/// How many URLs a reason of [`fold_page_rules_why`] names before it counts the rest.
const UNFOLDED_NAMED: usize = 3;

/// [`fold_page_rules`], with what stood in the way where page rules were left as they were: one sentence for each folder that has two or
/// more page rules and was not folded, the folder with the most rules first (and one sentence alone when `_redirects` stops all folding).
/// The caller shows them when `_headers` still has more rules than it may: the count alone does not say which page to change.
pub fn fold_page_rules_why(
    current: &str,
    staged: &str,
    files: &[String],
    redirects: &str,
) -> (String, Vec<String>) {
    fold_rules(current, staged, files, redirects, false)
}

/// Static generation tries a second pass across sibling folders only if the first
/// pass still leaves more rules than Cloudflare accepts. Both passes compare
/// the served headers with the same original, including any site rules.
pub fn fold_page_rules_for_build(
    current: &str,
    staged: &str,
    files: &[String],
    redirects: &str,
) -> (String, Vec<String>) {
    fold_rules(current, staged, files, redirects, true)
}

struct Fold<'a> {
    pattern: String,
    headers: &'a [(String, String)],
    parents: Vec<&'a str>,
    remove: Vec<String>,
}

/// Builds the parsed [`HeaderBlock`] equivalent of `read_blocks(&format_rule(pattern, headers), usize::MAX)`,
/// dropping any line exceeding [`HEADERS_MAX_LINE`] UTF-16 code units just as Wrangler does.
fn folded_block(pattern: &str, headers: &[(String, String)]) -> HeaderBlock {
    let url = pattern.trim();
    if url.encode_utf16().count() > HEADERS_MAX_LINE {
        return HeaderBlock {
            url: url.to_string(),
            lines: 0..0,
            key: None,
            set: Vec::new(),
            unset: Vec::new(),
            detach_any: Vec::new(),
        };
    }
    let key = rule_key(url);
    let set = if key.is_some() {
        headers
            .iter()
            .filter(|(k, v)| {
                k.encode_utf16().count() + 2 + v.encode_utf16().count() <= HEADERS_MAX_LINE
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    HeaderBlock {
        url: url.to_string(),
        lines: 0..0,
        key,
        set,
        unset: Vec::new(),
        detach_any: Vec::new(),
    }
}

/// Serializes all accepted folds of a pass into `result` in one pass, keeping `#` comments and formatting intact.
fn apply_accepted_folds_to_text(result: &mut String, accepted: &[&Fold<'_>]) {
    if accepted.is_empty() {
        return;
    }
    let remove: HashSet<&str> = accepted
        .iter()
        .flat_map(|f| f.remove.iter().map(String::as_str))
        .collect();
    *result = remove_blocks(result, &remove);
    if !result.is_empty() && !result.ends_with('\n') {
        result.push('\n');
    }
    for f in accepted {
        result.push_str(&format_rule(&f.pattern, f.headers));
    }
}

// Within a pass the candidates replace disjoint sets of rules. Check the
// complete result once on pre-parsed HeaderBlocks. If it differs, split the
// batch to isolate failures. Each trial includes all earlier successes and
// compares against the original.
fn apply_folds<'a>(
    staged_blocks: &mut Vec<HeaderBlock>,
    batch: &'a [Fold<'a>],
    equivalent: &impl Fn(&[HeaderBlock]) -> bool,
    record: &mut impl FnMut(&'a Fold<'a>, bool),
) {
    if batch.is_empty() {
        return;
    }
    let remove: HashSet<&str> = batch
        .iter()
        .flat_map(|f| f.remove.iter().map(String::as_str))
        .collect();
    let mut trial: Vec<HeaderBlock> =
        Vec::with_capacity(staged_blocks.len().saturating_sub(remove.len()) + batch.len());
    for b in staged_blocks.iter() {
        if !remove.contains(b.url.as_str()) {
            trial.push(b.clone());
        }
    }
    for f in batch {
        trial.push(folded_block(&f.pattern, f.headers));
    }
    if equivalent(&trial) {
        *staged_blocks = trial;
        for f in batch {
            record(f, true);
        }
    } else if batch.len() == 1 {
        record(&batch[0], false);
    } else {
        let (left, right) = batch.split_at(batch.len() / 2);
        apply_folds(staged_blocks, left, equivalent, record);
        apply_folds(staged_blocks, right, equivalent, record);
    }
}

/// The 1-level parent prefix of a request path matching `{parent}:p/` (non-empty final segment followed by `/`).
fn one_level_parent(req: &str) -> Option<&str> {
    let body = req.strip_suffix('/')?;
    let slash = body.rfind('/')?;
    if body[slash + 1..].is_empty() {
        return None;
    }
    Some(&body[..=slash])
}

fn fold_rules(
    current: &str,
    staged: &str,
    files: &[String],
    redirects: &str,
    siblings: bool,
) -> (String, Vec<String>) {
    let sources = match redirect_sources(redirects) {
        Ok(sources) => sources,
        Err(from) => return (staged.to_string(), vec![format!("No page rules were folded: _redirects has the source {from}, a pattern or a URL with a host, so the URLs that redirect cannot be listed.")]),
    };
    let join = |a: &str, b: &str| {
        if a.is_empty() || a.ends_with('\n') {
            format!("{a}{b}")
        } else {
            format!("{a}\n{b}")
        }
    };
    // URLs Static Assets answers (in the form matched against rules when serving = the encoded path), and which page URL each one belongs to
    let mut requests: Vec<(String, Option<String>)> =
        sources.into_iter().map(|s| (s, None)).collect();
    let mut pages: HashSet<String> = HashSet::with_capacity(files.len());
    let mut requests_by_page: HashMap<String, Vec<String>> = HashMap::with_capacity(files.len());
    for rel in files {
        let (urls, page) = answered_urls(rel);
        if let Some(p) = &page {
            pages.insert(p.clone());
        }
        for u in urls {
            let req = served_pathname(&u);
            if let Some(p) = &page {
                requests_by_page
                    .entry(p.clone())
                    .or_default()
                    .push(req.clone());
            }
            requests.push((req, page.clone()));
        }
    }
    // Pre-index expanded request paths by 1-level parent prefix and 2-level grandparent prefix in one linear pass.
    let mut requests_by_parent: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut requests_by_grandparent: HashMap<&str, Vec<usize>> = HashMap::new();
    for (idx, (req, _)) in requests.iter().enumerate() {
        if let Some(p1) = one_level_parent(req) {
            requests_by_parent.entry(p1).or_default().push(idx);
            if let Some(p2) = one_level_parent(p1) {
                requests_by_grandparent.entry(p2).or_default().push(idx);
            }
        }
    }
    let before_text = join(current, staged);
    let before = read_blocks(&before_text, usize::MAX);
    let current_len = read_blocks(current, usize::MAX).len();
    let current_blocks = &before[..current_len];
    // Index all valid rule keys in `before` (preserving order and duplicate keys) so per-page overlap checks run in O(V + W)
    let mut before_exact: HashMap<&str, Vec<(usize, &str)>> = HashMap::with_capacity(before.len());
    let mut before_patterns: Vec<(usize, &str, &str)> = Vec::new();
    for (idx, o) in before.iter().enumerate() {
        let Some(key) = o.key.as_deref() else {
            continue;
        };
        let path = host_rule_path(key).unwrap_or(key);
        if is_pattern_path(path) {
            before_patterns.push((idx, key, path));
        } else {
            before_exact.entry(path).or_default().push((idx, key));
        }
    }
    fn parent_of(url: &str) -> String {
        let trimmed = url.strip_suffix('/').unwrap_or(url);
        trimmed[..=trimmed.rfind('/').unwrap_or(0)].to_string()
    }
    // What stood in the way, per folder: (what, the URLs it is said of; one empty URL when it is said of the folder), in the order found. `rules` counts the folder's page rules
    struct Folder {
        rules: usize,
        notes: Vec<(String, Vec<String>)>,
    }
    let mut folders: Vec<(String, Folder)> = Vec::new();
    let mut folder_idx: HashMap<String, usize> = HashMap::new();
    let mut noted_urls: HashSet<String> = HashSet::new();
    fn folder<'a>(
        folders: &'a mut Vec<(String, Folder)>,
        folder_idx: &mut HashMap<String, usize>,
        parent: &str,
    ) -> &'a mut Folder {
        if let Some(&i) = folder_idx.get(parent) {
            return &mut folders[i].1;
        }
        let i = folders.len();
        folder_idx.insert(parent.to_string(), i);
        folders.push((
            parent.to_string(),
            Folder {
                rules: 0,
                notes: Vec::new(),
            },
        ));
        &mut folders[i].1
    }
    fn note(
        folders: &mut Vec<(String, Folder)>,
        folder_idx: &mut HashMap<String, usize>,
        noted_urls: &mut HashSet<String>,
        parent: &str,
        what: String,
        url: &str,
    ) {
        let f = folder(folders, folder_idx, parent);
        match f.notes.iter_mut().find(|(w, _)| *w == what) {
            Some((_, urls)) => {
                if !urls.iter().any(|u| u == url) {
                    urls.push(url.to_string());
                }
            }
            None => f.notes.push((what, vec![url.to_string()])),
        }
        if !url.is_empty() {
            noted_urls.insert(url.to_string());
        }
    }
    // Group candidates by (parent folder, set of headers)
    type Headers = Vec<(String, String)>;
    let mut buckets: Vec<(String, Headers, Vec<String>)> = Vec::new();
    let mut bucket_idx: HashMap<(String, Headers), usize> = HashMap::new();
    let mut active_staged: Vec<HeaderBlock> = before[current_len..].to_vec();
    let mut staged_url_counts: HashMap<&str, usize> = HashMap::with_capacity(active_staged.len());
    for o in &active_staged {
        *staged_url_counts.entry(o.url.as_str()).or_insert(0) += 1;
    }
    let mut matching: Vec<(usize, &str)> = Vec::new();
    for b in &active_staged {
        let url = &b.url;
        let plain = b.key.as_deref() == Some(url.as_str())
            && !url.contains(['*', ':'])
            && url.ends_with('/')
            && url != "/"
            && pages.contains(url);
        if !plain {
            continue;
        }
        let parent = parent_of(url);
        folder(&mut folders, &mut folder_idx, &parent).rules += 1;
        let foldable = !b.set.is_empty()
            && b.set
                .iter()
                .all(|(k, _)| FOLDABLE_HEADERS.contains(&k.as_str()))
            && b.unset.is_empty()
            && b.detach_any.is_empty();
        if !foldable {
            let other: Vec<&str> = b
                .set
                .iter()
                .map(|(k, _)| k.as_str())
                .filter(|k| !FOLDABLE_HEADERS.contains(k))
                .collect();
            let what = if !other.is_empty() {
                format!(
                    "a header Hermet does not add to pages ({})",
                    other.join(", ")
                )
            } else if !b.unset.is_empty() || !b.detach_any.is_empty() {
                "a line that removes a header (! name)".to_string()
            } else {
                "no header".to_string()
            };
            note(
                &mut folders,
                &mut folder_idx,
                &mut noted_urls,
                &parent,
                format!("has {what}"),
                url,
            );
            continue;
        }
        if staged_url_counts.get(url.as_str()).copied().unwrap_or(0) > 1 {
            note(
                &mut folders,
                &mut folder_idx,
                &mut noted_urls,
                &parent,
                "has more than one rule".to_string(),
                url,
            );
            continue;
        }
        let variants = requests_by_page.get(url).map(Vec::as_slice).unwrap_or(&[]);
        matching.clear();
        for v in variants {
            if let Some(entries) = before_exact.get(v.as_str()) {
                matching.extend_from_slice(entries);
            }
        }
        for &(idx, key, path) in &before_patterns {
            if variants.iter().any(|v| rule_matches(path, v)) {
                matching.push((idx, key));
            }
        }
        if matching.len() > 1 {
            matching.sort_unstable_by_key(|(idx, _)| *idx);
            matching.dedup_by_key(|(idx, _)| *idx);
        }
        if matching.len() != 1 {
            match matching.iter().find(|(_, k)| *k != url.as_str()) {
                Some((_, k)) => note(
                    &mut folders,
                    &mut folder_idx,
                    &mut noted_urls,
                    &parent,
                    format!(
                        "is also matched by the rule {k} (the page or a URL that redirects to it)"
                    ),
                    url,
                ),
                None => note(
                    &mut folders,
                    &mut folder_idx,
                    &mut noted_urls,
                    &parent,
                    "is matched by no rule or by its own rule twice".to_string(),
                    url,
                ),
            }
            continue;
        }
        if let Some(&i) = bucket_idx.get(&(parent.clone(), b.set.clone())) {
            buckets[i].2.push(url.clone());
        } else {
            let i = buckets.len();
            bucket_idx.insert((parent.clone(), b.set.clone()), i);
            buckets.push((parent, b.set.clone(), vec![url.clone()]));
        }
    }
    // The header names in which two sets differ (a name one of them lacks included)
    fn differ(a: &Headers, b: &Headers) -> String {
        let mut names: Vec<&str> = a
            .iter()
            .chain(b.iter())
            .map(|(k, _)| k.as_str())
            .filter(|k| {
                a.iter().find(|(n, _)| n == k).map(|(_, v)| v)
                    != b.iter().find(|(n, _)| n == k).map(|(_, v)| v)
            })
            .collect();
        names.sort_unstable();
        names.dedup();
        // Sets are compared as written, so the same headers in another order are another group
        if names.is_empty() {
            "the order of the header lines".to_string()
        } else {
            names.join(", ")
        }
    }
    // In each folder, the group with the most pages (the first of equals): the other pages are said to differ from it, not it from them
    let mut best_for_folder: HashMap<&str, (usize, usize)> = HashMap::with_capacity(folders.len());
    let mut buckets_by_parent: HashMap<&str, Vec<usize>> = HashMap::with_capacity(folders.len());
    for (i, (d, _, us)) in buckets.iter().enumerate() {
        buckets_by_parent.entry(d.as_str()).or_default().push(i);
        best_for_folder
            .entry(d.as_str())
            .and_modify(|best| {
                if us.len() > best.0 {
                    *best = (us.len(), i);
                }
            })
            .or_insert((us.len(), i));
    }
    let largest: Vec<bool> = buckets
        .iter()
        .enumerate()
        .map(|(i, (d, _, _))| best_for_folder[d.as_str()].1 == i)
        .collect();
    // Compare response headers for every URL Static Assets answers, before and after folding
    let before_index = ConfiguredRules::from_blocks(&before);
    let scopes = before_index.host_scopes();
    let original: Vec<Vec<(String, String)>> = requests
        .iter()
        .flat_map(|(r, _)| scopes.iter().map(move |sc| (r, sc)))
        .map(|(r, sc)| before_index.served_headers_at(r, sc))
        .collect();
    // Static Assets replaces each named segment wherever its text occurs in a
    // header value (even :p in :path). The comparison below sees literal values.
    fn placeholder_conflict(pattern: &str, set: &Headers) -> Option<String> {
        for token in pattern.split('/').filter(|s| s.starts_with(':')) {
            if let Some((name, _)) = set.iter().find(|(_, value)| value.contains(token)) {
                return Some(format!(
                    "Cloudflare would replace {token} in the {name} header"
                ));
            }
        }
        None
    }
    let equivalent = |trial: &[HeaderBlock]| {
        let index = ConfiguredRules::from_block_slices(current_blocks, trial);
        let mut orig = original.iter();
        for (r, _) in &requests {
            for sc in &scopes {
                if index.served_headers_at(r, sc) != *orig.next().unwrap() {
                    return false;
                }
            }
        }
        true
    };
    let mut result = staged.to_string();
    let mut folded: HashSet<String> = HashSet::new();
    let mut candidates = Vec::new();
    for (i, (parent, set, urls)) in buckets.iter().enumerate() {
        if urls.len() < 2 {
            // A page alone with its headers: said where the folder's largest group names it, or here when every page of the folder is alone
            if largest[i] {
                if let Some(other_idx) = buckets_by_parent
                    .get(parent.as_str())
                    .and_then(|bs| bs.iter().copied().find(|&j| &buckets[j].1 != set))
                {
                    note(
                        &mut folders,
                        &mut folder_idx,
                        &mut noted_urls,
                        parent,
                        format!(
                            "No two of the pages carry the same headers ({} differs)",
                            differ(set, &buckets[other_idx].1)
                        ),
                        "",
                    );
                }
            }
            continue;
        }
        let pattern = format!("{parent}:p/");
        let url_set: HashSet<&str> = urls.iter().map(String::as_str).collect();
        // The only URLs Static Assets answers that this wildcard matches are this group's pages
        let outside: Vec<&(String, Option<String>)> = requests_by_parent
            .get(parent.as_str())
            .into_iter()
            .flat_map(|idxs| idxs.iter().map(|&idx| &requests[idx]))
            .filter(|(_, p)| !p.as_ref().is_some_and(|p| url_set.contains(p.as_str())))
            .collect();
        if !outside.is_empty() {
            if largest[i] {
                for (r, page) in outside {
                    match page {
                        Some(p) => match buckets_by_parent
                            .get(parent.as_str())
                            .and_then(|bs| bs.iter().copied().find(|&j| &buckets[j].1 != set && buckets[j].2.contains(p)))
                        {
                            Some(other_idx) => note(&mut folders, &mut folder_idx, &mut noted_urls, parent, format!("differs from the other pages in {}", differ(set, &buckets[other_idx].1)), p),
                            // A page left out above has its reason already
                            None if noted_urls.contains(p.as_str()) => {}
                            // A page from name.html: its rule, if it has one, is never folded, and the URL with / is a redirect to it
                            None if !p.ends_with('/') => note(&mut folders, &mut folder_idx, &mut noted_urls, parent, format!("is a page whose URL does not end with / (a file name.html, not name/index.html), and {pattern} would also match the redirect to it"), p),
                            None => note(&mut folders, &mut folder_idx, &mut noted_urls, parent, "is a page without a rule of this run".to_string(), p),
                        },
                        None => note(&mut folders, &mut folder_idx, &mut noted_urls, parent, "is a source in _redirects".to_string(), r),
                    }
                }
            }
            continue;
        }
        if let Some(reason) = placeholder_conflict(&pattern, set) {
            note(
                &mut folders,
                &mut folder_idx,
                &mut noted_urls,
                parent,
                reason,
                "",
            );
            continue;
        }
        candidates.push(Fold {
            pattern,
            headers: set,
            parents: vec![parent],
            remove: urls.clone(),
        });
    }
    let mut accepted_pass1: Vec<&Fold<'_>> = Vec::new();
    apply_folds(
        &mut active_staged,
        &candidates,
        &equivalent,
        &mut |f, accepted| {
            let parent = f.parents[0];
            if accepted {
                folded.insert(parent.to_string());
                accepted_pass1.push(f);
            } else {
                note(&mut folders, &mut folder_idx, &mut noted_urls, parent, "would be answered with other headers after folding (another rule matches there)".to_string(), &f.pattern);
            }
        },
    );
    apply_accepted_folds_to_text(&mut result, &accepted_pass1);
    let sibling_notes =
        if siblings && current_blocks.len() + active_staged.len() > HEADERS_MAX_RULES {
            fold_siblings(
                &mut result,
                &mut active_staged,
                &buckets,
                &mut folded,
                &requests,
                &requests_by_grandparent,
                &equivalent,
            )
        } else {
            Vec::new()
        };
    fn fold_siblings(
        result: &mut String,
        active_staged: &mut Vec<HeaderBlock>,
        buckets: &[(String, Headers, Vec<String>)],
        folded: &mut HashSet<String>,
        requests: &[(String, Option<String>)],
        requests_by_grandparent: &HashMap<&str, Vec<usize>>,
        equivalent: &impl Fn(&[HeaderBlock]) -> bool,
    ) -> Vec<String> {
        // Keep reasons in prefix order, including failures found by the final comparison.
        let mut sibling_notes = std::collections::BTreeMap::new();
        // Group the original eligible pages, never arbitrary patterns in a
        // user's _headers. The fixed prefix can be at any depth. Only the last
        // two segments vary, so the pattern cannot span a slash like '*' can.
        let mut groups = std::collections::BTreeMap::new();
        for (parent, set, urls) in buckets {
            if parent != "/" {
                groups
                    .entry(parent_of(parent))
                    .or_insert_with(Vec::new)
                    .push((parent, set, urls));
            }
        }
        let mut candidates = Vec::new();
        for (prefix, group) in groups {
            if group.iter().all(|(parent, _, _)| *parent == group[0].0) {
                continue;
            }
            let pattern = format!("{prefix}:folder/:page/");
            // No exceptions within this pattern. Name a page differing from
            // the most common set, even if it happened to be the first page.
            let mut counts = HashMap::new();
            for &(_, set, urls) in &group {
                *counts.entry(set).or_insert(0usize) += urls.len();
            }
            let &(_, common, example) = group.iter().max_by_key(|(_, set, _)| counts[set]).unwrap();
            if let Some(&(_, other, urls)) = group.iter().find(|(_, set, _)| *set != common) {
                sibling_notes.insert(
                    prefix,
                    format!(
                        "Cannot fold into {pattern}: {} differs from {} in {}.",
                        urls[0],
                        example[0],
                        differ(common, other)
                    ),
                );
                continue;
            }
            if let Some(reason) = placeholder_conflict(&pattern, common) {
                sibling_notes.insert(
                    prefix,
                    format!("Cannot fold into {pattern}: {reason} for {}.", example[0]),
                );
                continue;
            }
            let pages: HashSet<&str> = group
                .iter()
                .flat_map(|(_, _, urls)| urls.iter().map(String::as_str))
                .collect();
            if let Some((path, _)) = requests_by_grandparent
                .get(prefix.as_str())
                .into_iter()
                .flat_map(|idxs| idxs.iter().map(|&idx| &requests[idx]))
                .find(|(_, p)| !p.as_ref().is_some_and(|page| pages.contains(page.as_str())))
            {
                sibling_notes.insert(
                    prefix,
                    format!(
                        "Cannot fold into {pattern}: it also matches {path} outside this group."
                    ),
                );
                continue;
            }
            // Replace the exact rules that remain and the one-segment rules
            // we made in pass one. A folder with a single page has no such rule.
            let mut remove = Vec::new();
            let mut parents = Vec::new();
            for (parent, _, urls) in group {
                parents.push(parent.as_str());
                if folded.contains(parent) {
                    remove.push(format!("{parent}:p/"));
                } else {
                    remove.extend_from_slice(urls);
                }
            }
            candidates.push(Fold {
                pattern,
                headers: common,
                parents,
                remove,
            });
        }
        let mut accepted_pass2: Vec<&Fold<'_>> = Vec::new();
        apply_folds(
            active_staged,
            &candidates,
            equivalent,
            &mut |f, accepted| {
                if accepted {
                    // A conflict with :p alone no longer matters after a successful second pass.
                    folded.extend(f.parents.iter().map(|p| p.to_string()));
                    accepted_pass2.push(f);
                } else {
                    sibling_notes.insert(
                        parent_of(f.parents[0]),
                        format!(
                            "Cannot fold into {}: the served headers would change.",
                            f.pattern
                        ),
                    );
                }
            },
        );
        apply_accepted_folds_to_text(result, &accepted_pass2);
        sibling_notes.into_values().collect()
    }
    let mut left: Vec<(String, Folder)> = folders
        .into_iter()
        .filter(|(d, f)| f.rules >= 2 && !f.notes.is_empty() && !folded.contains(d))
        .collect();
    left.sort_by(|a, b| b.1.rules.cmp(&a.1.rules).then_with(|| a.0.cmp(&b.0)));
    let mut why: Vec<_> = left
        .into_iter()
        .map(|(parent, f)| {
            let notes: Vec<String> = f
                .notes
                .iter()
                .map(|(what, urls)| {
                    let named = urls
                        .iter()
                        .take(UNFOLDED_NAMED)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ");
                    let more = urls.len().saturating_sub(UNFOLDED_NAMED);
                    match (urls.len(), more) {
                        // Said of the folder, not of a page
                        (1, _) if urls[0].is_empty() => what.clone(),
                        (1, _) => format!("{named} {what}"),
                        (_, 0) => format!("{named}: each {what}"),
                        _ => format!("{named} and {more} more: each {what}"),
                    }
                })
                .collect();
            format!(
                "The {} page rules under {parent} were not folded into {parent}:p/. {}.",
                f.rules,
                notes.join("; ")
            )
        })
        .collect();
    why.extend(sibling_notes);
    (result, why)
}

/// Removes rules whose URL line is in `urls` from `text` (split by [`header_blocks`]; `#` lines are kept).
fn remove_blocks(text: &str, urls: &HashSet<&str>) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut drop = vec![false; lines.len()];
    for b in header_blocks(text)
        .into_iter()
        .filter(|b| urls.contains(b.url.as_str()))
    {
        for i in b.lines {
            if !lines[i].trim_start().starts_with('#') {
                drop[i] = true;
            }
        }
    }
    lines
        .iter()
        .zip(&drop)
        .filter(|(_, d)| !**d)
        .map(|(l, _)| *l)
        .collect()
}

/// Splits `_headers` into rules (URL line and list of headers to add). Split by [`header_blocks`] (same as Wrangler).
/// URLs are kept as written (not normalized). For the headers actually attached, see [`served_rules`].
pub fn parse_headers(text: &str) -> Vec<Rule> {
    header_blocks(text)
        .into_iter()
        .map(|b| (b.url, b.set))
        .collect()
}

/// Writes rules in `_headers` syntax.
pub fn format_rule(url: &str, headers: &[(String, String)]) -> String {
    let mut s = format!("{url}\n");
    for (k, v) in headers {
        s.push_str(&format!("  {k}: {v}\n"));
    }
    s
}

/// `_headers` (its text, empty for none) with `X-Robots-Tag: noindex` for every public file, for a Worker Preview, and
/// whether every file has it. It goes into a rule for `/*` before the other rules, so that it stands first when a header
/// of the site's own is joined to it. Of two rules for one URL the later one is used, so a site's own `/*` gets the line
/// in place of a rule beside it. Without room for one more rule, each rule gets the line, and a file that no rule is for
/// has none.
pub fn noindex_headers(text: &str) -> (String, bool) {
    const NOINDEX: &str = "  X-Robots-Tag: noindex";
    let blocks: Vec<HeaderBlock> = header_blocks(text)
        .into_iter()
        .filter(|b| b.key.is_some())
        .collect();
    let all = blocks.iter().rev().find(|b| b.key.as_deref() == Some("/*"));
    let after: Vec<usize> = match all {
        Some(all) => vec![all.lines.start],
        None if blocks.len() < HEADERS_MAX_RULES => {
            return (format!("/*\n{NOINDEX}\n\n{text}"), true);
        }
        None => blocks.iter().map(|b| b.lines.start).collect(),
    };
    let mut lines = Vec::new();
    for (i, line) in text.lines().enumerate() {
        lines.push(line);
        if after.contains(&i) {
            lines.push(NOINDEX);
        }
    }
    (lines.join("\n") + "\n", all.is_some())
}

/// Overall limits on `_headers` (2,000 characters per line, 100 rules).
pub fn headers_problems(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        // Accept LF and CRLF. Reject separators whose interpretation differs between parsers.
        if line.contains(['\r', '\u{85}', '\u{2028}', '\u{2029}', '\u{feff}']) {
            out.push(format!(
                "line {} of _headers contains ambiguous whitespace or a line separator",
                i + 1
            ));
        }
        if line.chars().count() > HEADERS_MAX_LINE {
            out.push(format!(
                "line {} of _headers is {} characters long (the limit is {HEADERS_MAX_LINE})",
                i + 1,
                line.chars().count()
            ));
        }
    }
    let n = parse_headers(text).len();
    if n > HEADERS_MAX_RULES {
        out.push(format!(
            "_headers has {n} rules (the limit is {HEADERS_MAX_RULES})"
        ));
    }
    out
}

/// Checks the final HTML actually served. `url` is the URL that returns this page, `rules` are the headers actually attached to this URL ([`served_rules`];
/// if the same URL appears more than once, every one is checked). With multiple CSPs (joined with `, `), every policy is checked.
/// `exists` tells whether a file exists at a relative path in the public directory (`guide/a/index.html` etc.).
/// - There is a rule for exactly `url`, and it attaches `content-security-policy`
/// - The hashes of executed `<script>` (no `src`, JavaScript type) and `<style>` contents in the page are in the CSP `script-src` and `style-src`
/// - Same-site files referenced by `<script src>`, `<link href>`, `<img src>`, `<source src>` and image candidates in `srcset` exist. References are resolved against the page URL
///   (`../` is allowed; it never goes outside the site and stops at `/`) and mapped to what Static Assets serves (the file, `.html`, `index.html`)
///
/// Handles the HTML forms listed here, such as tag and attribute name case and quoting (names are case-insensitive, quotes are `"`, `'`, or none, comments are not read,
/// the content of `<script>`, `<style>`, `<textarea>`, `<title>` is not read as tags, character references in attribute values are decoded, the first of duplicate attributes wins).
pub fn check_page(
    url: &str,
    html: &str,
    rules: &[Rule],
    exists: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let mut out = Vec::new();
    let served: Vec<&Rule> = rules.iter().filter(|(u, _)| u == url).collect();
    let policies: Vec<Vec<String>> = served
        .iter()
        .map(|(_, h)| {
            h.iter()
                .filter(|(k, _)| k == "content-security-policy")
                .flat_map(|(_, v)| v.split(',').map(|p| p.trim().to_string()))
                .filter(|p| !p.is_empty())
                .collect()
        })
        .collect();
    if served.is_empty() || policies.iter().any(|p| p.is_empty()) {
        out.push(format!("{url}: no content-security-policy is applied to this URL by _headers (there is no rule for it, or another rule removes it)"));
        return out;
    }
    // For each policy, the directive that actually applies to the element (for `<script>`, the first of script-src-elem → script-src → default-src; for `<style>`,
    // style-src-elem → style-src → default-src). A policy with none of them does not restrict that element (e.g. only frame-ancestors)
    let directive = |csp: &str, names: [&str; 3]| -> Option<Vec<String>> {
        let ds: Vec<Vec<&str>> = csp
            .split(';')
            .map(|d| d.split_whitespace().collect::<Vec<_>>())
            .collect();
        names
            .iter()
            .find_map(|name| {
                ds.iter()
                    .find(|d| d.first().is_some_and(|n| n.eq_ignore_ascii_case(name)))
            })
            .map(|d| d[1..].iter().map(|s| s.to_string()).collect())
    };
    // For each response (host case), per policy (allowlist applying to <script>, allowlist applying to <style>). None means the element is not restricted.
    // Responses are checked separately (policies from different hosts' responses are not mixed. 2026-11-23. Review of 2b775c4)
    type Allowed = Option<Vec<String>>;
    let responses: Vec<Vec<(Allowed, Allowed)>> = policies
        .iter()
        .map(|ps| {
            ps.iter()
                .map(|p| {
                    (
                        directive(p, ["script-src-elem", "script-src", "default-src"]),
                        directive(p, ["style-src-elem", "style-src", "default-src"]),
                    )
                })
                .collect()
        })
        .collect();
    let _ = scan_filtered(html, &["script", "style", "img", "source", "link"], |el| {
        let tag = if el.name.eq_ignore_ascii_case("script") {
            "script"
        } else if el.name.eq_ignore_ascii_case("style") {
            "style"
        } else if el.name.eq_ignore_ascii_case("img") {
            "img"
        } else if el.name.eq_ignore_ascii_case("source") {
            "source"
        } else {
            "link"
        };
        let src = if matches!(tag, "script" | "img" | "source") {
            el.attr("src")
        } else {
            None
        };
        let inline = match tag {
            "script" if src.is_none() && executable_script(el.attr("type").as_deref()) => {
                Some(("script-src", true))
            }
            "style" => Some(("style-src", false)),
            _ => None,
        };
        if let (Some((dir, script)), Some(content)) = (inline, el.content) {
            let hash = format!(
                "'sha256-{}'",
                crate::base64(&crate::sha256(content.as_bytes()))
            );
            // For every response: at least one policy restricts it, and every such policy allows the hash
            // (inline content that no policy restricts is also rejected. Hermet's CSP allows by hash)
            let refused = responses.iter().any(|lists| {
                let applied: Vec<&Vec<String>> = lists
                    .iter()
                    .filter_map(|(scripts, styles)| {
                        if script {
                            scripts.as_ref()
                        } else {
                            styles.as_ref()
                        }
                    })
                    .collect();
                applied.is_empty() || applied.iter().any(|allowed| !allowed.contains(&hash))
            });
            if refused {
                let head: String = content.chars().take(40).collect();
                out.push(format!("{url}: the content of <{tag}> is not covered by a hash in the CSP {dir} ({head:?}…)"));
            }
        }
        let mut check = |name: &str, value: &str| {
            if let Some(rel) = resolve(url, value) {
                if !servable(&rel, exists) {
                    out.push(format!("{url}: <{tag} {name}=\"{value}\"> refers to a file that does not exist (/{rel})"));
                }
            }
        };
        match tag {
            "script" | "img" | "source" => {
                if let Some(value) = src.as_deref() {
                    check("src", value);
                }
            }
            "link" => {
                if let Some(value) = el.attr("href") {
                    check("href", &value);
                }
            }
            _ => {}
        }
        if matches!(tag, "img" | "source") {
            if let Some(list) = el.attr("srcset") {
                for candidate in srcset_urls(&list) {
                    check("srcset", candidate);
                }
            }
        }
        ControlFlow::<()>::Continue(())
    });
    out
}

/// Read candidate URLs without interpreting density or width descriptors. A comma may
/// be part of a URL (including a data URL). Only trailing commas or commas after
/// descriptors separate candidates. Keep commas inside parenthesized descriptors.
pub fn srcset_urls(mut remaining: &str) -> impl Iterator<Item = &str> {
    let space = |c: char| c.is_ascii_whitespace();
    std::iter::from_fn(move || {
        remaining = remaining.trim_start_matches(|c| c == ',' || space(c));
        if remaining.is_empty() {
            return None;
        }
        let end = remaining.find(space).unwrap_or(remaining.len());
        let (token, rest) = remaining.split_at(end);
        remaining = rest;
        if !token.ends_with(',') {
            let mut parens = false;
            let separator = rest.find(|c| {
                match c {
                    '(' => parens = true,
                    ')' => parens = false,
                    _ => {}
                }
                c == ',' && !parens
            });
            remaining = separator.map_or("", |at| &rest[at + 1..]);
        }
        Some(token.trim_end_matches(','))
    })
}

/// Whether a `<script>` is executed (no `type`, or a JavaScript MIME type, or `module`). Anything else (`application/json` etc.) is data and not subject to CSP.
fn executable_script(ty: Option<&str>) -> bool {
    let Some(t) = ty.map(|t| t.trim().to_ascii_lowercase()) else {
        return true;
    };
    let essence = t.split(';').next().unwrap_or("").trim().to_string();
    t.is_empty()
        || t == "module"
        || [
            "text/javascript",
            "application/javascript",
            "application/ecmascript",
            "text/ecmascript",
            "application/x-javascript",
            "text/jscript",
            "text/livescript",
            "text/x-javascript",
            "text/x-ecmascript",
            "text/javascript1.0",
            "text/javascript1.1",
            "text/javascript1.2",
            "text/javascript1.3",
            "text/javascript1.4",
            "text/javascript1.5",
        ]
        .contains(&essence.as_str())
}

/// Whether Static Assets can serve something for `rel` in the public directory (the file itself, the URL without `.html`, or a folder with `index.html`).
fn servable(rel: &str, exists: &dyn Fn(&str) -> bool) -> bool {
    if rel.is_empty() || rel.ends_with('/') {
        return exists(&format!("{rel}index.html"));
    }
    exists(rel) || exists(&format!("{rel}.html")) || exists(&format!("{rel}/index.html"))
}

/// Resolves a reference against the page URL and turns it into a relative path in the public directory.
/// `None` for anything that is not a same-site file (a URL with a scheme, a URL starting with `//`, or only `#` or `?`).
pub fn resolve(page: &str, value: &str) -> Option<String> {
    // Trim surrounding whitespace, remove tabs and newlines inside, and read \ as / (how browsers read http and https)
    let v: String = value
        .trim_matches(|c: char| c.is_ascii_whitespace() || c.is_ascii_control())
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .map(|c| if c == '\\' { '/' } else { c })
        .collect();
    let path = v.split(['#', '?']).next().unwrap_or("");
    if path.is_empty() || path.starts_with("//") {
        return None;
    }
    let scheme = path.find(':').is_some_and(|i| {
        i > 0
            && path[..i]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
            && path.as_bytes()[0].is_ascii_alphabetic()
    });
    if scheme {
        return None;
    }
    let joined = if path.starts_with('/') {
        path.to_string()
    } else {
        format!(
            "{}{path}",
            &page[..page.rfind('/').map(|i| i + 1).unwrap_or(0)]
        )
    };
    // Collapse . and .. segments (never going above /)
    let mut segs: Vec<&str> = Vec::new();
    let parts: Vec<&str> = joined.split('/').skip(1).collect();
    for (i, seg) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        match *seg {
            "." | "%2e" | "%2E" => {
                if last {
                    segs.push("");
                }
            }
            ".." | ".%2e" | ".%2E" | "%2e." | "%2E." | "%2e%2e" | "%2E%2E" | "%2e%2E"
            | "%2E%2e" => {
                segs.pop();
                if last {
                    segs.push("");
                }
            }
            s => segs.push(s),
        }
    }
    Some(percent_decode(&segs.join("/")))
}

pub(crate) fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                // URL segments have already been resolved. Decoding must not create new path separators.
                let byte = (h * 16 + l) as u8;
                if matches!(byte, b'/' | b'\\') {
                    out.extend_from_slice(&b[i..i + 3]);
                } else {
                    out.push(byte);
                }
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A collected start tag. The name is lowercase, and attribute values have character references decoded.
#[derive(Debug, PartialEq)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    /// The content of `<script>`, `<style>`, `<textarea>`, `<title>`, etc. (the part not read as tags)
    pub content: Option<String>,
}

/// A borrowed HTML start tag yielded by [`scan_filtered`].
///
/// `name` is the raw tag name slice from the input (preserving original ASCII case).
/// Attributes are parsed lazily from the input slice; [`ScannedElement::attr`] performs
/// ASCII case-insensitive lookup with first-attribute-wins deduplication and lazy
/// character-reference decoding into [`Cow`].
#[derive(Debug, Clone, Copy)]
pub struct ScannedElement<'a> {
    pub name: &'a str,
    raw_attrs: &'a str,
    /// The borrowed content of `<script>`, `<style>`, `<textarea>`, `<title>`, etc. (the part not read as tags)
    pub content: Option<&'a str>,
}

/// Iterator over raw `(name, value)` attribute slices of a [`ScannedElement`] in source order,
/// before deduplication or character-reference decoding.
#[derive(Debug, Clone)]
pub struct RawAttrs<'a> {
    raw: &'a str,
    pos: usize,
}

impl<'a> Iterator for RawAttrs<'a> {
    type Item = (&'a str, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        next_attr(self.raw, &mut self.pos)
    }
}

impl<'a> ScannedElement<'a> {
    /// Iterates raw `(name, value)` attribute slices in source order.
    pub fn raw_attrs(&self) -> RawAttrs<'a> {
        RawAttrs {
            raw: self.raw_attrs,
            pos: 0,
        }
    }

    /// Returns the decoded value of the first attribute whose name matches `name` ASCII
    /// case-insensitively. Borrows directly from the input when the value contains no `&`.
    pub fn attr(&self, name: &str) -> Option<Cow<'a, str>> {
        self.raw_attrs()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| decode_refs_cow(v))
    }

    /// Returns whether an attribute matching `name` ASCII case-insensitively is present.
    pub fn has_attr(&self, name: &str) -> bool {
        self.raw_attrs().any(|(k, _)| k.eq_ignore_ascii_case(name))
    }
}

/// Elements whose content is not read as tags. Content runs up to the end tag.
const RAW_TEXT: [&str; 8] = [
    "script", "style", "textarea", "title", "xmp", "iframe", "noembed", "noframes",
];

fn raw_text_name(raw_name: &str) -> Option<&'static [u8]> {
    RAW_TEXT
        .iter()
        .find(|&&t| raw_name.eq_ignore_ascii_case(t))
        .map(|t| t.as_bytes())
}

/// Finds the first `</{lower_name}` (ASCII case-insensitive) at or after `i` where the name ends
/// with whitespace, `/`, `>`, or EOF.
fn find_end_tag_ci_or_eof(html: &str, lower_name: &[u8], mut i: usize) -> Option<usize> {
    let b = html.as_bytes();
    let pat_len = 2 + lower_name.len();
    while i + pat_len <= b.len() {
        let rel = html[i..].find('<')?;
        let pos = i + rel;
        if pos + pat_len > b.len() {
            return None;
        }
        if b[pos + 1] == b'/'
            && b[pos + 2..pos + pat_len].eq_ignore_ascii_case(lower_name)
            && b.get(pos + pat_len)
                .is_none_or(|x| matches!(x, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'/' | b'>'))
        {
            return Some(pos);
        }
        i = pos + 1;
    }
    None
}

/// Advances `j` past one attribute in `html`, returning `Some((name, raw_value))` or `None` at `>` / EOF.
fn next_attr<'a>(html: &'a str, j: &mut usize) -> Option<(&'a str, &'a str)> {
    let b = html.as_bytes();
    while *j < b.len() && matches!(b[*j], b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'/') {
        *j += 1;
    }
    if *j >= b.len() || b[*j] == b'>' {
        return None;
    }
    let ns = *j;
    *j += 1; // the first character of an attribute name may be =
    while *j < b.len()
        && !matches!(
            b[*j],
            b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'/' | b'>' | b'='
        )
    {
        *j += 1;
    }
    let aname = &html[ns..*j];
    while *j < b.len() && matches!(b[*j], b' ' | b'\t' | b'\n' | b'\x0c' | b'\r') {
        *j += 1;
    }
    let value = if *j < b.len() && b[*j] == b'=' {
        *j += 1;
        while *j < b.len() && matches!(b[*j], b' ' | b'\t' | b'\n' | b'\x0c' | b'\r') {
            *j += 1;
        }
        if *j < b.len() && (b[*j] == b'"' || b[*j] == b'\'') {
            let q = b[*j];
            let vs = *j + 1;
            let ve = html[vs..]
                .find(q as char)
                .map(|e| vs + e)
                .unwrap_or(html.len());
            *j = (ve + 1).min(html.len());
            &html[vs..ve]
        } else {
            let vs = *j;
            while *j < b.len() && !matches!(b[*j], b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'>') {
                *j += 1;
            }
            &html[vs..*j]
        }
    } else {
        ""
    };
    Some((aname, value))
}

/// A tag [`scan_tags`] reads.
pub(crate) enum Tag<'a> {
    Start(ScannedElement<'a>),
    /// The name of an end tag, as written. Not given for the end tag of an element whose content is text (`</script>`)
    End(&'a str),
}

fn scan_core<'a, B>(
    html: &'a str,
    filter: Option<&[&str]>,
    mut visit: impl FnMut(ScannedElement<'a>) -> ControlFlow<B>,
) -> ControlFlow<B> {
    scan_tags(html, filter, |tag| match tag {
        Tag::Start(el) => visit(el),
        Tag::End(_) => ControlFlow::Continue(()),
    })
}

/// The start tags of `html` (with `filter`, those of the names in it) and every end tag, in the order they are written.
pub(crate) fn scan_tags<'a, B>(
    html: &'a str,
    filter: Option<&[&str]>,
    mut visit: impl FnMut(Tag<'a>) -> ControlFlow<B>,
) -> ControlFlow<B> {
    let b = html.as_bytes();
    let mut i = 0;
    while let Some(off) = html[i..].find('<') {
        let at = i + off;
        let rest = &html[at..];
        if rest.starts_with("<!--") {
            // Comment (<!--> and <!---> close immediately)
            i = if rest.starts_with("<!-->") {
                at + 5
            } else if rest.starts_with("<!--->") {
                at + 6
            } else {
                rest[4..]
                    .find("-->")
                    .map(|e| at + 4 + e + 3)
                    .unwrap_or(html.len())
            };
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") || rest.starts_with("</") {
            // Doctype, processing instruction (browsers read it as a comment), end tag: skip to >
            i = rest.find('>').map(|e| at + e + 1).unwrap_or(html.len());
            if b.get(at + 1) == Some(&b'/') {
                let name = html[at + 2..i]
                    .split(|c: char| matches!(c, ' ' | '\t' | '\n' | '\x0c' | '\r' | '/' | '>'))
                    .next()
                    .unwrap_or("");
                if let ControlFlow::Break(val) = visit(Tag::End(name)) {
                    return ControlFlow::Break(val);
                }
            }
            continue;
        }
        if !b.get(at + 1).is_some_and(|c| c.is_ascii_alphabetic()) {
            i = at + 1;
            continue;
        }
        // Tag name
        let mut j = at + 1;
        while j < b.len() && !matches!(b[j], b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'/' | b'>') {
            j += 1;
        }
        let raw_name = &html[at + 1..j];
        let matched = match filter {
            None => true,
            Some(tags) => tags.iter().any(|t| raw_name.eq_ignore_ascii_case(t)),
        };
        // Advance past attributes using the exact tokenization rules
        let attrs_start = j;
        while next_attr(html, &mut j).is_some() {}
        let attrs_end = j;
        let tag_end = (j + 1).min(html.len());
        let mut content = None;
        i = tag_end;
        if let Some(raw_tag) = raw_text_name(raw_name) {
            // Content runs until the end tag </name followed by whitespace, /, or > (case-insensitive)
            let end = find_end_tag_ci_or_eof(html, raw_tag, tag_end).unwrap_or(html.len());
            content = Some(&html[tag_end..end]);
            i = end;
        }
        if matched {
            let el = ScannedElement {
                name: raw_name,
                raw_attrs: &html[attrs_start..attrs_end],
                content,
            };
            if let ControlFlow::Break(val) = visit(Tag::Start(el)) {
                return ControlFlow::Break(val);
            }
        }
    }
    ControlFlow::Continue(())
}

/// Streams borrowed HTML start tags matching any lowercase ASCII tag name in `tags`,
/// invoking `visit` for each match with early-stop support via [`ControlFlow`].
///
/// Non-matching tags (including their attributes and any `RAW_TEXT` bodies) are skipped
/// using the exact tokenization rules of [`scan`] without heap allocation.
pub fn scan_filtered<'a, B>(
    html: &'a str,
    tags: &[&str],
    visit: impl FnMut(ScannedElement<'a>) -> ControlFlow<B>,
) -> ControlFlow<B> {
    scan_core(html, Some(tags), visit)
}

/// Collects HTML start tags. Supported forms are as described for `check_page` (not the same as full HTML parsing).
pub fn scan(html: &str) -> Vec<Element> {
    let mut out = Vec::new();
    let _ = scan_core(html, None, |el| {
        let name = el.name.to_ascii_lowercase();
        let mut attrs: Vec<(String, String)> = Vec::new();
        for (aname, raw_value) in el.raw_attrs() {
            if !attrs.iter().any(|(k, _)| k.eq_ignore_ascii_case(aname)) {
                attrs.push((aname.to_ascii_lowercase(), decode_refs(raw_value)));
            }
        }
        let content = el.content.map(str::to_string);
        out.push(Element {
            name,
            attrs,
            content,
        });
        ControlFlow::<()>::Continue(())
    });
    out
}

/// Decodes character references in attribute values into a `Cow`, borrowing directly when no `&` appears.
pub(crate) fn decode_refs_cow(v: &str) -> Cow<'_, str> {
    if !v.contains('&') {
        return Cow::Borrowed(v);
    }
    Cow::Owned(decode_refs_alloc(v))
}

/// Whether an attribute value may hold a character reference that [`decode_refs`] leaves as written and a browser
/// decodes: a name it does not know (`&eacute;`), or one without its `;`. `&b=` in a query is not one.
pub(crate) fn has_unread_ref(v: &str) -> bool {
    v.match_indices('&').any(|(at, _)| {
        let tail = &v[at + 1..];
        let len = tail
            .bytes()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == b'#')
            .count();
        let next = tail.as_bytes().get(len);
        len > 0
            && next != Some(&b'=')
            && (next != Some(&b';')
                || decode_refs(&v[at..at + len + 2]).starts_with('&') && &tail[..len] != "amp")
    })
}

/// Decodes character references in attribute values (numeric ones and commonly used named ones). Unknown names are left as is.
pub(crate) fn decode_refs(v: &str) -> String {
    if !v.contains('&') {
        return v.to_string();
    }
    decode_refs_alloc(v)
}

fn decode_refs_alloc(v: &str) -> String {
    let mut out = String::new();
    let mut rest = v;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let semi = tail.find(';').filter(|&e| e <= 12);
        let decoded = semi.and_then(|e| {
            let body = &tail[1..e];
            let c = if let Some(n) = body.strip_prefix("#x").or_else(|| body.strip_prefix("#X")) {
                u32::from_str_radix(n, 16).ok().and_then(char::from_u32)
            } else if let Some(n) = body.strip_prefix('#') {
                n.parse::<u32>().ok().and_then(char::from_u32)
            } else {
                match body {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some('\u{a0}'),
                    _ => None,
                }
            };
            c.map(|c| (c, e + 1))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &tail[len..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Preview's public files: noindex for all of them, with the site's own rules kept.
    #[test]
    fn a_preview_keeps_the_rules_and_adds_noindex() {
        let set = |text: &str| -> Vec<(String, String)> {
            header_blocks(text)
                .iter()
                .filter(|b| b.key.is_some())
                .map(|b| {
                    let robots = b.set.iter().find(|(k, _)| k == "x-robots-tag");
                    (
                        b.url.clone(),
                        robots.map(|(_, v)| v.clone()).unwrap_or_default(),
                    )
                })
                .collect()
        };
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(noindex_headers("").0, "/*\n  X-Robots-Tag: noindex\n\n");
        let (text, all) = noindex_headers("/a\n  X-Robots-Tag: googlebot: nofollow\n");
        assert!(all);
        assert_eq!(
            set(&text),
            [pair("/*", "noindex"), pair("/a", "googlebot: nofollow")]
        );
        // The last of two rules for one URL is the one that is used
        let (text, all) = noindex_headers("/*\r\n  A: 1\r\n/a\r\n  B: 2\r\n/*\r\n  C: 3");
        assert!(all);
        assert_eq!(
            set(&text),
            [pair("/*", ""), pair("/a", ""), pair("/*", "noindex")]
        );
        let rules = |n: usize| -> String { (0..n).map(|i| format!("/{i}\n  A: 1\n")).collect() };
        let (text, all) = noindex_headers(&rules(99));
        assert!(all && headers_problems(&text).is_empty());
        assert_eq!(set(&text).len(), 100);
        let (text, all) = noindex_headers(&rules(100));
        assert!(!all && headers_problems(&text).is_empty());
        assert!(set(&text).iter().all(|(_, v)| v == "noindex"));
    }

    /// The SVG rule (2026-11-23): /*.svg matches .svg at any depth and no other kind
    #[test]
    fn svg_rule_matches_every_svg_and_nothing_else() {
        for (path, hit) in [
            ("/favicon.svg", true),
            ("/deep/dir/logo.svg", true),
            ("/static/a.1f2e.svg", true),
            ("/note.txt", false),
            ("/deep/dir/svg.txt", false),
            ("/page/", false),
            ("/a.svgz", false),
        ] {
            assert_eq!(rule_matches(SVG_RULE_URL, path), hit, "{path}");
        }
        assert!(
            rule_matches("/static/*", "/static/img/a.png")
                && rule_matches("/guide/:part/", "/guide/x/")
                && !rule_matches("/guide/:part/", "/guide/x/y/")
        );
        assert!(!rule_matches("https://example.com/*.svg", "/a.svg"));
    }

    #[test]
    fn svg_needs_the_csp_and_nosniff() {
        let ok = svg_rule();
        assert_eq!(svg_problem("/favicon.svg", &ok), None);
        // Passes even if other rules add a different CSP or headers on top (it only gets stricter)
        let more = format!("{ok}/favicon.svg\n  Content-Security-Policy: default-src 'self'\n/static/*\n  Cache-Control: public\n");
        assert_eq!(svg_problem("/favicon.svg", &more), None);
        // No rule, a different CSP, no nosniff, or removed
        assert!(svg_problem("/favicon.svg", "").unwrap().contains("/*.svg"));
        assert!(svg_problem("/icons/A.SVG", &ok)
            .unwrap()
            .contains("lowercase"));
        assert!(svg_problem("/favicon.svg", "/*.svg\n  Content-Security-Policy: default-src 'none'\n  X-Content-Type-Options: nosniff\n").is_some());
        assert!(svg_problem(
            "/favicon.svg",
            &format!("/*.svg\n  Content-Security-Policy: {SVG_CSP}\n")
        )
        .is_some());
        for name in ["Content-Security-Policy", "x-content-type-options"] {
            let detached = format!("{ok}/favicon.svg\n  ! {name}\n");
            assert!(
                svg_problem("/favicon.svg", &detached)
                    .unwrap()
                    .contains("removes"),
                "{name}"
            );
            assert_eq!(svg_problem("/other.svg", &detached), None);
        }
    }

    /// `_headers` is read with or without indentation, as Wrangler does (2026-11-23. Review of 7f008c2)
    #[test]
    fn svg_detach_is_found_with_or_without_indent() {
        let ok = svg_rule();
        for line in [
            "  ! Content-Security-Policy",
            "! Content-Security-Policy",
            "\t!Content-Security-Policy",
            "!   X-Content-Type-Options  ",
            "! content-security-policy:",
        ] {
            let detached = format!("{ok}/favicon.svg\n{line}\n");
            assert!(
                svg_problem("/favicon.svg", &detached)
                    .unwrap()
                    .contains("removes"),
                "{line:?}"
            );
            assert_eq!(svg_problem("/other.svg", &detached), None, "{line:?}");
        }
        // A rule written entirely without indentation is also read as adding headers
        let flat = format!(
            "/*.svg\nContent-Security-Policy: {SVG_CSP}\nX-Content-Type-Options: nosniff\n"
        );
        assert_eq!(svg_problem("/deep/a.svg", &flat), None);
        assert_eq!(parse_headers(&flat).len(), 1);
        // An indented URL line is also read as a URL
        assert_eq!(parse_headers("  /a/\n  X-A: 1\n").len(), 1);
    }

    /// A removal in a rule with a host (https://host/path) is not missed (2026-11-23. Review of 7f008c2)
    #[test]
    fn svg_detach_by_host_rule_is_found() {
        let ok = svg_rule();
        for url in [
            "https://example.workers.dev/favicon.svg",
            "https://:sub.example.com/*",
            "https://example.com/*.svg",
            "https://example.com/x/../favicon.svg?v=1",
        ] {
            let detached = format!("{ok}{url}\n  ! Content-Security-Policy\n");
            assert!(
                svg_problem("/favicon.svg", &detached)
                    .unwrap()
                    .contains("removes"),
                "{url}"
            );
        }
        assert_eq!(
            svg_problem(
                "/icons/a.svg",
                &format!("{ok}https://example.com/favicon.svg\n  ! Content-Security-Policy\n")
            ),
            None
        );
        // A host-only rule matches only when the path is / (Wrangler makes it /)
        assert_eq!(
            svg_problem(
                "/favicon.svg",
                &format!("{ok}https://example.com\n  ! Content-Security-Policy\n")
            ),
            None
        );
        // Adding only in a rule with a host does not count as adding (the page may be opened on another host)
        let host_only = format!("https://example.com/*.svg\n  Content-Security-Policy: {SVG_CSP}\n  X-Content-Type-Options: nosniff\n");
        assert!(svg_problem("/favicon.svg", &host_only).is_some());
    }

    /// Checks with the headers Wrangler and Cloudflare actually attach (2026-11-23. Review of 60269b5). Expected values are the results of running Wrangler 4.162.0's
    /// parseHeaders and miniflare's asset-worker as is (SVG at the root and deep in the tree were also checked against wrangler dev responses).
    /// Only one difference: an SVG matched by a removal line is rejected even if a later rule adds it back (so the check is not loosened).
    #[test]
    fn svg_check_follows_what_wrangler_serves() {
        let ok = svg_rule();
        let own = |url: &str| {
            format!(
                "{url}\n  Content-Security-Policy: {SVG_CSP}\n  X-Content-Type-Options: nosniff\n"
            )
        };
        let cases: Vec<(&str, String, &str, bool)> = vec![
            ("two wildcards (the whole rule is dropped)", own("/**.svg"), "/a.svg", false),
            ("two :name with the same name (dropped when serving)", own("/:a/:a.svg"), "/x/x.svg", false),
            ("both * and :splat", own("/:splat/*.svg"), "/x/y.svg", false),
            (":name and * can be used", own("/:dir/*.svg"), "/x/y.svg", true),
            ("replaced by a rule that differs only after ?", format!("{ok}/*.svg?version=1\n  Cache-Control: no-store\n"), "/a.svg", false),
            ("replaced by a rule that differs only after #", format!("{ok}/*.svg#x\n  Cache-Control: no-store\n"), "/a.svg", false),
            ("replaced by a rule with the same URL after collapsing ..", format!("{ok}/x/../*.svg\n  Cache-Control: no-store\n"), "/a.svg", false),
            ("matches by the normalized URL even with ?", own("/*.svg?v=1"), "/a.svg", true),
            ("a rule with no usable lines does not replace", format!("{ok}/*.svg?v=1\n  X-Bad header: 1\n"), "/a.svg", true),
            ("an earlier rule adds X-Content-Type-Options with another value", format!("/*\n  X-Content-Type-Options: foo\n{ok}"), "/a.svg", false),
            // Production does not necessarily apply rules in the order written (2026-11-23). To work whichever value comes first, pass only when all are nosniff
            ("a later rule adding another value is also rejected (in production, which comes first is not fixed)", format!("{ok}/*\n  X-Content-Type-Options: foo\n"), "/a.svg", false),
            ("another rule adding the same nosniff is fine", format!("{ok}/*\n  X-Content-Type-Options: nosniff\n"), "/a.svg", true),
            ("a header line whose value is https:// becomes an invalid URL line, and the following ! is not used", format!("{ok}/a.svg\n  X-A: 1\n  Access-Control-Allow-Origin:https://example.com\n  ! Content-Security-Policy\n"), "/a.svg", true),
            ("http:// rules are dropped", format!("{ok}http://example.com/*\n  ! Content-Security-Policy\n"), "/a.svg", true),
            ("rules for a host with a port are dropped", format!("{ok}https://example.com:8443/*\n  ! Content-Security-Policy\n"), "/a.svg", true),
            ("header lines before the first URL are not used", format!("X-Content-Type-Options: foo\n{ok}"), "/a.svg", true),
            ("no indentation at all", format!("/*.svg\nContent-Security-Policy: {SVG_CSP}\nX-Content-Type-Options: nosniff\n"), "/d/a.svg", true),
            ("a path with a space is matched after percent-encoding", own("/a b/*.svg"), "/a b/c.svg", true),
            ("rejected even if added back after removal (only Hermet is this strict)", format!("/a.svg\n  ! Content-Security-Policy\n{ok}"), "/a.svg", false),
        ];
        for (name, text, path, want) in cases {
            assert_eq!(svg_problem(path, &text).is_none(), want, "{name}\n{text}");
        }
    }

    /// Wrangler's URL normalization (expected values are Node 26's new URL("//" + path, "relative://").pathname)
    #[test]
    fn header_line_boundaries_are_unambiguous() {
        assert!(headers_problems("/\r\n  X-Test: yes\r\n").is_empty());
        for c in ['\r', '\u{85}', '\u{2028}', '\u{2029}', '\u{feff}'] {
            assert!(!headers_problems(&format!("/\n  X-Test: one{c}two")).is_empty());
        }
    }

    #[test]
    fn rule_urls_are_normalized_like_wrangler() {
        for (input, want) in [
            ("/a^b", "/a%5Eb"),
            ("/a b", "/a%20b"),
            ("/a\"b", "/a%22b"),
            ("/a<b>", "/a%3Cb%3E"),
            ("/a`b", "/a%60b"),
            ("/a{b}", "/a%7Bb%7D"),
            ("/a|b", "/a|b"),
            ("/a\\b", "/a\\b"),
            ("/日本.svg", "/%E6%97%A5%E6%9C%AC.svg"),
            ("/a/../b", "/b"),
            ("/a/./b", "/a/b"),
            ("/a/%2e%2e/b", "/b"),
            ("/a/.%2E/b", "/b"),
            ("/a/..", "/"),
            ("/a/.", "/a/"),
            ("//x", "//x"),
            ("/a?q#h", "/a"),
            ("/a#h?q", "/a"),
            ("/a%41", "/a%41"),
            ("/a\tb", "/ab"),
            ("/..", "/"),
            ("/", "/"),
        ] {
            assert_eq!(normalize_path(input), want, "{input:?}");
        }
        assert_eq!(
            rule_key("https:///example.com/a/../b?x").as_deref(),
            Some("https://example.com/b")
        );
        assert_eq!(
            rule_key("https://example.com").as_deref(),
            Some("https://example.com/")
        );
        assert_eq!(rule_key("https://example.com:8443/a"), None);
        assert_eq!(rule_key("http://example.com/a"), None);
        assert_eq!(rule_key("/a/*/b/*"), None);
    }

    #[test]
    fn responsive_images_check_local_candidates_including_the_small_source() {
        let rules = served_rules(
            "/a/\n  Content-Security-Policy: default-src 'none'\n",
            &["/a/".to_string()],
        );
        let page = r#"<!doctype html><picture><source media="(max-width: 420px)" srcset="/images/nope.svg"><img src="/wide.svg" alt=""></picture>"#;
        let problems = check_page("/a/", page, &rules, &|file| file == "wide.svg");
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("srcset") && problems[0].contains("images/nope.svg"),
            "{problems:?}"
        );
        assert!(check_page("/a/", page, &rules, &|_| true).is_empty());
        assert_eq!(
            srcset_urls(" /foo,bar.png, /b.png 2x, /c.png 3x").collect::<Vec<_>>(),
            ["/foo,bar.png", "/b.png", "/c.png"]
        );
        let mixed = r#"<!doctype html><img src="/wide.svg" srcset="data:image/png;base64,AAAA 1x, ../medium.png?v=2 2x, https://example.com/a.png 3x, /large.png 4x" alt="">"#;
        let problems = check_page("/a/", mixed, &rules, &|file| file == "wide.svg");
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].contains("medium.png") && problems[1].contains("large.png"));
    }

    /// The page CSP check also uses the rules actually in effect (if replaced by a later rule with the same URL, there is no CSP)
    #[test]
    fn page_csp_comes_from_the_rule_that_is_served() {
        let exists = |_: &str| true;
        let page = "<!doctype html><title>a</title><p>a</p>";
        let rule = "/a/\n  Content-Security-Policy: default-src 'none'\n";
        assert!(check_page(
            "/a/",
            page,
            &served_rules(rule, &["/a/".to_string()]),
            &exists
        )
        .is_empty());
        let replaced = format!("{rule}/a/?v=1\n  Cache-Control: no-store\n");
        assert!(check_page(
            "/a/",
            page,
            &served_rules(&replaced, &["/a/".to_string()]),
            &exists
        )[0]
        .contains("content-security-policy"));
        let queried = "/a/?v=1\n  Content-Security-Policy: default-src 'none'\n";
        assert!(check_page(
            "/a/",
            page,
            &served_rules(queried, &["/a/".to_string()]),
            &exists
        )
        .is_empty());
    }

    /// Rules are matched against the path at which Static Assets returns the file with 200 (encodeURIComponent per segment).
    /// A file name with `#` does not pass via a rule for the URL before `#` (2026-11-23. Review of 91a7690. Checked with wrangler dev)
    #[test]
    fn files_are_matched_by_the_path_they_are_served_at() {
        for (file, want) in [
            ("/hash.svg#mark.svg", "/hash.svg%23mark.svg"),
            ("/a b.svg", "/a%20b.svg"),
            ("/日本.svg", "/%E6%97%A5%E6%9C%AC.svg"),
            ("/a:b@c,d?.svg", "/a%3Ab%40c%2Cd%3F.svg"),
            ("/x(1)!~*'.svg", "/x(1)!~*'.svg"),
            ("/guide/a/", "/guide/a/"),
            ("/", "/"),
            ("/a%41.svg", "/a%2541.svg"),
        ] {
            assert_eq!(served_pathname(file), want, "{file}");
        }
        let own = |url: &str| {
            format!(
                "{url}\n  Content-Security-Policy: {SVG_CSP}\n  X-Content-Type-Options: nosniff\n"
            )
        };
        assert!(svg_problem("/hash.svg#mark.svg", &own("/hash.svg")).is_some());
        assert_eq!(
            svg_problem("/hash.svg#mark.svg", &own("/hash.svg%23mark.svg")),
            None
        );
        assert_eq!(svg_problem("/hash.svg#mark.svg", &svg_rule()), None);
        assert!(svg_problem("/a b.svg", &own("/a b.svg")).is_none());
    }

    /// Wrangler keeps using rules up to the 101st even after reaching 100 (it stops reading at the 102nd URL and keeps the partly read 101st).
    /// Checked with wrangler dev (2026-11-23). headers_problems separately rejects a _headers with more than 100 rules
    #[test]
    fn the_101st_rule_is_still_used_like_wrangler() {
        let fill: String = (1..=100).map(|i| format!("/f{i}/\n  X-N: {i}\n")).collect();
        let own = |url: &str| {
            format!(
                "{url}\n  Content-Security-Policy: {SVG_CSP}\n  X-Content-Type-Options: nosniff\n"
            )
        };
        let text = format!("{fill}{}{}", own("/a.svg"), own("/b.svg"));
        assert_eq!(svg_problem("/a.svg", &text), None);
        assert!(svg_problem("/b.svg", &text).is_some());
        assert!(!headers_problems(&text).is_empty());
    }

    /// If another rule removes the page CSP (`! Content-Security-Policy`), there is no CSP (2026-11-23. Review of 91a7690.
    /// /docs/ returned 200 without CSP in wrangler dev). Also when removed by a rule with a host
    #[test]
    fn page_csp_removed_by_another_rule() {
        let exists = |_: &str| true;
        let page = "<!doctype html><title>a</title><p>a</p>";
        let urls = ["/docs/".to_string()];
        let rule = "/docs/\n  Content-Security-Policy: default-src 'none'\n";
        assert!(check_page("/docs/", page, &served_rules(rule, &urls), &exists).is_empty());
        for detach in [
            "/docs/*\n  ! Content-Security-Policy\n",
            "/*\n! Content-Security-Policy\n",
            "https://example.com/docs/*\n  ! Content-Security-Policy\n",
        ] {
            let text = format!("{rule}{detach}");
            assert!(
                check_page("/docs/", page, &served_rules(&text, &urls), &exists)[0]
                    .contains("removes"),
                "{detach}"
            );
        }
        // Rejected even if added back after removal (production does not necessarily apply rules in the order written. 2026-11-23). The diagnostic shows the URL and rule
        let again = format!("/*\n  ! Content-Security-Policy\n{rule}");
        let why = csp_detach_problem("/docs/", &again).expect("a removing rule must be rejected");
        assert!(
            why.starts_with("/docs/: ") && why.contains("rule /*") && why.contains("removes"),
            "{why}"
        );
        for detach in [
            "/docs/*\n  ! Content-Security-Policy\n",
            "https://example.com/docs/*\n! Content-Security-Policy\n",
        ] {
            assert!(
                csp_detach_problem("/docs/", &format!("{rule}{detach}")).is_some(),
                "{detach}"
            );
        }
        assert_eq!(csp_detach_problem("/docs/", rule), None);
        assert_eq!(
            csp_detach_problem("/other/", &again.replace("/*\n", "/x/*\n")),
            None,
            "rules that do not match are not counted"
        );
        // With two CSPs, the page's <script> must be allowed by both policies
        let js = "console.log(1)";
        let hashed = format!(
            "/docs/\n  Content-Security-Policy: default-src 'none'; script-src 'sha256-{}'\n",
            crate::base64(&crate::sha256(js.as_bytes()))
        );
        let with_script = format!("{page}<script>{js}</script>");
        assert!(check_page(
            "/docs/",
            &with_script,
            &served_rules(&hashed, &urls),
            &exists
        )
        .is_empty());
        let both = format!("/*\n  Content-Security-Policy: script-src 'none'\n{hashed}");
        assert_eq!(
            check_page("/docs/", &with_script, &served_rules(&both, &urls), &exists).len(),
            1
        );
    }

    /// Checked per host: a CSP removed by a one.example rule is not treated as undone by a two.example rule adding it
    /// (2026-11-23. Review of 2635681. /docs/ on one.example returns 200 without CSP on Wrangler 4.162.0)
    #[test]
    fn page_csp_removed_on_one_host_only() {
        let exists = |_: &str| true;
        let page = "<!doctype html><title>a</title><p>a</p>";
        let urls = ["/docs/".to_string()];
        let base = "/docs/\n  Content-Security-Policy: default-src 'none'\n";
        let text = format!("{base}https://one.example/docs/*\n  ! Content-Security-Policy\nhttps://two.example/docs/*\n  Content-Security-Policy: default-src 'none'\n");
        assert!(!check_page("/docs/", page, &served_rules(&text, &urls), &exists).is_empty());
        // Rejected even if removed and added back on the same host (production does not necessarily apply rules in the order written. 2026-11-23)
        let again = format!("{base}https://one.example/docs/*\n  ! Content-Security-Policy\nhttps://one.example/docs/\n  Content-Security-Policy: default-src 'none'\n");
        assert!(csp_detach_problem("/docs/", &again)
            .unwrap()
            .contains("https://one.example/docs/*"));
        // SVG is checked per host too
        let own = |url: &str| {
            format!(
                "{url}\n  Content-Security-Policy: {SVG_CSP}\n  X-Content-Type-Options: nosniff\n"
            )
        };
        let svg = format!(
            "{}https://two.example/*\n  X-Content-Type-Options: foo\n{}",
            own("https://one.example/*.svg"),
            own("/*.svg")
        );
        assert!(svg_problem("/a.svg", &svg).is_some());
    }

    /// Checked without mixing per-host responses: if only one.example replaces the CSP with just frame-ancestors, there is no policy restricting
    /// <style> there (2026-11-23. Review of 2b775c4. On Wrangler 4.162.0, one.example returns only frame-ancestors)
    #[test]
    fn inline_check_does_not_mix_hosts() {
        let exists = |_: &str| true;
        let css = "p{color:rgb(1,2,3)}";
        let h = format!("'sha256-{}'", crate::base64(&crate::sha256(css.as_bytes())));
        let html = format!("<!doctype html><title>t</title><style>{css}</style><p>x</p>");
        let urls = ["/docs/".to_string()];
        let base =
            format!("/docs/\n  Content-Security-Policy: default-src 'none'; style-src {h}\n");
        assert!(check_page("/docs/", &html, &served_rules(&base, &urls), &exists).is_empty());
        let replaced = format!("{base}https://one.example/docs/*\n  ! Content-Security-Policy\nhttps://one.example/docs/\n  Content-Security-Policy: frame-ancestors 'none'\n");
        assert_eq!(
            check_page("/docs/", &html, &served_rules(&replaced, &urls), &exists).len(),
            1
        );
        // Passes if one.example also replaces it with a policy that allows the hash
        let both = format!("{base}https://one.example/docs/*\n  ! Content-Security-Policy\nhttps://one.example/docs/\n  Content-Security-Policy: frame-ancestors 'none'; style-src {h}\n");
        assert!(check_page("/docs/", &html, &served_rules(&both, &urls), &exists).is_empty());
    }

    /// With multiple CSPs, each policy is checked with the directive that actually applies to the element (2026-11-23. Review of 2635681).
    /// Expected values are whether a local Chromium ran the <style> and <script> with the same headers
    #[test]
    fn each_policy_is_checked_with_the_directive_that_applies() {
        let exists = |_: &str| true;
        let (css, js) = ("p{color:rgb(1,2,3)}", "document.title='ran'");
        let h = |s: &str| format!("'sha256-{}'", crate::base64(&crate::sha256(s.as_bytes())));
        let cases: Vec<(&str, Vec<String>, bool, bool)> = vec![
            (
                "style hash + frame-ancestors only",
                vec![
                    format!("default-src 'none'; style-src {}", h(css)),
                    "frame-ancestors 'none'".into(),
                ],
                true,
                true,
            ),
            (
                "style hash + default-src 'none'",
                vec![
                    format!("default-src 'none'; style-src {}", h(css)),
                    "default-src 'none'".into(),
                ],
                true,
                false,
            ),
            (
                "style-src-elem 'none' takes precedence over the style-src hash",
                vec![format!("style-src-elem 'none'; style-src {}", h(css))],
                true,
                false,
            ),
            (
                "falls back to the default-src hash",
                vec![format!("default-src {}", h(css))],
                true,
                true,
            ),
            (
                "script hash + frame-ancestors only",
                vec![
                    format!("default-src 'none'; script-src {}", h(js)),
                    "frame-ancestors 'none'".into(),
                ],
                false,
                true,
            ),
            (
                "the script-src-elem hash takes precedence over script-src 'none'",
                vec![format!("script-src-elem {}; script-src 'none'", h(js))],
                false,
                true,
            ),
            (
                "script hash + a separate policy with script-src 'none'",
                vec![format!("script-src {}", h(js)), "script-src 'none'".into()],
                false,
                false,
            ),
            (
                "inline content no policy restricts is rejected (only Hermet is this strict)",
                vec!["frame-ancestors 'none'".into()],
                true,
                false,
            ),
        ];
        for (name, policies, style, works) in cases {
            let text: String = policies
                .iter()
                .map(|p| format!("/docs/*\n  Content-Security-Policy: {p}\n"))
                .enumerate()
                .map(|(i, r)| {
                    if i == 0 {
                        r.replace("/docs/*", "/docs/")
                    } else {
                        r
                    }
                })
                .collect();
            let rules = served_rules(&text, &["/docs/".to_string()]);
            assert_eq!(
                rules[0]
                    .1
                    .iter()
                    .filter(|(k, _)| k == "content-security-policy")
                    .count(),
                policies.len(),
                "{name}"
            );
            let html = if style {
                format!("<!doctype html><title>t</title><style>{css}</style><p>x</p>")
            } else {
                format!("<!doctype html><title>t</title><p>x</p><script>{js}</script>")
            };
            assert_eq!(
                check_page("/docs/", &html, &rules, &exists).is_empty(),
                works,
                "{name}"
            );
        }
    }

    /// Folds rules for pages in the same parent folder with the same headers into /parent/:p/. Served responses (page 200, redirect 307,
    /// other files, _redirects sources) stay the same as before folding (2026-11-23. lw2 step 5)
    #[test]
    fn unfolded_page_rules_say_what_stood_in_the_way() {
        let h =
            "  Content-Security-Policy: default-src 'none'\n  Cache-Control: private, no-store\n";
        let page = |u: &str| format!("{u}\n{h}");
        let files = |names: &[&str]| {
            names
                .iter()
                .map(|n| format!("{n}/index.html"))
                .collect::<Vec<String>>()
        };
        let why = |cur: &str, st: &str, f: &[String], r: &str| fold_page_rules_why(cur, st, f, r).1;
        let abc = files(&["a", "b", "c", "search"]);
        let same = format!("{}{}{}", page("/a/"), page("/b/"), page("/c/"));
        // Nothing to say where the rules were folded, and where a folder has one page rule
        assert_eq!(
            why("", &format!("{same}{}", page("/search/")), &abc, ""),
            [] as [String; 0]
        );
        assert_eq!(why("", &page("/a/"), &files(&["a"]), ""), [] as [String; 0]);
        // One page with another policy: it is named, with the header that differs
        let other = format!("{same}/search/\n  Content-Security-Policy: default-src 'self'\n  Cache-Control: private, no-store\n");
        assert_eq!(why("", &other, &abc, ""), ["The 4 page rules under / were not folded into /:p/. /search/ differs from the other pages in content-security-policy."]);
        // A header Hermet does not add, a removal line, a page without a rule, a rule that also matches, a source in _redirects
        let extra = format!("{same}/search/\n{h}  Permissions-Policy: camera=()\n");
        assert_eq!(why("", &extra, &abc, ""), ["The 4 page rules under / were not folded into /:p/. /search/ has a header Hermet does not add to pages (permissions-policy)."]);
        let detach = format!("{same}/search/\n{h}  ! X-Robots-Tag\n");
        assert_eq!(why("", &detach, &abc, ""), ["The 4 page rules under / were not folded into /:p/. /search/ has a line that removes a header (! name)."]);
        assert_eq!(why("", &same, &abc, ""), ["The 3 page rules under / were not folded into /:p/. /search/ is a page without a rule of this run."]);
        let overlap = "/sea*\n  X-Extra: 1\n";
        assert_eq!(why(overlap, &format!("{same}{}", page("/search/")), &abc, ""), ["The 4 page rules under / were not folded into /:p/. /search/ is also matched by the rule /sea* (the page or a URL that redirects to it)."]);
        assert_eq!(why("", &same, &files(&["a", "b", "c"]), "/old/ /a/ 302\n"), ["The 3 page rules under / were not folded into /:p/. /old/ is a source in _redirects."]);
        // A pattern in _redirects stops all folding: one sentence, with the source as written
        assert_eq!(why("", &same, &files(&["a", "b", "c"]), "/blog/* /a/ 302\n"), ["No page rules were folded: _redirects has the source /blog/*, a pattern or a URL with a host, so the URLs that redirect cannot be listed."]);
        // Many pages for one reason: the first three are named and the rest counted. Folders with more rules come first
        let names: Vec<String> = (0..6).map(|i| format!("docs/p{i}")).collect();
        let mut f = files(&names.iter().map(String::as_str).collect::<Vec<_>>());
        f.extend(files(&["a", "b"]));
        let st: String = names
            .iter()
            .map(|n| format!("/{n}/\n{h}  Permissions-Policy: camera=()\n"))
            .chain([
                format!("/a/\n{h}  ! X-Robots-Tag\n"),
                format!("/b/\n{h}  ! X-Robots-Tag\n"),
            ])
            .collect();
        assert_eq!(why("", &st, &f, ""), [
            "The 6 page rules under /docs/ were not folded into /docs/:p/. /docs/p0/, /docs/p1/, /docs/p2/ and 3 more: each has a header Hermet does not add to pages (permissions-policy).",
            "The 2 page rules under / were not folded into /:p/. /a/, /b/: each has a line that removes a header (! name).",
        ]);
        // The same headers in another order keep a page apart too: said as such, not as a header without a name
        let order = format!("{same}/search/\n  Cache-Control: private, no-store\n  Content-Security-Policy: default-src 'none'\n");
        assert_eq!(why("", &order, &abc, ""), ["The 4 page rules under / were not folded into /:p/. /search/ differs from the other pages in the order of the header lines."]);
        // A page from name.html in the folder, with a rule of its own: not said to be without a rule
        let mut flat = files(&["a", "b", "c"]);
        flat.push("foo.html".into());
        assert_eq!(why("", &format!("{same}{}", page("/foo")), &flat, ""), ["The 3 page rules under / were not folded into /:p/. /foo is a page whose URL does not end with / (a file name.html, not name/index.html), and /:p/ would also match the redirect to it."]);
        // Every page with headers of its own
        let each = "/a/\n  Cache-Control: max-age=1\n/b/\n  Cache-Control: max-age=2\n";
        assert_eq!(why("", each, &files(&["a", "b"]), ""), ["The 2 page rules under / were not folded into /:p/. No two of the pages carry the same headers (cache-control differs)."]);
    }

    #[test]
    fn page_rules_keep_literal_placeholder_text_in_header_values() {
        let files = [
            "docs/a/index.html".to_string(),
            "docs/b/index.html".to_string(),
        ];
        for text in [":p", ":path", ":prod", ":page"] {
            let staged: String = ["/docs/a/", "/docs/b/"].iter().map(|url| {
                format!("{url}\n  Cache-Control: no-cache\n  Content-Security-Policy: default-src 'none'; connect-src https://example.org/items{text}/\n")
            }).collect();
            let (result, why) = fold_page_rules_why("", &staged, &files, "");
            assert_eq!(result, staged);
            assert_eq!(why, ["The 2 page rules under /docs/ were not folded into /docs/:p/. Cloudflare would replace :p in the content-security-policy header."]);
            assert_eq!(
                (result, why),
                ref_fold_page_rules_why("", &staged, &files, "")
            );
        }
    }

    #[test]
    fn sibling_rules_check_only_the_names_in_the_proposed_pattern() {
        // Keep the combined count over 100 even after the first pass.
        let current: String = (0..99)
            .map(|i| format!("/asset-{i}\n  X-Test: ok\n"))
            .collect();
        let urls = ["/docs/a/one/", "/docs/a/two/", "/docs/b/one/"];
        let files: Vec<_> = urls.iter().map(|u| output_file(u).unwrap()).collect();
        let rules = |text: &str| {
            urls.iter()
                .map(|u| format!("{u}\n  Cache-Control: no-cache, tag=\"item{text}\"\n"))
                .collect::<String>()
        };
        for (text, name) in [(":folderSuffix", ":folder"), (":pages", ":page")] {
            let staged = rules(text);
            let (one, _) = fold_page_rules_why(&current, &staged, &files, "");
            // :folderSuffix allows a first-pass fold. :pages conflicts even with :p.
            assert_eq!(one.contains("/docs/a/:p/"), name == ":folder");
            let (result, why) = fold_page_rules_for_build(&current, &staged, &files, "");
            assert_eq!(result, one);
            assert!(
                why.iter().any(|m| m.contains("/docs/:folder/:page/")
                    && m.contains(&format!("replace {name} in the cache-control header"))),
                "{why:?}"
            );
        }
        // The second pass can still combine the pages if only :p conflicts.
        let (result, why) = fold_page_rules_for_build(&current, &rules(":prod"), &files, "");
        assert_eq!(
            result,
            "/docs/:folder/:page/\n  cache-control: no-cache, tag=\"item:prod\"\n"
        );
        assert!(why.is_empty(), "{why:?}");
    }

    #[test]
    fn independent_replacements_need_one_complete_comparison() {
        let mut result = String::new();
        let headers = vec![("cache-control".to_string(), "no-cache".to_string())];
        let mut batch = Vec::new();
        for i in 0..400 {
            let remove = vec![format!("/{i}/a/one/"), format!("/{i}/b/two/")];
            for path in &remove {
                result.push_str(&format_rule(path, &headers));
            }
            batch.push(Fold {
                pattern: format!("/{i}/:folder/:page/"),
                headers: &headers,
                parents: vec![],
                remove,
            });
        }
        let checks = std::cell::Cell::new(0);
        let mut staged_blocks = read_blocks(&result, usize::MAX);
        let mut accepted = Vec::new();
        apply_folds(
            &mut staged_blocks,
            &batch,
            &|trial| {
                checks.set(checks.get() + 1);
                trial.len() == 400
            },
            &mut |f, ok| {
                assert!(ok);
                accepted.push(f);
            },
        );
        apply_accepted_folds_to_text(&mut result, &accepted);
        assert_eq!(checks.get(), 1);
        assert_eq!(result.matches("/:folder/:page/\n").count(), 400);
    }

    #[test]
    fn a_failed_comparison_keeps_the_original_rules_and_other_folds_in_both_passes() {
        // Each input line fits. Combining the two values onto one line makes
        // it too long for Static Assets, caught only by the response comparison.
        let long = format!("  Cache-Control: {}\n", "x".repeat(1100)).repeat(2);
        let mut staged = String::new();
        let mut files = Vec::new();
        for prefix in ["first", "middle", "last"] {
            for folder in ["a", "b"] {
                for page in ["one", "two"] {
                    let path = format!("/{prefix}/{folder}/{page}/");
                    files.push(output_file(&path).unwrap());
                    staged.push_str(&format!("{path}\n"));
                    staged.push_str(if prefix == "middle" {
                        &long
                    } else {
                        "  Cache-Control: no-cache\n"
                    });
                }
            }
        }
        let current = (0..100)
            .map(|i| format!("/other/{i}\n  X-Test: unchanged\n"))
            .collect::<String>();
        let (one, reasons) = fold_page_rules_why(&current, &staged, &files, "");
        assert_eq!(one.matches("/:p/\n").count(), 4);
        assert_eq!(reasons.len(), 2);
        let (both, reasons) = fold_page_rules_for_build(&current, &staged, &files, "");
        let original = &staged[staged.find("/middle/").unwrap()..staged.find("/last/").unwrap()];
        assert_eq!(both, format!("{original}/first/:folder/:page/\n  cache-control: no-cache\n/last/:folder/:page/\n  cache-control: no-cache\n"));
        assert!(
            reasons.iter().any(|r| r.contains("/middle/:folder/:page/")
                && r.contains("served headers would change")),
            "{reasons:?}"
        );
    }

    #[test]
    fn sibling_rules_preserve_other_folds_and_name_the_conflict() {
        let mut files = Vec::new();
        let mut staged = String::new();
        for root in ["/docs/v1", "/ja/docs/v1"] {
            for chapter in 0..51 {
                // Include both singletons and folders merged by the first pass.
                for page in 0..if chapter < 2 { 2 } else { 1 } {
                    let url = format!("{root}/{chapter}/{page}/");
                    files.push(output_file(&url).unwrap());
                    staged.push_str(&format!(
                        "{url}\n  Content-Security-Policy: default-src 'none'\n"
                    ));
                }
            }
        }
        let (one, _) = fold_page_rules_why("", &staged, &files, "");
        assert_eq!(parse_headers(&one).len(), 102);
        let (both, why) = fold_page_rules_for_build("", &staged, &files, "");
        assert!(why.is_empty(), "{why:?}");
        assert_eq!(parse_headers(&both).len(), 2);
        assert!(
            both.contains("/docs/v1/:folder/:page/\n")
                && both.contains("/ja/docs/v1/:folder/:page/\n")
        );
        // One differing policy blocks this whole prefix, even if it occurs first.
        let changed = staged.replacen("default-src 'none'", "default-src 'self'", 1);
        let (partial, why) = fold_page_rules_for_build("", &changed, &files, "");
        assert!(partial.contains("/docs/v1/0/0/\n") && partial.contains("/docs/v1/1/:p/\n"));
        assert!(
            partial.contains("/ja/docs/v1/:folder/:page/\n")
                && !partial.lines().any(|u| u == "/docs/v1/:folder/:page/")
        );
        assert_eq!(parse_headers(&partial).len(), 53);
        assert!(
            why.iter().any(|m| m.contains("/docs/v1/:folder/:page/")
                && m.contains("/docs/v1/0/0/")
                && m.contains("content-security-policy")),
            "{why:?}"
        );

        // A static file, redirects (including the slash spelling of a .html
        // page), overlapping host rules and patterns must retain their headers.
        files.push("docs/v1/0/icon.svg".to_string());
        let (with_file, _) = fold_page_rules_for_build("", &staged, &files, "");
        assert_eq!(with_file, both);
        for (headers, redirects, file) in [
            (
                "https://example.org/docs/v1/0/0/\n  X-Test: yes\n",
                "",
                "x.txt",
            ),
            ("", "/docs/v1/extra/old/ /elsewhere 301\n", "x.txt"),
            ("", "", "docs/v1/extra/indexed.html"),
        ] {
            files.push(file.to_string());
            let (result, _) = fold_page_rules_for_build(headers, &staged, &files, redirects);
            assert!(
                result.contains("/docs/v1/1/:p/\n")
                    && result.contains("/ja/docs/v1/:folder/:page/\n"),
                "{result}"
            );
            files.pop();
        }
        assert_eq!(
            fold_page_rules_for_build("", &staged, &files, "/old/* /new/:splat 301\n").0,
            staged
        );
    }

    #[test]
    fn sibling_rules_use_the_combined_limit_and_include_single_page_folders() {
        let mut staged = String::new();
        let mut files = Vec::new();
        for i in 0..100 {
            staged.push_str(&format!("/topics/{i}/intro/\n  Cache-Control: no-cache\n"));
            files.push(format!("topics/{i}/intro/index.html"));
        }
        assert_eq!(fold_page_rules_for_build("", &staged, &files, "").0, staged);
        let current = "/assets/*\n  X-Test: a\n";
        assert_eq!(
            fold_page_rules_for_build(current, &staged, &files, "").0,
            "/topics/:folder/:page/\n  cache-control: no-cache\n"
        );
        // The first pass alone gets to exactly 100, including the site rule.
        files[0] = "topics/1/start/index.html".into();
        let staged = staged.replace("/0/intro/", "/1/start/");
        let one = fold_page_rules_why(current, &staged, &files, "");
        assert_eq!(parse_headers(&one.0).len(), 99);
        assert_eq!(fold_page_rules_for_build(current, &staged, &files, ""), one);
    }

    #[test]
    fn page_rules_fold_into_a_folder_rule() {
        let h =
            "  Content-Security-Policy: default-src 'none'\n  Cache-Control: private, no-store\n";
        let page = |u: &str| format!("{u}\n{h}");
        let current = format!(
            "/assets/*\n  Cache-Control: public, max-age=31536000, immutable\n{}",
            svg_rule()
        );
        let files: Vec<String> = [
            "assets/x.js",
            "favicon.svg",
            "sw.js",
            "index.html",
            "guide/p/a/index.html",
            "guide/p/b/index.html",
            "guide/q/c/index.html",
        ]
        .map(String::from)
        .to_vec();
        let staged = format!(
            "{}{}{}{}/sw.js\n  Cache-Control: no-cache\n",
            page("/"),
            page("/guide/p/a/"),
            page("/guide/p/b/"),
            page("/guide/q/c/")
        );
        let urls = |cur: &str, st: &str, f: &[String], r: &str| {
            parse_headers(&fold_page_rules(cur, st, f, r))
                .into_iter()
                .map(|(u, _)| u)
                .collect::<Vec<_>>()
        };
        let folded = fold_page_rules(&current, &staged, &files, "");
        assert_eq!(
            urls(&current, &staged, &files, ""),
            ["/", "/guide/q/c/", "/sw.js", "/guide/p/:p/"],
            "{folded}"
        );
        // Served responses stay the same: page 200, redirects (no trailing slash, index.html, repeated /), other files
        let join = |s: &str| format!("{current}{s}");
        for path in [
            "/",
            "/guide/p/a/",
            "/guide/p/b/",
            "/guide/q/c/",
            "/guide/p/a",
            "/guide/p/a/index.html",
            "/guide/p/a/index",
            "/guide/p/a//",
            "/guide/p//a/",
            "/sw.js",
            "/assets/x.js",
            "/favicon.svg",
        ] {
            let (b, a) = (header_blocks(&join(&staged)), header_blocks(&join(&folded)));
            assert_eq!(
                served_headers(&b, path, &HostScope::None),
                served_headers(&a, path, &HostScope::None),
                "{path}"
            );
        }
        // The only allowed difference is that redirects from URLs pointing at a page with another % spelling get the headers
        assert!(!served_headers(
            &header_blocks(&join(&folded)),
            "/guide/p/%61/",
            &HostScope::None
        )
        .is_empty());

        // Non-page files in the same folder do not end with /, so they do not match
        let mut with_png = files.clone();
        with_png.push("guide/p/x.png".into());
        assert_eq!(
            urls(&current, &staged, &with_png, ""),
            ["/", "/guide/q/c/", "/sw.js", "/guide/p/:p/"]
        );
        // If a page without a rule is in the same folder, nothing is folded
        let mut with_other = files.clone();
        with_other.push("guide/p/other/index.html".into());
        assert_eq!(
            urls(&current, &staged, &with_other, ""),
            ["/", "/guide/p/a/", "/guide/p/b/", "/guide/q/c/", "/sw.js"]
        );
        // Pages with different headers form different groups (a group of one page is not folded)
        let mixed = format!(
            "{}/guide/p/b/\n  Content-Security-Policy: default-src 'self'\n",
            page("/guide/p/a/")
        );
        assert_eq!(
            urls(&current, &mixed, &files, ""),
            ["/guide/p/a/", "/guide/p/b/"]
        );
        // Rules with headers other than the 4 Hermet adds (e.g. permissions-policy from site middleware) are not folded
        let extra = format!(
            "{}/guide/p/b/\n{h}  Permissions-Policy: camera=()\n",
            page("/guide/p/a/").replace(
                "/guide/p/a/\n",
                "/guide/p/a/\n  Permissions-Policy: camera=()\n"
            )
        );
        assert_eq!(
            urls(&current, &extra, &files, ""),
            ["/guide/p/a/", "/guide/p/b/"]
        );
        // Pages matched by other rules are not folded (the order in which Cloudflare applies rules is not fixed, so overlaps could change the order)
        let overlap = format!("{current}/guide/p/*\n  X-Extra: 1\n");
        assert_eq!(
            urls(&overlap, &staged, &files, ""),
            ["/", "/guide/p/a/", "/guide/p/b/", "/guide/q/c/", "/sw.js"]
        );
        // Rules with removal lines and pages not ending in / (about.html) are not folded
        let detach = format!("{}/guide/p/b/\n{h}  ! X-Robots-Tag\n", page("/guide/p/a/"));
        assert_eq!(
            urls(&current, &detach, &files, ""),
            ["/guide/p/a/", "/guide/p/b/"]
        );
        let flat = ["about.html", "news.html", "assets/x.js"]
            .map(String::from)
            .to_vec();
        assert_eq!(
            urls(
                &current,
                &format!("{}{}", page("/about"), page("/news")),
                &flat,
                ""
            ),
            ["/about", "/news"]
        );
        // _redirects: fixed-URL sources are compared (not folded if in the same folder; folded if elsewhere).
        // If there is a wildcard or :name source, nothing is folded
        assert_eq!(
            urls(&current, &staged, &files, "/guide/p/old/ /guide/p/a/ 302\n"),
            ["/", "/guide/p/a/", "/guide/p/b/", "/guide/q/c/", "/sw.js"]
        );
        assert_eq!(
            urls(
                &current,
                &staged,
                &files,
                "# old URL\n/legacy/ /guide/p/a/ 302\n"
            ),
            ["/", "/guide/q/c/", "/sw.js", "/guide/p/:p/"]
        );
        // Sources are normalized before comparing, as in Wrangler (collapse .., drop from ?, prepend /, drop a trailing #)
        for r in [
            "/guide/extra/../p/old/ /guide/p/a/ 302\n",
            "/guide/p/old/?from=x /guide/p/a/ 302\n",
            "guide/p/old/ /guide/p/a/ 302\n",
            "/guide/p/./old/ /guide/p/a/ 302 # old\n",
        ] {
            assert_eq!(
                urls(&current, &staged, &files, r),
                ["/", "/guide/p/a/", "/guide/p/b/", "/guide/q/c/", "/sw.js"],
                "{r}"
            );
        }
        assert_eq!(
            redirect_sources("/a/../b%20c/ /x 302 # n\n").unwrap(),
            ["/b%20c/"]
        );
        // %2F is not decoded: when serving, /guide/p/old%2F/ is one segment and matches /guide/p/:p/, so nothing is folded (2026-11-23, fixed after review)
        assert_eq!(
            urls(
                &current,
                &staged,
                &files,
                "/guide/p/old%2F/ /guide/p/a/ 302\n"
            ),
            ["/", "/guide/p/a/", "/guide/p/b/", "/guide/q/c/", "/sw.js"]
        );
        assert_eq!(
            urls(
                &current,
                &staged,
                &files,
                "/guide/p/a%2Fx/ /guide/p/a/ 302\n"
            ),
            ["/", "/guide/p/a/", "/guide/p/b/", "/guide/q/c/", "/sw.js"]
        );
        for r in [
            "/old/* /guide/p/:splat 301\n",
            "/old/:x/ /guide/p/:x/ 301\n",
            "https://old.example/* /guide/p/ 301\n",
            "/a/..%2f:x/ /b 301\n",
        ] {
            assert_eq!(
                urls(&current, &staged, &files, r),
                ["/", "/guide/p/a/", "/guide/p/b/", "/guide/q/c/", "/sw.js"],
                "{r}"
            );
        }
    }

    /// XML gets the same kind of rule and check as SVG, with its own CSP
    #[test]
    fn xml_rule_and_check() {
        let ok = xml_rule();
        assert_eq!(
            ok,
            format!(
                "/*.xml\n  Content-Security-Policy: {XML_CSP}\n  X-Content-Type-Options: nosniff\n"
            )
        );
        assert_eq!(xml_problem("/sitemap.xml", &ok), None);
        assert_eq!(xml_problem("/feeds/all.xml", &ok), None);
        // The files a sitemap index names are under the same rule (#383)
        assert_eq!(xml_problem("/sitemap-1.xml", &ok), None);
        assert!(xml_problem("/sitemap-12.xml", "")
            .unwrap()
            .contains("/*.xml"));
        assert!(xml_problem("/sitemap.xml", "").unwrap().contains("/*.xml"));
        assert!(xml_problem("/sitemap.XML", &ok)
            .unwrap()
            .contains("lowercase"));
        // The SVG rule is not the XML rule, and the reverse
        assert!(xml_problem("/sitemap.xml", &svg_rule()).is_some());
        assert!(svg_problem("/favicon.svg", &ok).is_some());
        assert!(xml_problem(
            "/sitemap.xml",
            &format!("{ok}/sitemap.xml\n  ! Content-Security-Policy\n")
        )
        .unwrap()
        .contains("removes"));
        assert!(xml_problem(
            "/sitemap.xml",
            &format!("{ok}/sitemap.xml\n  X-Content-Type-Options: sniff\n")
        )
        .is_some());
        assert!(
            rule_matches(XML_RULE_URL, "/a/b.xml")
                && !rule_matches(XML_RULE_URL, "/a.xml.txt")
                && !rule_matches(XML_RULE_URL, "/a.svg")
        );
    }

    /// With two rules for the same URL, Cloudflare uses only the later one. Adding in the earlier one does not pass if the later one removes it
    #[test]
    fn svg_rule_overwritten_by_a_later_rule_with_the_same_url() {
        let ok = svg_rule();
        let later = format!("{ok}/*.svg\n  Cache-Control: public\n");
        assert!(svg_problem("/favicon.svg", &later).is_some());
        let earlier = format!("/*.svg\n  Cache-Control: public\n{ok}");
        assert_eq!(svg_problem("/favicon.svg", &earlier), None);
    }

    #[test]
    fn output_files() {
        assert_eq!(output_file("/").unwrap(), "index.html");
        assert_eq!(
            output_file("/guide/part3/3-6/").unwrap(),
            "guide/part3/3-6/index.html"
        );
        assert_eq!(output_file("/about").unwrap(), "about.html");
        // A last segment "index" is the file of its folder: refused, and the message names the URL to write
        for (bad, write) in [
            ("/index", "write /)"),
            ("/docs/index", "write /docs/)"),
            ("/a/b/index", "write /a/b/)"),
        ] {
            let why = output_file(bad).unwrap_err();
            assert!(
                why.contains("ends with index") && why.contains(write),
                "{bad}: {why}"
            );
        }
        assert_eq!(
            output_file("/docs/index/").unwrap(),
            "docs/index/index.html"
        );
        assert_eq!(output_file("/docs/indexes").unwrap(), "docs/indexes.html");
        for bad in [
            "guide/",
            "/a//b/",
            "/a/../b/",
            "/.well-known/x",
            "/a b/",
            "/a?x/",
            "/assets/x/",
            "/static/x",
            "/__hermet/x",
            "/%2e%2e/",
            "/a.html",
            "/日本/",
        ] {
            assert!(output_file(bad).is_err(), "{bad}");
        }
        for p in ["/", "/guide/a/b/", "/about"] {
            assert_eq!(
                served_url(&output_file(p).unwrap()).as_deref(),
                Some(p),
                "{p}"
            );
        }
        assert_eq!(served_url("assets/x.js"), None);
    }

    #[test]
    fn headers_limits() {
        let rules = parse_headers("/a/\n  Content-Security-Policy: default-src 'none'\n  X-Content-Type-Options: nosniff\n\n/static/*\n  Cache-Control: x\n");
        assert_eq!(rules.len(), 2);
        assert_eq!(
            rules[0].1[0],
            (
                "content-security-policy".into(),
                "default-src 'none'".into()
            )
        );
        assert!(
            headers_problems(&format_rule("/a/", &[("x".into(), "y".repeat(1990))])).is_empty()
        );
        assert_eq!(
            headers_problems(&format_rule("/a/", &[("x".into(), "y".repeat(1997))])).len(),
            1
        );
        let many: String = (0..101)
            .map(|i| format_rule(&format!("/p{i}"), &[("a".into(), "b".into())]))
            .collect();
        assert_eq!(headers_problems(&many).len(), 1);
    }

    #[test]
    fn page_checks() {
        let css = "body{margin:0}";
        let js = "console.log(1)";
        let hash = |s: &str| format!("'sha256-{}'", crate::base64(&crate::sha256(s.as_bytes())));
        let rules = vec![(
            "/a/".to_string(),
            vec![(
                "content-security-policy".to_string(),
                format!(
                    "default-src 'none'; script-src {}; style-src {}",
                    hash(js),
                    hash(css)
                ),
            )],
        )];
        let exists = |p: &str| p == "assets/x.js";
        let ok = format!("<style>{css}</style><script>{js}</script><script type=\"module\" src=\"/assets/x.js\"></script><a href=\"/nope\">x</a><pre>&lt;script&gt;</pre>");
        assert!(
            check_page("/a/", &ok, &rules, &exists).is_empty(),
            "{:?}",
            check_page("/a/", &ok, &rules, &exists)
        );
        // <script> and <style> added in the body, a missing file, a URL without a rule
        assert_eq!(
            check_page(
                "/a/",
                &format!("{ok}<script>alert(1)</script>"),
                &rules,
                &exists
            )
            .len(),
            1
        );
        assert_eq!(
            check_page("/a/", &format!("{ok}<style>p{{}}</style>"), &rules, &exists).len(),
            1
        );
        assert_eq!(
            check_page(
                "/a/",
                &format!("{ok}<img src=\"/static/none.png\">"),
                &rules,
                &exists
            )
            .len(),
            1
        );
        assert_eq!(check_page("/b/", &ok, &rules, &exists).len(), 1);
        // External files and // (another site) are not counted
        assert!(check_page(
            "/a/",
            &format!("{ok}<img src=\"https://x.example/a.png\"><img src=\"//x.example/a.png\">"),
            &rules,
            &exists
        )
        .is_empty());
    }

    /// Review (2026-11-21) item 2: uppercase tags and attributes, single quotes, and unquoted forms are handled
    #[test]
    fn reads_listed_html_forms() {
        let rules = vec![(
            "/a/".to_string(),
            vec![(
                "content-security-policy".to_string(),
                "default-src 'none'; script-src 'none'; style-src 'none'".to_string(),
            )],
        )];
        let exists = |p: &str| p == "static/ok.png";
        let n = |html: &str| check_page("/a/", html, &rules, &exists).len();
        for bad in [
            "<SCRIPT>alert(1)</SCRIPT>",
            "<Script type=module>alert(1)</sCrIpT >",
            "<Style>p{}</Style>",
            "<img src='/static/missing.png'>",
            "<img SRC=\"/static/missing.png\">",
            "<img src=/static/missing.png>",
            "<IMG\nsrc = \"/static/missing.png\">",
            "<img src=\"/static/missing&#46;png\">",
            "<link rel=stylesheet href=/static/x.css>",
        ] {
            assert_eq!(n(bad), 1, "{bad}");
        }
        for ok in [
            "<img src='/static/ok.png'><img SRC=/static/ok.png>",
            "<!-- <script>alert(1)</script> --><p>x</p>",
            "<textarea><script>alert(1)</script></textarea>",
            "<title><style>p{}</style></title>",
            "<script type=\"application/json\">{\"a\":1}</script>",
            "<pre>&lt;script&gt;alert(1)&lt;/script&gt;</pre>",
            "<img src=\"https://x.example/a.png\"><img src=\"//x.example/a.png\"><img src=\"data:image/png;base64,AA\">",
            "<img src=\"/static/ok.png\" src=\"/static/missing.png\">",
        ] {
            assert_eq!(n(ok), 0, "{ok}");
        }
        // Inside <script>, </script not followed by whitespace, /, or > is still content
        let els = scan("<script>a</scripty>b</SCRIPT>c");
        assert_eq!(els[0].content.as_deref(), Some("a</scripty>b"));
    }

    /// Review item 4a: references are resolved against the page URL and mapped to what the public directory serves. .. is allowed but never goes above /
    #[test]
    fn resolves_references_from_the_page_url() {
        assert_eq!(
            resolve("/guide/a/", "img.png").as_deref(),
            Some("guide/a/img.png")
        );
        assert_eq!(
            resolve("/guide/a/", "../b/img.png").as_deref(),
            Some("guide/b/img.png")
        );
        assert_eq!(resolve("/about", "img.png").as_deref(), Some("img.png"));
        assert_eq!(
            resolve("/guide/a/", "/../../Cargo.toml").as_deref(),
            Some("Cargo.toml")
        );
        assert_eq!(
            resolve("/guide/a/", "../../../../x.png").as_deref(),
            Some("x.png")
        );
        assert_eq!(
            resolve("/guide/a/", "./x/./y/../z.png?v=1#top").as_deref(),
            Some("guide/a/x/z.png")
        );
        assert_eq!(resolve("/", "%E6%97%A5.png").as_deref(), Some("日.png"));
        assert_eq!(
            resolve("/a/", " \\static\\x.png ").as_deref(),
            Some("static/x.png")
        );
        for none in [
            "https://x.example/a",
            "//x.example/a",
            "#top",
            "?q=1",
            "",
            "mailto:a@example.com",
            "data:,x",
        ] {
            assert_eq!(resolve("/a/", none), None, "{none}");
        }
        let rules = vec![(
            "/guide/a/".to_string(),
            vec![(
                "content-security-policy".to_string(),
                "default-src 'none'".to_string(),
            )],
        )];
        let files = ["guide/b/img.png", "guide/c/index.html", "about.html"];
        let exists = |p: &str| files.contains(&p);
        let n = |html: &str| check_page("/guide/a/", html, &rules, &exists).len();
        assert_eq!(
            n("<img src=\"../b/img.png\">"),
            0,
            "a correct relative reference"
        );
        // An encoded separator is part of one URL segment, not a directory boundary or an external URL.
        for separator in ["%2F", "%2f", "%5C", "%5c"] {
            let path = format!("guide/b{separator}img.png");
            assert_eq!(resolve("/", &format!("/{path}")), Some(path.clone()));
            assert_eq!(n(&format!(r#"<img src="/{path}">"#)), 1);
        }
        assert_eq!(
            n("<link rel=canonical href=\"../c/\"><link rel=alternate href=\"/about\">"),
            0,
            "references to pages (index.html and .html)"
        );
        assert_eq!(
            n("<img src=\"/../../guide/b/img.png\">"),
            0,
            "cannot go above /, so /guide/b/img.png"
        );
        assert_eq!(
            n("<img src=\"/../../Cargo.toml\">"),
            1,
            "/Cargo.toml is not served"
        );
        assert_eq!(
            n("<img src=\"img.png\">"),
            1,
            "/guide/a/img.png does not exist"
        );
    }

    // -------------------------------------------------------------------------
    // Reference brute-force implementations for equivalence tests & benchmarks
    // -------------------------------------------------------------------------

    fn ref_configured(blocks: &[HeaderBlock]) -> Vec<(&str, &HeaderBlock)> {
        let mut out: Vec<(&str, &HeaderBlock)> = Vec::new();
        for b in blocks {
            let Some(key) = b.key.as_deref() else {
                continue;
            };
            if b.set.is_empty() && b.unset.is_empty() {
                continue;
            }
            match out.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = b,
                None => out.push((key, b)),
            }
        }
        out
    }

    fn ref_host_scopes(blocks: &[HeaderBlock]) -> Vec<HostScope> {
        let mut out = vec![HostScope::None];
        for (key, _) in ref_configured(blocks) {
            if let Some(h) = rule_host(key) {
                let scope = HostScope::Only(h.to_string());
                if !out.contains(&scope) {
                    out.push(scope);
                }
            }
        }
        if out.len() > 1 {
            out.push(HostScope::All);
        }
        out
    }

    fn ref_served_headers_at(
        blocks: &[HeaderBlock],
        req: &str,
        scope: &HostScope,
    ) -> Vec<(String, String)> {
        let mut headers: Vec<(String, String)> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for (key, b) in ref_configured(blocks) {
            let hit = match host_rule_path(key) {
                Some(p) => scope.matches_host(rule_host(key)) && rule_matches(p, req),
                None => rule_matches(key, req),
            };
            if !hit {
                continue;
            }
            for name in &b.unset {
                headers.retain(|(k, _)| !k.eq_ignore_ascii_case(name.trim()));
            }
            for (k, v) in &b.set {
                if !seen.contains(k) {
                    headers.retain(|(h, _)| h != k);
                    seen.push(k.clone());
                }
                headers.push((k.clone(), v.clone()));
            }
        }
        headers
    }

    fn ref_served_rules(text: &str, urls: &[String]) -> Vec<Rule> {
        let blocks = header_blocks(text);
        let scopes = ref_host_scopes(&blocks);
        let mut out: Vec<Rule> = Vec::new();
        for url in urls {
            for scope in &scopes {
                let rule = (
                    url.clone(),
                    ref_served_headers_at(&blocks, &served_pathname(url), scope),
                );
                if !out.contains(&rule) {
                    out.push(rule);
                }
            }
        }
        out
    }

    fn ref_remove_blocks(text: &str, urls: &[String]) -> String {
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let mut drop = vec![false; lines.len()];
        for b in header_blocks(text)
            .into_iter()
            .filter(|b| urls.contains(&b.url))
        {
            for i in b.lines {
                if !lines[i].trim_start().starts_with('#') {
                    drop[i] = true;
                }
            }
        }
        lines
            .iter()
            .zip(&drop)
            .filter(|(_, d)| !**d)
            .map(|(l, _)| *l)
            .collect()
    }

    fn ref_fold_page_rules_why(
        current: &str,
        staged: &str,
        files: &[String],
        redirects: &str,
    ) -> (String, Vec<String>) {
        let sources = match redirect_sources(redirects) {
            Ok(sources) => sources,
            Err(from) => return (staged.to_string(), vec![format!("No page rules were folded: _redirects has the source {from}, a pattern or a URL with a host, so the URLs that redirect cannot be listed.")]),
        };
        let join = |a: &str, b: &str| {
            if a.is_empty() || a.ends_with('\n') {
                format!("{a}{b}")
            } else {
                format!("{a}\n{b}")
            }
        };
        let mut requests: Vec<(String, Option<String>)> =
            sources.into_iter().map(|s| (s, None)).collect();
        let mut pages: Vec<String> = Vec::new();
        for rel in files {
            let (urls, page) = answered_urls(rel);
            if let Some(p) = &page {
                pages.push(p.clone());
            }
            requests.extend(
                urls.into_iter()
                    .map(|u| (served_pathname(&u), page.clone())),
            );
        }
        let before_text = join(current, staged);
        let before = read_blocks(&before_text, usize::MAX);
        let may_match =
            |key: &str, req: &str| rule_matches(host_rule_path(key).unwrap_or(key), req);
        let parent_of = |url: &str| {
            let trimmed = url.strip_suffix('/').unwrap_or(url);
            trimmed[..=trimmed.rfind('/').unwrap_or(0)].to_string()
        };
        struct Folder {
            rules: usize,
            notes: Vec<(String, Vec<String>)>,
        }
        let mut folders: Vec<(String, Folder)> = Vec::new();
        fn folder<'a>(folders: &'a mut Vec<(String, Folder)>, parent: &str) -> &'a mut Folder {
            if let Some(i) = folders.iter().position(|(d, _)| d == parent) {
                return &mut folders[i].1;
            }
            folders.push((
                parent.to_string(),
                Folder {
                    rules: 0,
                    notes: Vec::new(),
                },
            ));
            &mut folders.last_mut().unwrap().1
        }
        fn note(folders: &mut Vec<(String, Folder)>, parent: &str, what: String, url: &str) {
            let f = folder(folders, parent);
            match f.notes.iter_mut().find(|(w, _)| *w == what) {
                Some((_, urls)) => {
                    if !urls.iter().any(|u| u == url) {
                        urls.push(url.to_string());
                    }
                }
                None => f.notes.push((what, vec![url.to_string()])),
            }
        }
        type Headers = Vec<(String, String)>;
        let mut buckets: Vec<(String, Headers, Vec<String>)> = Vec::new();
        let staged_blocks = read_blocks(staged, usize::MAX);
        for b in &staged_blocks {
            let url = &b.url;
            let plain = b.key.as_deref() == Some(url.as_str())
                && !url.contains(['*', ':'])
                && url.ends_with('/')
                && url != "/"
                && pages.contains(url);
            if !plain {
                continue;
            }
            let parent = parent_of(url);
            folder(&mut folders, &parent).rules += 1;
            let foldable = !b.set.is_empty()
                && b.set
                    .iter()
                    .all(|(k, _)| FOLDABLE_HEADERS.contains(&k.as_str()))
                && b.unset.is_empty()
                && b.detach_any.is_empty();
            if !foldable {
                let other: Vec<&str> = b
                    .set
                    .iter()
                    .map(|(k, _)| k.as_str())
                    .filter(|k| !FOLDABLE_HEADERS.contains(k))
                    .collect();
                let what = if !other.is_empty() {
                    format!(
                        "a header Hermet does not add to pages ({})",
                        other.join(", ")
                    )
                } else if !b.unset.is_empty() || !b.detach_any.is_empty() {
                    "a line that removes a header (! name)".to_string()
                } else {
                    "no header".to_string()
                };
                note(&mut folders, &parent, format!("has {what}"), url);
                continue;
            }
            if staged_blocks.iter().filter(|o| &o.url == url).count() > 1 {
                note(
                    &mut folders,
                    &parent,
                    "has more than one rule".to_string(),
                    url,
                );
                continue;
            }
            let variants: Vec<&String> = requests
                .iter()
                .filter(|(_, p)| p.as_ref() == Some(url))
                .map(|(r, _)| r)
                .collect();
            let matching: Vec<&str> = before
                .iter()
                .filter_map(|o| o.key.as_deref())
                .filter(|k| variants.iter().any(|v| may_match(k, v)))
                .collect();
            if matching.len() != 1 {
                match matching.iter().find(|k| **k != url.as_str()) {
                    Some(k) => note(&mut folders, &parent, format!("is also matched by the rule {k} (the page or a URL that redirects to it)"), url),
                    None => note(&mut folders, &parent, "is matched by no rule or by its own rule twice".to_string(), url),
                }
                continue;
            }
            match buckets
                .iter_mut()
                .find(|(d, set, _)| *d == parent && *set == b.set)
            {
                Some((_, _, us)) => us.push(url.clone()),
                None => buckets.push((parent, b.set.clone(), vec![url.clone()])),
            }
        }
        let differ = |a: &Headers, b: &Headers| -> String {
            let mut names: Vec<&str> = a
                .iter()
                .chain(b.iter())
                .map(|(k, _)| k.as_str())
                .filter(|k| {
                    a.iter().find(|(n, _)| n == k).map(|(_, v)| v)
                        != b.iter().find(|(n, _)| n == k).map(|(_, v)| v)
                })
                .collect();
            names.sort_unstable();
            names.dedup();
            if names.is_empty() {
                "the order of the header lines".to_string()
            } else {
                names.join(", ")
            }
        };
        let largest: Vec<bool> = buckets
            .iter()
            .enumerate()
            .map(|(i, (d, _, us))| {
                !buckets.iter().enumerate().any(|(j, (e, _, vs))| {
                    e == d && (vs.len() > us.len() || (vs.len() == us.len() && j < i))
                })
            })
            .collect();
        let scopes = ref_host_scopes(&before);
        let served_all = |blocks: &[HeaderBlock]| -> Vec<Vec<(String, String)>> {
            requests
                .iter()
                .flat_map(|(r, _)| scopes.iter().map(move |sc| (r, sc)))
                .map(|(r, sc)| ref_served_headers_at(blocks, r, sc))
                .collect()
        };
        let original = served_all(&before);
        let mut result = staged.to_string();
        let mut folded: Vec<String> = Vec::new();
        for (i, (parent, set, urls)) in buckets.iter().enumerate() {
            if urls.len() < 2 {
                if largest[i] {
                    if let Some((_, other, _)) =
                        buckets.iter().find(|(d, s, _)| d == parent && s != set)
                    {
                        note(
                            &mut folders,
                            parent,
                            format!(
                                "No two of the pages carry the same headers ({} differs)",
                                differ(set, other)
                            ),
                            "",
                        );
                    }
                }
                continue;
            }
            let pattern = format!("{parent}:p/");
            let outside: Vec<&(String, Option<String>)> = requests
                .iter()
                .filter(|(r, _)| rule_matches(&pattern, r))
                .filter(|(_, p)| !p.as_ref().is_some_and(|p| urls.contains(p)))
                .collect();
            if !outside.is_empty() {
                if largest[i] {
                    for (r, page) in outside {
                        match page {
                            Some(p) => match buckets.iter().find(|(d, s, us)| d == parent && s != set && us.contains(p)) {
                                Some((_, other, _)) => note(&mut folders, parent, format!("differs from the other pages in {}", differ(set, other)), p),
                                None if folders.iter().any(|(_, f)| f.notes.iter().any(|(_, us)| us.contains(p))) => {}
                                None if !p.ends_with('/') => note(&mut folders, parent, format!("is a page whose URL does not end with / (a file name.html, not name/index.html), and {pattern} would also match the redirect to it"), p),
                                None => note(&mut folders, parent, "is a page without a rule of this run".to_string(), p),
                            },
                            None => note(&mut folders, parent, "is a source in _redirects".to_string(), r),
                        }
                    }
                }
                continue;
            }
            if let Some((name, _)) = set.iter().find(|(_, value)| value.contains(":p")) {
                note(
                    &mut folders,
                    parent,
                    format!("Cloudflare would replace :p in the {name} header"),
                    "",
                );
                continue;
            }
            let trial = join(
                &ref_remove_blocks(&result, urls),
                &format_rule(&pattern, set),
            );
            if served_all(&read_blocks(&join(current, &trial), usize::MAX)) == original {
                result = trial;
                folded.push(parent.clone());
            } else {
                note(&mut folders, parent, "would be answered with other headers after folding (another rule matches there)".to_string(), &pattern);
            }
        }
        let mut left: Vec<(String, Folder)> = folders
            .into_iter()
            .filter(|(d, f)| f.rules >= 2 && !f.notes.is_empty() && !folded.contains(d))
            .collect();
        left.sort_by(|a, b| b.1.rules.cmp(&a.1.rules).then_with(|| a.0.cmp(&b.0)));
        let why = left
            .into_iter()
            .map(|(parent, f)| {
                let notes: Vec<String> = f
                    .notes
                    .iter()
                    .map(|(what, urls)| {
                        let named = urls
                            .iter()
                            .take(UNFOLDED_NAMED)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ");
                        let more = urls.len().saturating_sub(UNFOLDED_NAMED);
                        match (urls.len(), more) {
                            (1, _) if urls[0].is_empty() => what.clone(),
                            (1, _) => format!("{named} {what}"),
                            (_, 0) => format!("{named}: each {what}"),
                            _ => format!("{named} and {more} more: each {what}"),
                        }
                    })
                    .collect();
                format!(
                    "The {} page rules under {parent} were not folded into {parent}:p/. {}.",
                    f.rules,
                    notes.join("; ")
                )
            })
            .collect();
        (result, why)
    }

    fn build_synthetic_site(
        pages: usize,
        folders: usize,
        with_hosts: bool,
        per_page_sw_version: bool,
    ) -> (String, String, Vec<String>, String) {
        let mut current = format!(
            "/assets/*\n  Cache-Control: public, max-age=31536000, immutable\n{}{}",
            svg_rule(),
            xml_rule()
        );
        if with_hosts {
            current.push_str("https://preview.example/assets/*\n  X-Robots-Tag: noindex\nhttps://cdn.example/static/*\n  Cache-Control: public, max-age=3600\n");
        }
        let mut files: Vec<String> = vec![
            "assets/app.js".into(),
            "favicon.svg".into(),
            "sitemap.xml".into(),
            "index.html".into(),
        ];
        let mut staged = String::from("/\n  Content-Security-Policy: default-src 'none'\n  X-Content-Type-Options: nosniff\n  Referrer-Policy: strict-origin-when-cross-origin\n  Cache-Control: private, no-store\n");
        for i in 0..pages {
            let folder = i % folders;
            let rel = format!("sec-{folder:02}/page-{i:04}/index.html");
            let url = format!("/sec-{folder:02}/page-{i:04}/");
            files.push(rel);
            staged.push_str(&format!("{url}\n  Content-Security-Policy: default-src 'none'\n  X-Content-Type-Options: nosniff\n  Referrer-Policy: strict-origin-when-cross-origin\n  Cache-Control: private, no-store\n"));
            if per_page_sw_version {
                staged.push_str(&format!("  Hermet-SW-Version: v-{i:04}\n"));
            } else {
                staged.push_str("  Hermet-SW-Version: v-shared\n");
            }
        }
        let redirects = String::from("/legacy/old/ /sec-00/page-0000/ 301\n");
        (current, staged, files, redirects)
    }

    /// Equivalence tests comparing indexed `ConfiguredRules`, `served_rules`, `HeaderValidator`,
    /// and `fold_page_rules_why` against reference brute-force implementations across edge cases.
    #[test]
    fn indexed_rules_and_folding_match_reference_on_edge_cases() {
        let h = "  Content-Security-Policy: default-src 'none'\n  X-Content-Type-Options: nosniff\n  Cache-Control: private, no-store\n";
        let page = |u: &str| format!("{u}\n{h}");

        // 1. Overlapping wildcards, duplicate URLs (later replaces earlier at first-seen slot), host-scoped rules, comments, %2F redirects
        let current = format!(
            "# site headers\n/assets/*\n  Cache-Control: public\n/dup/\n  X-Order: first\n/dup/*\n  X-Wild: 1\n/dup/?v=1\n  X-Order: replaced\n  X-Extra: yes\nhttps://one.example/docs/*\n  X-Host: one\nhttps://two.example/docs/a/\n  ! Cache-Control\n  X-Host: two\nhttps://one.example/docs/a/\n  X-Host-Exact: 1\n/overlap/*\n  X-Overlap: 1\n{}",
            svg_rule()
        );
        let staged = format!(
            "# generated rules\n{}\n# comment inside block\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n",
            page("/"),
            page("/blog/a/"),
            page("/blog/b/"),
            page("/docs/a/"),
            page("/docs/b/"),
            page("/overlap/a/"),
            page("/overlap/b/"),
            page("/redir/a/"),
            page("/redir/b/"),
            "/sw/a/\n  Content-Security-Policy: default-src 'none'\n  Hermet-SW-Version: v1\n/sw/b/\n  Content-Security-Policy: default-src 'none'\n  Hermet-SW-Version: v2\n",
        );
        let files: Vec<String> = [
            "assets/app.js",
            "favicon.svg",
            "index.html",
            "blog/a/index.html",
            "blog/b/index.html",
            "docs/a/index.html",
            "docs/b/index.html",
            "overlap/a/index.html",
            "overlap/b/index.html",
            "redir/a/index.html",
            "redir/b/index.html",
            "sw/a/index.html",
            "sw/b/index.html",
            "flat.html",
        ]
        .map(String::from)
        .to_vec();
        let redirects =
            "# comment\n/redir/old%2F/ /redir/a/ 302\n/legacy/x/../y/?q=1 /blog/a/ 301 # note\n";

        assert_eq!(
            fold_page_rules_why(&current, &staged, &files, redirects),
            ref_fold_page_rules_why(&current, &staged, &files, redirects)
        );

        // 2. Service Worker shared version (second pass)
        let staged_shared = staged
            .replace("Hermet-SW-Version: v1", "Hermet-SW-Version: shared")
            .replace("Hermet-SW-Version: v2", "Hermet-SW-Version: shared");
        assert_eq!(
            fold_page_rules_why(&current, &staged_shared, &files, redirects),
            ref_fold_page_rules_why(&current, &staged_shared, &files, redirects)
        );

        // 3. Duplicate URL in staged, non-foldable headers, removal lines, and mixed header order
        let tricky_staged = format!(
            "{}{}{}/a/\n  Cache-Control: private, no-store\n  Content-Security-Policy: default-src 'none'\n/b/\n{h}  Permissions-Policy: camera=()\n/c/\n{h}  ! X-Robots-Tag\n/d/\n{h}/d/\n{h}",
            page("/g/1/"),
            page("/g/2/"),
            page("/g/3/"),
        );
        let tricky_files: Vec<String> = [
            "g/1/index.html",
            "g/2/index.html",
            "g/3/index.html",
            "a/index.html",
            "b/index.html",
            "c/index.html",
            "d/index.html",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            fold_page_rules_why("", &tricky_staged, &tricky_files, ""),
            ref_fold_page_rules_why("", &tricky_staged, &tricky_files, "")
        );

        // 4. served_rules and HeaderValidator equivalence (including duplicate urls in input, host scopes, duplicate keys, and CSP detach ordering)
        let combined = format!(
            "{current}\n{staged}\n/detach/exact/\n  ! Content-Security-Policy\n/detach/*\n  ! Content-Security-Policy\nhttps://one.example/detach/host/\n  ! Content-Security-Policy\n/detach/host/\n  ! Content-Security-Policy\n"
        );
        let check_urls: Vec<String> = [
            "/",
            "/blog/a/",
            "/blog/a/",
            "/docs/a/",
            "/docs/b/",
            "/dup/",
            "/dup/x/",
            "/overlap/a/",
            "/detach/exact/",
            "/detach/other/",
            "/detach/host/",
            "/non-ascii/日本/",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            served_rules(&combined, &check_urls),
            ref_served_rules(&combined, &check_urls)
        );

        let validator = HeaderValidator::new(&combined);
        let blocks = header_blocks(&combined);
        assert_eq!(
            validator.served_rules(&check_urls),
            ref_served_rules(&combined, &check_urls)
        );
        for url in &check_urls {
            let expected = csp_detach_problem(url, &combined);
            assert_eq!(
                validator.csp_detach_problem(url),
                expected,
                "HeaderValidator mismatch for {url}"
            );
            assert_eq!(
                csp_detach_problem_in(url, &blocks),
                expected,
                "csp_detach_problem_in mismatch for {url}"
            );
        }
    }

    /// Reference implementation of `document_problem` that linearly scans `header_blocks` and uses `ref_served_headers_at`.
    fn ref_document_problem(path: &str, headers_text: &str, kind: &Restricted) -> Option<String> {
        let Restricted {
            what,
            ext,
            url,
            csp,
            rule,
        } = kind;
        if !path.ends_with(ext) {
            return Some(format!("{path}: use a lowercase {ext} extension (otherwise the {what} rule {url} does not match)"));
        }
        let blocks = header_blocks(headers_text);
        let req = served_pathname(path);
        for b in &blocks {
            let Some(key) = b.key.as_deref() else {
                continue;
            };
            if let Some(name) = b
                .detach_any
                .iter()
                .find(|n| *n == "content-security-policy" || *n == "x-content-type-options")
            {
                if rule_matches(host_rule_path(key).unwrap_or(key), &req) {
                    return Some(format!("{path}: the _headers rule {} removes {name} (an {what} opened directly is a document in which scripts can run, so it must not be removed)", b.url));
                }
            }
        }
        if ref_host_scopes(&blocks)
            .iter()
            .any(|scope| !document_headers_ok(&ref_served_headers_at(&blocks, &req, scope), csp))
        {
            return Some(format!(
                "{path}: the required restriction is not applied to this {what} (no rule, an invalid rule URL, replaced by a later rule with the same URL, another rule setting X-Content-Type-Options to a value other than nosniff, and so on). _headers needs the following rule (Hermet's build and static generation add it automatically):\n{}",
                rule()
            ));
        }
        None
    }

    #[test]
    fn header_validator_svg_and_xml_problem_match_free_functions_and_reference() {
        let headers = format!(
            "\
{svg}{xml}\
/dup/icon.svg
  X-Content-Type-Options: sniff
/dup/icon.svg
  X-Content-Type-Options: nosniff
/dup/broken.svg
  X-Content-Type-Options: nosniff
/dup/broken.svg
  X-Content-Type-Options: sniff
https://one.example/host/bad.svg
  X-Content-Type-Options: sniff
https://two.example/host/ok.svg
  X-Extra: yes
https://one.example/host/feed.xml
  X-Content-Type-Options: sniff
/detach/both-xcto-first.svg
  ! X-Content-Type-Options
  ! Content-Security-Policy
/detach/both-csp-first.xml
  ! Content-Security-Policy
  ! X-Content-Type-Options
/detach/wild/*
  ! X-Content-Type-Options
/detach/wild/exact.svg
  ! Content-Security-Policy
/detach/exact-before-wild.xml
  ! X-Content-Type-Options
/detach/exact-before-*.xml
  ! Content-Security-Policy
https://one.example/detach/host-only.svg
  !Content-Security-Policy
/param/:dir/doc.xml
  X-Content-Type-Options: sniff
",
            svg = svg_rule(),
            xml = xml_rule(),
        );
        let validator = HeaderValidator::new(&headers);

        let svg_paths = [
            "/favicon.svg",
            "/favicon.SVG",
            "/dup/icon.svg",
            "/dup/broken.svg",
            "/host/bad.svg",
            "/host/ok.svg",
            "/detach/both-xcto-first.svg",
            "/detach/wild/exact.svg",
            "/detach/wild/other.svg",
            "/detach/host-only.svg",
            "/a b.svg",
        ];
        for path in svg_paths {
            let expected_ref = ref_document_problem(path, &headers, &SVG_RESTRICTED);
            assert_eq!(
                svg_problem(path, &headers),
                expected_ref,
                "svg_problem mismatch for {path}"
            );
            assert_eq!(
                validator.svg_problem(path),
                expected_ref,
                "HeaderValidator::svg_problem mismatch for {path}"
            );
        }

        let xml_paths = [
            "/sitemap.xml",
            "/sitemap.XML",
            "/host/feed.xml",
            "/detach/both-csp-first.xml",
            "/detach/wild/feed.xml",
            "/detach/exact-before-wild.xml",
            "/param/a/doc.xml",
            "/param/a/b/doc.xml",
        ];
        for path in xml_paths {
            let expected_ref = ref_document_problem(path, &headers, &XML_RESTRICTED);
            assert_eq!(
                xml_problem(path, &headers),
                expected_ref,
                "xml_problem mismatch for {path}"
            );
            assert_eq!(
                validator.xml_problem(path),
                expected_ref,
                "HeaderValidator::xml_problem mismatch for {path}"
            );
        }

        // Spot-check specific behaviors to ensure the fixture actually exercised each branch
        assert_eq!(validator.svg_problem("/favicon.svg"), None);
        assert!(validator
            .svg_problem("/favicon.SVG")
            .unwrap()
            .contains("lowercase"));
        assert_eq!(validator.svg_problem("/dup/icon.svg"), None);
        assert!(validator
            .svg_problem("/dup/broken.svg")
            .unwrap()
            .contains("required restriction"));
        assert!(validator
            .svg_problem("/host/bad.svg")
            .unwrap()
            .contains("required restriction"));
        assert_eq!(validator.svg_problem("/host/ok.svg"), None);
        assert!(validator
            .svg_problem("/detach/both-xcto-first.svg")
            .unwrap()
            .contains("removes x-content-type-options"));
        assert!(validator
            .svg_problem("/detach/wild/exact.svg")
            .unwrap()
            .contains("removes x-content-type-options"));
        assert!(validator
            .svg_problem("/detach/host-only.svg")
            .unwrap()
            .contains("removes content-security-policy"));
        assert_eq!(validator.xml_problem("/sitemap.xml"), None);
        assert!(validator
            .xml_problem("/sitemap.XML")
            .unwrap()
            .contains("lowercase"));
        assert!(validator
            .xml_problem("/detach/both-csp-first.xml")
            .unwrap()
            .contains("removes content-security-policy"));
        assert!(validator
            .xml_problem("/detach/exact-before-wild.xml")
            .unwrap()
            .contains("removes x-content-type-options"));
        assert!(validator
            .xml_problem("/param/a/doc.xml")
            .unwrap()
            .contains("required restriction"));
        assert_eq!(validator.xml_problem("/param/a/b/doc.xml"), None);
    }

    /// Scaling regression test: folding 350 pages across 20 folders must stay fast and not regress to cubic runtime.
    #[test]
    fn fold_page_rules_scales_past_300_pages() {
        let (current, staged, files, redirects) = build_synthetic_site(350, 20, true, false);
        let start = std::time::Instant::now();
        let (folded, why) = fold_page_rules_why(&current, &staged, &files, &redirects);
        let elapsed = start.elapsed();
        assert!(why.is_empty(), "expected all folders to fold: {why:?}");
        let rule_count = parse_headers(&format!("{current}{folded}")).len();
        assert!(
            rule_count <= HEADERS_MAX_RULES,
            "expected <= {HEADERS_MAX_RULES} rules after folding, got {rule_count}"
        );
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "folding 350 pages took {elapsed:?}, possible algorithmic regression"
        );
    }

    /// Differential test verifying `ConfiguredRules` (exact map, parameter segment trie, and `*` wildcard fallback)
    /// matches `ref_served_headers_at` on exact, pure `:name`, multi-segment `:folder/:page`, partial `:file.svg`,
    /// `*` wildcards, duplicate keys, host scopes, and rule application order.
    #[test]
    fn configured_rules_param_trie_matches_reference_order_and_patterns() {
        let headers = "\
/:a/:b/
  X-Order: root-two-param
/docs/:p/
  X-Order: docs-one-param
  X-Docs: 1
/docs/special/
  X-Order: docs-exact
/docs/*
  X-Order: docs-star
  X-Star: yes
/docs/v:ver/item/
  X-Order: partial-ver
/docs/:folder/:page/
  X-Order: docs-two-param
https://one.example/docs/:p/
  ! X-Docs
  X-Order: host-one-param
https://two.example/docs/v:ver/:file.html
  X-Order: host-two-partial
/docs/:p/
  X-Order: docs-one-param-replaced
  X-Docs: 2
/:123/literal/
  X-Order: numeric-colon-literal
";
        let blocks = read_blocks(headers, usize::MAX);
        let index = ConfiguredRules::from_blocks(&blocks);
        let scopes = index.host_scopes();
        assert_eq!(scopes, ref_host_scopes(&blocks));

        let paths = [
            "/",
            "//",
            "/a/b/",
            "/a/b",
            "/a//",
            "/docs/a/",
            "/docs/special/",
            "/docs/v2/item/",
            "/docs/v2/other/",
            "/docs/v2/index.html",
            "/docs/v/item/",
            "/docs//item/",
            "/docs/a/b/",
            "/docs/a/b/c/",
            "/:123/literal/",
            "/999/literal/",
            "/non-ascii/日本/",
        ];
        for path in paths {
            let req = served_pathname(path);
            for scope in &scopes {
                assert_eq!(
                    index.served_headers_at(&req, scope),
                    ref_served_headers_at(&blocks, &req, scope),
                    "mismatch for path={path:?} scope={scope:?}"
                );
            }
        }
    }

    /// Covers both pass 1 (`:p`) and pass 2 (`:folder/:page`) folding with mixed exact rules, `*` wildcards,
    /// host-scoped rules, `#` comments, and batch-split failures in both passes.
    #[test]
    fn fold_pass1_and_pass2_with_mixed_rules_hosts_and_batch_splits() {
        let long = format!("  Cache-Control: {}\n", "x".repeat(1100)).repeat(2);
        let current = format!(
            "# site rules\n/assets/*\n  Cache-Control: public, max-age=31536000\nhttps://preview.example/assets/*\n  X-Robots-Tag: noindex\nhttps://cdn.example/static/:file\n  X-Cdn: 1\n{}",
            svg_rule()
        );
        let mut files: Vec<String> = vec![
            "assets/app.js".into(),
            "favicon.svg".into(),
            "static/logo.png".into(),
        ];
        let mut staged = String::from("# generated page rules\n");
        // 60 groups x 2 folders x 2 pages = 240 pages (> 100 after pass 1, triggering pass 2).
        // Group 30 has a combined >2000-char Cache-Control header, causing batch-split isolation in both passes.
        for g in 0..60 {
            for f in 0..2 {
                for p in 0..2 {
                    let path = format!("/g{g:02}/f{f}/p{p}/");
                    files.push(output_file(&path).unwrap());
                    if g == 30 && f == 0 && p == 0 {
                        staged.push_str("# keep this comment\n");
                    }
                    staged.push_str(&format!("{path}\n"));
                    if g == 30 {
                        staged.push_str(&long);
                    } else {
                        staged.push_str("  Content-Security-Policy: default-src 'none'\n  Cache-Control: no-cache\n");
                    }
                }
            }
        }
        // Pass 1 differential check against brute-force reference on a subset (groups 29..32)
        let small_files: Vec<String> = files
            .iter()
            .filter(|f| {
                !f.starts_with('g')
                    || f.starts_with("g29/")
                    || f.starts_with("g30/")
                    || f.starts_with("g31/")
            })
            .cloned()
            .collect();
        let mut small_staged = String::from("# generated page rules\n");
        for g in 29..=31 {
            for f in 0..2 {
                for p in 0..2 {
                    let path = format!("/g{g:02}/f{f}/p{p}/");
                    small_staged.push_str(&format!("{path}\n"));
                    if g == 30 {
                        small_staged.push_str(&long);
                    } else {
                        small_staged.push_str("  Content-Security-Policy: default-src 'none'\n  Cache-Control: no-cache\n");
                    }
                }
            }
        }
        assert_eq!(
            fold_page_rules_why(&current, &small_staged, &small_files, ""),
            ref_fold_page_rules_why(&current, &small_staged, &small_files, "")
        );

        // Full pass 1 + pass 2 with batch splits
        let (folded, why) = fold_page_rules_for_build(&current, &staged, &files, "");
        assert!(folded.contains("# generated page rules\n"));
        assert!(folded.contains("# keep this comment\n"));
        assert_eq!(folded.matches("/:folder/:page/\n").count(), 59);
        assert!(!folded.contains("/g30/:folder/:page/\n"));
        assert!(folded.contains("/g30/f0/p0/\n") && folded.contains("/g30/f1/p1/\n"));
        assert!(
            why.iter()
                .any(|m| m.contains("/g30/:folder/:page/")
                    && m.contains("served headers would change")),
            "{why:?}"
        );

        // Verify served headers match original for all pages across all host scopes
        let before_blocks = read_blocks(&format!("{current}{staged}"), usize::MAX);
        let after_blocks = read_blocks(&format!("{current}{folded}"), usize::MAX);
        let before_idx = ConfiguredRules::from_blocks(&before_blocks);
        let after_idx = ConfiguredRules::from_blocks(&after_blocks);
        for scope in before_idx.host_scopes() {
            for path in [
                "/g00/f0/p0/",
                "/g30/f0/p0/",
                "/g59/f1/p1/",
                "/assets/app.js",
                "/favicon.svg",
                "/static/logo.png",
            ] {
                assert_eq!(
                    before_idx.served_headers(path, &scope),
                    after_idx.served_headers(path, &scope),
                    "{path} {scope:?}"
                );
            }
        }
    }

    /// Scaling regression test for `fold_page_rules_for_build` exercising both pass 1 (`:p`) and pass 2 (`:folder/:page`)
    /// with 600 pages across 150 directories and host-scoped site rules.
    #[test]
    fn fold_page_rules_for_build_scales_both_passes() {
        let current = format!(
            "/assets/*\n  Cache-Control: public, max-age=31536000, immutable\nhttps://preview.example/assets/*\n  X-Robots-Tag: noindex\n{}{}",
            svg_rule(),
            xml_rule()
        );
        let mut files: Vec<String> = vec![
            "assets/app.js".into(),
            "favicon.svg".into(),
            "sitemap.xml".into(),
        ];
        let mut staged = String::new();
        for g in 0..50 {
            for f in 0..3 {
                for p in 0..4 {
                    let path = format!("/g{g:02}/f{f}/p{p}/");
                    files.push(output_file(&path).unwrap());
                    staged.push_str(&format!(
                        "{path}\n  Content-Security-Policy: default-src 'none'\n  X-Content-Type-Options: nosniff\n  Referrer-Policy: strict-origin-when-cross-origin\n  Cache-Control: private, no-store\n"
                    ));
                }
            }
        }
        let start = std::time::Instant::now();
        let (folded, why) =
            fold_page_rules_for_build(&current, &staged, &files, "/legacy/old/ /g00/f0/p0/ 301\n");
        let elapsed = start.elapsed();
        assert!(why.is_empty(), "expected all groups to fold: {why:?}");
        assert_eq!(parse_headers(&folded).len(), 50);
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "folding 600 pages across 150 dirs took {elapsed:?}"
        );
    }

    /// Reproducible release benchmark comparing reference brute-force vs indexed `fold_page_rules_why` and `served_rules`
    /// at 200, 350, and 500 prerendered pages across 10–25 folders (with/without host-scoped rules and Service Worker two-pass folding).
    /// Run: `cargo test --release -p hermet-syntax prerender_fold_and_served_rules_bench -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn prerender_fold_and_served_rules_bench() {
        for (pages, folders) in [(200, 10), (350, 18), (500, 25)] {
            for (label, with_hosts, sw_two_pass) in [
                ("plain", false, false),
                ("host-scoped", true, false),
                ("sw-two-pass", true, true),
            ] {
                let (current, staged_pass1, files, redirects) =
                    build_synthetic_site(pages, folders, with_hosts, sw_two_pass);
                let staged_pass2 = staged_pass1
                    .lines()
                    .map(|l| {
                        if l.trim_start().starts_with("Hermet-SW-Version:") {
                            "  Hermet-SW-Version: v-shared"
                        } else {
                            l
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
                    + "\n";

                let t_opt = std::time::Instant::now();
                let opt_res1 = fold_page_rules_why(&current, &staged_pass1, &files, &redirects);
                let opt_res2 = if sw_two_pass {
                    Some(fold_page_rules_why(
                        &current,
                        &staged_pass2,
                        &files,
                        &redirects,
                    ))
                } else {
                    None
                };
                let opt_ms = t_opt.elapsed().as_secs_f64() * 1000.0;

                // At 500 pages with 4 host scopes, the cubic brute-force reference takes minutes; run it for all sizes on `plain` and up to 350 pages on multi-host modes.
                if !with_hosts || pages <= 350 {
                    let t_ref = std::time::Instant::now();
                    let ref_res1 =
                        ref_fold_page_rules_why(&current, &staged_pass1, &files, &redirects);
                    let ref_res2 = if sw_two_pass {
                        Some(ref_fold_page_rules_why(
                            &current,
                            &staged_pass2,
                            &files,
                            &redirects,
                        ))
                    } else {
                        None
                    };
                    let ref_ms = t_ref.elapsed().as_secs_f64() * 1000.0;

                    assert_eq!(
                        opt_res1, ref_res1,
                        "pass 1 mismatch ({pages} pages, {label})"
                    );
                    assert_eq!(
                        opt_res2, ref_res2,
                        "pass 2 mismatch ({pages} pages, {label})"
                    );

                    let speedup = ref_ms / opt_ms.max(0.001);
                    eprintln!("[fold_page_rules_why] pages={pages:3} folders={folders:2} mode={label:11} ref={ref_ms:9.2} ms  opt={opt_ms:7.2} ms  speedup={speedup:6.1}x");
                } else {
                    eprintln!("[fold_page_rules_why] pages={pages:3} folders={folders:2} mode={label:11} ref=(skipped)     opt={opt_ms:7.2} ms");
                }

                if !sw_two_pass {
                    let combined = format!("{current}{}", opt_res1.0);
                    let urls: Vec<String> = files.iter().filter_map(|f| served_url(f)).collect();

                    let t_sref = std::time::Instant::now();
                    let sref = ref_served_rules(&combined, &urls);
                    let sref_ms = t_sref.elapsed().as_secs_f64() * 1000.0;

                    let t_sopt = std::time::Instant::now();
                    let sopt = served_rules(&combined, &urls);
                    let sopt_ms = t_sopt.elapsed().as_secs_f64() * 1000.0;

                    assert_eq!(sopt, sref, "served_rules mismatch ({pages} pages, {label})");
                    let s_speedup = sref_ms / sopt_ms.max(0.001);
                    eprintln!("[served_rules]        pages={pages:3} folders={folders:2} mode={label:11} ref={sref_ms:9.2} ms  opt={sopt_ms:7.2} ms  speedup={s_speedup:6.1}x");
                }
            }
        }
    }

    #[test]
    fn scan_filtered_matches_scan_on_edge_cases() {
        let cases: &[(&str, &[&str])] = &[
            // Mixed-case tags, duplicate attributes (first wins), quoted/unquoted/boolean/`=`-leading attrs, entities
            (
                concat!(
                    "<!DOCTYPE html><?xml version=\"1.0\"?>",
                    "<!-- <script>ignored()</script> -->",
                    "<!--><IMG SRC='/a.png' src='/b.png' ALT=\"x>y\" =weird data-q='a&amp;b&#47;c&#x2f;d&#X2F;&unknown;'>",
                    "<!---><LiNk ReL=\"canonical\" REL=\"alternate\" Href=/page?x=1&amp;y=2>",
                    "<div class=\"skip\" title=\"<img src='/nope.png'>\">a < b <123> < img></div>",
                    "<SCRIPT DEFER type=\"text/javascript\">var x = 1; // </scripty> still inside</SCRIPT>",
                    "<StYlE>body{background:url(/bg.png)}</StYlE>",
                    "<img src=>",
                    "<source srcset='/a.png 1x, /b.png 2x'>",
                    "<!-- unclosed comment <img src='/never.png'>"
                ),
                &["script", "style", "img", "source", "link"],
            ),
            // Unclosed quoted attribute at EOF
            ("<div title=\"skip\"><IMG src=\"/eof", &["img"]),
            // Empty filter list matches nothing
            ("<script>1</script><img src='/a.png'><link rel='canonical'>", &[]),
        ];

        for (html, tags) in cases {
            let expected: Vec<Element> = scan(html)
                .into_iter()
                .filter(|e| tags.contains(&e.name.as_str()))
                .collect();
            let mut actual = Vec::new();
            let flow = scan_filtered(html, tags, |el| {
                let mut attrs: Vec<(String, String)> = Vec::new();
                for (k, _) in el.raw_attrs() {
                    if !attrs.iter().any(|(seen, _)| seen.eq_ignore_ascii_case(k)) {
                        let val = el.attr(k).expect("present attribute");
                        attrs.push((k.to_ascii_lowercase(), val.into_owned()));
                    }
                }
                actual.push(Element {
                    name: el.name.to_ascii_lowercase(),
                    attrs,
                    content: el.content.map(str::to_string),
                });
                ControlFlow::<()>::Continue(())
            });
            assert!(flow.is_continue());
            assert_eq!(actual, expected, "mismatch for tags={tags:?} html={html:?}");
        }

        // Verify lazy Cow borrowing vs owned decoding
        let html = "<img src=\"/plain.png\" alt=\"a&amp;b\" SRC=\"/dup.png\">";
        let _ = scan_filtered(html, &["img"], |el| {
            assert!(matches!(el.attr("src"), Some(Cow::Borrowed("/plain.png"))));
            assert!(matches!(el.attr("alt"), Some(Cow::Owned(ref s)) if s == "a&b"));
            assert!(el.has_attr("SRC"));
            assert!(!el.has_attr("srcset"));
            ControlFlow::<()>::Continue(())
        });
    }

    #[test]
    fn scan_filtered_handles_all_raw_text_elements_and_eof_edge_cases() {
        for raw in RAW_TEXT {
            let upper = raw.to_ascii_uppercase();
            // 1. Partial end-tag match (e.g. `</scripty>`) does not close; mixed-case closing tag does.
            let html = format!(
                "<{upper} data-k=\"v\">before</{raw}y><img src=\"/inside.png\">after</{upper} \t><img src=\"/after.png\">"
            );
            // When the RAW_TEXT tag itself is matched:
            let expected_self: Vec<Element> =
                scan(&html).into_iter().filter(|e| e.name == raw).collect();
            let mut actual_self = Vec::new();
            let _ = scan_filtered(&html, &[raw], |el| {
                actual_self.push((el.name.to_ascii_lowercase(), el.content.map(str::to_string)));
                ControlFlow::<()>::Continue(())
            });
            assert_eq!(actual_self.len(), 1, "{raw}");
            assert_eq!(actual_self[0].0, expected_self[0].name, "{raw}");
            assert_eq!(actual_self[0].1, expected_self[0].content, "{raw}");
            assert_eq!(
                actual_self[0].1.as_deref(),
                Some(&*format!("before</{raw}y><img src=\"/inside.png\">after")),
                "{raw}"
            );

            // When the RAW_TEXT tag is SKIPPED, tags inside its body must still be skipped while downstream tags match:
            let mut imgs = Vec::new();
            let _ = scan_filtered(&html, &["img"], |el| {
                imgs.push(el.attr("src").unwrap().into_owned());
                ControlFlow::<()>::Continue(())
            });
            assert_eq!(
                imgs,
                vec!["/after.png"],
                "skipped RAW_TEXT <{raw}> leaked inner tag or shifted boundary"
            );

            // 2. Closing tag at EOF without `>`
            let eof_close = format!("<{raw}>body</{upper}");
            let expected_eof = scan(&eof_close);
            let mut actual_eof = None;
            let _ = scan_filtered(&eof_close, &[raw], |el| {
                actual_eof = el.content.map(str::to_string);
                ControlFlow::<()>::Continue(())
            });
            assert_eq!(actual_eof, expected_eof[0].content, "EOF close for <{raw}>");
            assert_eq!(actual_eof.as_deref(), Some("body"), "EOF close for <{raw}>");

            // 3. Truncated / missing closing tag at EOF
            let truncated = format!("<{raw}>body</{}", &raw[..raw.len() - 1]);
            let expected_trunc = scan(&truncated);
            let mut actual_trunc = None;
            let _ = scan_filtered(&truncated, &[raw], |el| {
                actual_trunc = el.content.map(str::to_string);
                ControlFlow::<()>::Continue(())
            });
            assert_eq!(
                actual_trunc, expected_trunc[0].content,
                "truncated EOF for <{raw}>"
            );
            assert_eq!(
                actual_trunc.as_deref(),
                Some(&*format!("body</{}", &raw[..raw.len() - 1])),
                "truncated EOF for <{raw}>"
            );
        }
    }

    #[test]
    fn scan_filtered_supports_early_stop() {
        let html = "<link rel=\"stylesheet\" href=\"/a.css\"><link rel=\"canonical\" href=\"/p\"><link rel=\"alternate\" href=\"/fr\">";
        let mut visited = 0usize;
        let result = scan_filtered(html, &["link"], |el| {
            visited += 1;
            if el.attr("rel").as_deref() == Some("canonical") {
                ControlFlow::Break(el.attr("href").unwrap().into_owned())
            } else {
                ControlFlow::Continue(())
            }
        });
        assert_eq!(visited, 2);
        assert_eq!(result, ControlFlow::Break("/p".to_string()));
    }
}
