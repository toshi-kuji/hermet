//! Route matching. Handles only shapes like `/products/{id}`.

/// Values taken from the path. Received by Load and by an Island's Render.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RouteParams(Vec<(String, String)>);

impl RouteParams {
    /// Every value, as (name, value), in the order of the route's pattern.
    pub(crate) fn pairs(&self) -> &[(String, String)] {
        &self.0
    }

    /// The value of a name, if the route has it. For a value that may or may not be there: an Island in a shared layout
    /// that looks at `slug` only on the pages that have one.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// The value of a name the route must have: `let tag = params.require("tag")?;`. If the route has no such name (the
    /// name here and the `{name}` in the manifest differ), this is an error that says so, with the names the route does
    /// have. With `get(…).unwrap_or_default()` the same mistake gives an empty value, and a page that exists answers 404
    /// as if it did not.
    ///
    /// The mistake is found when the entry point runs, not at build time. Each caller handles the error its usual way: a
    /// page's `load` answers 500 and logs `load <path>: …`; a Server Island fails alone ("Could not load." in its place,
    /// `island <name>: …` in the log) and the rest of the page is served; a handler of `Api::get` answers 500.
    pub fn require(&self, name: &str) -> Result<&str, MissingRouteParam> {
        self.get(name).ok_or_else(|| MissingRouteParam {
            name: name.to_string(),
            has: self.0.iter().map(|(k, _)| k.clone()).collect(),
        })
    }
}

/// [`RouteParams::require`] asked for a name the route does not have. Converts to the error of a `load` or an Island
/// (`hermet::Result`) and to [`Reject`](crate::Reject) with `?`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingRouteParam {
    name: String,
    has: Vec<String>,
}

impl std::fmt::Display for MissingRouteParam {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "no route parameter {:?}", self.name)?;
        if self.has.is_empty() {
            write!(f, " (the route has none)")
        } else {
            write!(f, " (the route has: {})", self.has.join(", "))
        }
    }
}

impl std::error::Error for MissingRouteParam {}

/// Normalizes a path to one spelling (plan 7.2). Uppercases the hex in `%xx`, and decodes `%xx` that stands for a character a
/// path segment holds as it is: alphanumerics, `- . _ ~`, and `! $ & ' ( ) * + , ; = : @` (RFC 3986 `pchar`; the URL parser
/// of browsers and of Workers leaves these unencoded, so the 308 to the decoded form does not come back encoded). The last
/// group was added 2026-11-28 (review): a `{param}` value is decoded, so `/tags/c%2B%2B` and `/tags/c++` are the same page,
/// and as two spellings they were two cache entries, of which `Purge::Page` reached one. `%2F` (`/`) stays encoded.
/// If the same path could be written two ways, both the cache key and the tag used for purge would split in two.
/// The Gate redirects requests for a path that differs from the normalized form to the normalized form with a 308.
pub fn normalize_path(path: &str) -> String {
    let b = path.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = String::with_capacity(path.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                let v = h << 4 | l;
                if v.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@".contains(&v) {
                    out.push(v as char);
                } else {
                    out.push_str(&format!("%{v:02X}"));
                }
                i += 3;
                continue;
            }
        }
        // The path is ASCII (browsers and URL parsers turn everything else into %xx). Just in case, non-ASCII characters are copied as is
        let ch = path[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// The value of a `{param}` segment: the `%xx` of the path turned back into text (`c%2B%2B` is `c++`, `%E6%86%B2%E6%B3%95`
/// is `憲法`). `None`, so the route does not match and the path is 404, if the bytes are not UTF-8, or if the value would
/// hold a `/` (`%2F`), a `\`, or a control character (a NUL, a line break, a tab): a value is one segment of text, and a
/// site that builds a path, a key, a header or a log line from it gets no separator it did not write. (`LocalUrl`
/// refuses `\` and control characters for the same reason.)
/// A `%` not followed by two hex digits stays as it is. `+` is not a space in a path.
fn decode_segment(segment: &str) -> Option<String> {
    let b = segment.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    if out
        .iter()
        .any(|&c| c == b'/' || c == b'\\' || c < 0x20 || c == 0x7f)
    {
        return None;
    }
    // U+0080 to U+009F are control characters too (two bytes in UTF-8)
    String::from_utf8(out)
        .ok()
        .filter(|value| !value.chars().any(char::is_control))
}

#[derive(Debug, Clone)]
enum Segment {
    Fixed(String),
    Param(String),
}

#[derive(Debug, Clone)]
pub struct Pattern(Vec<Segment>);

/// Path prefixes Hermet uses (`/assets/`: hashed assets, `/__hermet/`: the entry point between the Gate and the Shared Renderer).
/// The manifest cannot place routes here, and the Gate does not send requests under them to page matching.
pub const RESERVED_SEGMENTS: [&str; 3] = ["assets", "static", "__hermet"];

/// Whether the path is one Hermet uses (`/assets`, `/static`, `/__hermet`, and below). `/static/` holds public files (served by Static Assets before the Gate).
pub fn reserved_path(path: &str) -> bool {
    let first = path
        .strip_prefix('/')
        .and_then(|p| p.split('/').next())
        .unwrap_or("");
    RESERVED_SEGMENTS.contains(&first)
}

/// Why a route cannot be written at `pattern`: a file in the site's `public/` is served at the same URL (`fixed_files`, from the build).
/// Static Assets answers a file's URL before the Worker runs, so the route would never be reached. `None` if there is no such file.
/// Only a route without `{param}` is compared: `/{slug}` beside `public/robots.txt` is allowed, and `/robots.txt` is the file.
/// Compares without building strings (the manifest may be built per request).
pub fn fixed_file_refusal(kind: &str, pattern: &Pattern, fixed_files: &[&str]) -> Option<String> {
    let file = fixed_files.iter().find(|file| pattern.is_path(file))?;
    Some(fixed_file_problem(kind, file))
}

/// Why a route cannot be written at the URL of `file`, one of the site's fixed files.
pub(crate) fn fixed_file_problem(kind: &str, file: &str) -> String {
    // public/ takes no JS: /sw.js in the list is the Service Worker the site declares (Config::service_worker), which the build writes
    if file == "/sw.js" {
        return format!("{kind} path {file} is also the site's Service Worker, which Hermet writes at that URL (Config::service_worker in cloudflare.rs; Static Assets serves the file before the Worker runs, so the route would never be reached). Remove one of them");
    }
    format!("{kind} path {file} is also the file public{file} (Static Assets serves the file at that URL before the Worker runs, so the route would never be reached). Remove one of them")
}

impl Pattern {
    /// Whether the route has no `{param}` and is written exactly as `path` (`/robots.txt`).
    pub fn is_path(&self, path: &str) -> bool {
        let Some(rest) = path.strip_prefix('/') else {
            return false;
        };
        let mut segments = rest.split('/');
        self.0
            .iter()
            .all(|s| matches!((s, segments.next()), (Segment::Fixed(f), Some(p)) if f == p))
            && segments.next().is_none()
    }

    /// Parses a path written in the manifest. Unreachable routes and broken `{param}` stop where they are written (added 2026-11-18 after a review comment):
    /// - Starts with `/`. Except for `/` alone, empty segments (trailing `/`, `//`) are not allowed (the Gate 308-redirects to the normalized path, so they are unreachable)
    /// - No `?` or `#` (they are not part of a path)
    /// - Fixed segments are written in the form the Gate normalizes to (`normalize_path`) (`A` rather than `%41`, `%E3` rather than `%e3`)
    /// - `{` and `}` only as `{name}` around a whole segment. Names are alphanumerics and `_`, and the same name cannot be used twice
    pub fn parse(pattern: &str) -> Pattern {
        assert!(
            pattern.starts_with('/'),
            "a route must start with /: {pattern}"
        );
        assert!(
            !pattern.contains(['?', '#']),
            "? and # are not allowed in a route: {pattern}"
        );
        if pattern == "/" {
            return Pattern(vec![Segment::Fixed(String::new())]);
        }
        let mut segments = Vec::new();
        let mut names: Vec<&str> = Vec::new();
        for s in pattern[1..].split('/') {
            assert!(!s.is_empty(), "empty segments (a trailing / or //) are not allowed in a route. The Gate redirects to the normalized path with 308, so the route would never be reached: {pattern}");
            if let Some(name) = s.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                assert!(
                    !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'),
                    "a {{param}} name must be non-empty and contain only alphanumerics and _: {pattern}"
                );
                assert!(
                    !names.contains(&name),
                    "{{{name}}} appears twice. The second value could not be retrieved: {pattern}"
                );
                names.push(name);
                segments.push(Segment::Param(name.to_string()));
            } else {
                assert!(
                    !s.contains(['{', '}']),
                    "{{ and }} are allowed only as a whole segment of the form {{name}}: {pattern}"
                );
                let normalized = normalize_path(&format!("/{s}"));
                assert!(normalized[1..] == *s, "write route segments in the form the Gate normalizes to ({} instead of {s}): {pattern}", &normalized[1..]);
                segments.push(Segment::Fixed(s.to_string()));
            }
        }
        Pattern(segments)
    }

    /// Whether a path of this route can also be `<at>/<width>/…` for one of `widths` (an image route).
    pub(crate) fn meets_under(&self, at: &str, widths: &[u32]) -> bool {
        let mut segments = self.0.iter();
        for fixed in at.split('/').skip(1) {
            match segments.next() {
                Some(Segment::Fixed(f)) if f == fixed => {}
                Some(Segment::Param(_)) => {}
                _ => return false,
            }
        }
        let width = match segments.next() {
            Some(Segment::Fixed(f)) => widths.iter().any(|w| w.to_string() == *f),
            Some(Segment::Param(_)) => true,
            None => false,
        };
        width && segments.next().is_some()
    }

    /// Whether it contains a `{param}`.
    pub fn has_params(&self) -> bool {
        self.0.iter().any(|s| matches!(s, Segment::Param(_)))
    }

    /// Whether the routes are indistinguishable in matching (same shape). `{param}` names do not affect matching, so `/products/{id}` and `/products/{slug}` have the same shape.
    /// Used to find the same shape written twice in the manifest (the later one would never be chosen).
    /// Called (number of routes)² times every time the manifest is built, so it compares without building strings (2026-11-18).
    pub fn same_shape(&self, other: &Pattern) -> bool {
        self.0.len() == other.0.len()
            && self.0.iter().zip(&other.0).all(|(a, b)| match (a, b) {
                (Segment::Fixed(x), Segment::Fixed(y)) => x == y,
                (Segment::Param(_), Segment::Param(_)) => true,
                _ => false,
            })
    }

    /// Whether it is under a path Hermet uses: `/assets/` (hashed assets, served by the Gate first) and `/__hermet/` (the entry point between the Gate and the Shared Renderer).
    /// A page or form placed here would either be mistaken for an asset or never be reached.
    pub fn reserved(&self) -> bool {
        matches!(self.0.first(), Some(Segment::Fixed(f)) if RESERVED_SEGMENTS.contains(&f.as_str()))
    }

    /// The shape as written (`/products/{id}`). Used in error messages.
    pub fn source(&self) -> String {
        self.0
            .iter()
            .map(|s| match s {
                Segment::Fixed(f) => format!("/{f}"),
                Segment::Param(p) => format!("/{{{p}}}"),
            })
            .collect()
    }

    /// For two routes that match the same path, whether `self` is chosen first. Segments are compared from the start, and at the first difference the fixed segment wins
    /// (`/docs/search` beats `/docs/{slug}`, `/a/x/{b}` beats `/a/{y}/c`). The same shape does not win (the manifest rejects identical shapes).
    pub fn beats(&self, other: &Pattern) -> bool {
        for (a, b) in self.0.iter().zip(&other.0) {
            match (a, b) {
                (Segment::Fixed(_), Segment::Param(_)) => return true,
                (Segment::Param(_), Segment::Fixed(_)) => return false,
                _ => {}
            }
        }
        false
    }

    /// The values of the `{param}` segments are decoded (`decode_segment`); fixed segments are compared as written.
    pub fn matches(&self, path: &str) -> Option<RouteParams> {
        let rest = path.strip_prefix('/')?;
        let mut segments = rest.split('/');
        let mut params = Vec::new();
        for segment in &self.0 {
            let value = segments.next()?;
            match segment {
                Segment::Fixed(fixed) if fixed == value => {}
                Segment::Param(name) if !value.is_empty() => {
                    params.push((name.clone(), decode_segment(value)?))
                }
                _ => return None,
            }
        }
        if segments.next().is_some() {
            return None;
        }
        Some(RouteParams(params))
    }
}

/// Picks the one route among those that answer GET (pages, and GET APIs with a kind on their path) that matches `path` (decided 2026-11-19 after a review comment).
/// The rule is `Pattern::beats`: the one whose fixed segment comes first wins. It does not depend on registration order or route kind.
/// The Gate and the Shared Renderer both choose by this rule, through `RouteTrie::lookup`, so they choose the same route; the tests compare
/// the two. Before, public text was checked before pages, so
/// adding public text at `/docs/{slug}` hid the `/docs/search` page. Pages among themselves were also decided by registration order.
pub fn best_match<'a, T>(
    routes: impl IntoIterator<Item = (&'a Pattern, T)>,
    path: &str,
) -> Option<(T, RouteParams)> {
    let mut best: Option<(&Pattern, T, RouteParams)> = None;
    for (pattern, route) in routes {
        if let Some((b, _, _)) = &best {
            if pattern.0.len() != b.0.len() || !pattern.beats(b) {
                continue;
            }
        }
        if let Some(params) = pattern.matches(path) {
            if !pattern.has_params() {
                return Some((route, params));
            }
            best = Some((pattern, route, params));
        }
    }
    best.map(|(_, route, params)| (route, params))
}

#[derive(Debug, Clone)]
struct TrieEntry {
    value: usize,
    param_names: Vec<String>,
}

#[derive(Debug, Clone, Default)]
struct TrieNode {
    /// Fixed child segments kept sorted by segment name for binary search without `HashMap`
    /// monomorphization or hashing overhead.
    fixed: Vec<(String, TrieNode)>,
    param: Option<Box<TrieNode>>,
    entry: Option<TrieEntry>,
}

impl TrieNode {
    fn find_fixed(&self, seg: &str) -> Result<usize, usize> {
        self.fixed.binary_search_by(|(k, _)| k.as_str().cmp(seg))
    }
}

/// Segment trie for route shapes. Fixed children are stored in a sorted `Vec` per node and
/// parameterized segments share a single `param` child, giving O(depth * log k) shape checks and
/// fixed-child-first backtracking lookup that preserves [`Pattern::beats`] precedence
/// regardless of registration order without pulling in `HashMap` monomorphizations.
#[derive(Debug, Clone, Default)]
pub(crate) struct RouteTrie {
    root: TrieNode,
}

impl RouteTrie {
    pub(crate) fn new() -> Self {
        Self {
            root: TrieNode::default(),
        }
    }

    /// Returns the value registered under the same shape as `pattern`, if any.
    pub(crate) fn find_same_shape(&self, pattern: &Pattern) -> Option<usize> {
        let mut node = &self.root;
        for segment in &pattern.0 {
            node = match segment {
                Segment::Fixed(fixed) => &node.fixed[node.find_fixed(fixed.as_str()).ok()?].1,
                Segment::Param(_) => node.param.as_deref()?,
            };
        }
        node.entry.as_ref().map(|entry| entry.value)
    }

    /// Inserts `value` under `pattern`'s shape. If the same shape is already present, keeps the
    /// earlier entry (matching [`best_match`]).
    pub(crate) fn insert(&mut self, pattern: &Pattern, value: usize) {
        let mut node = &mut self.root;
        let mut param_names = Vec::new();
        for segment in &pattern.0 {
            node = match segment {
                Segment::Fixed(fixed) => match node.find_fixed(fixed.as_str()) {
                    Ok(idx) => &mut node.fixed[idx].1,
                    Err(idx) => {
                        node.fixed.insert(idx, (fixed.clone(), TrieNode::default()));
                        &mut node.fixed[idx].1
                    }
                },
                Segment::Param(name) => {
                    param_names.push(name.clone());
                    node.param
                        .get_or_insert_with(|| Box::new(TrieNode::default()))
                }
            };
        }
        if node.entry.is_none() {
            node.entry = Some(TrieEntry { value, param_names });
        }
    }

    /// Finds the highest-precedence route matching `path` under [`Pattern::beats`] and decodes
    /// any `{param}` segments via [`decode_segment`].
    pub(crate) fn lookup(&self, path: &str) -> Option<(usize, RouteParams)> {
        let rest = path.strip_prefix('/')?;
        let mut values = Vec::new();
        let entry = lookup_node(&self.root, rest, &mut values)?;
        let params = if entry.param_names.is_empty() {
            RouteParams::default()
        } else {
            RouteParams(entry.param_names.iter().cloned().zip(values).collect())
        };
        Some((entry.value, params))
    }
}

fn lookup_node<'a>(
    node: &'a TrieNode,
    rest: &str,
    params: &mut Vec<String>,
) -> Option<&'a TrieEntry> {
    let (seg, next) = match rest.split_once('/') {
        Some((seg, next)) => (seg, Some(next)),
        None => (rest, None),
    };
    if let Ok(idx) = node.find_fixed(seg) {
        let child = &node.fixed[idx].1;
        let found = match next {
            Some(next_rest) => lookup_node(child, next_rest, params),
            None => child.entry.as_ref(),
        };
        if found.is_some() {
            return found;
        }
    }
    if !seg.is_empty() {
        if let Some(child) = node.param.as_deref() {
            if let Some(decoded) = decode_segment(seg) {
                params.push(decoded);
                let found = match next {
                    Some(next_rest) => lookup_node(child, next_rest, params),
                    None => child.entry.as_ref(),
                };
                if found.is_some() {
                    return found;
                }
                params.pop();
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A route written at the URL of a file in public/ stops; a route with {param} that would also match it does not
    #[test]
    fn a_route_at_a_fixed_file_is_refused() {
        let files = [
            "/robots.txt",
            "/icons/app-192.png",
            "/.well-known/security.txt",
        ];
        for path in files {
            let why = fixed_file_refusal("page", &Pattern::parse(path), &files).unwrap();
            assert!(
                why.contains(&format!("page path {path} is also the file public{path}")),
                "{why}"
            );
        }
        for path in [
            "/",
            "/robots",
            "/robots.txt/x",
            "/icons",
            "/{name}",
            "/icons/{file}",
            "/.well-known/{file}",
        ] {
            assert_eq!(
                fixed_file_refusal("page", &Pattern::parse(path), &files),
                None,
                "{path}"
            );
        }
        assert_eq!(
            fixed_file_refusal("page", &Pattern::parse("/robots.txt"), &[]),
            None
        );
        // /sw.js in the list is the Service Worker the site declares: the build writes it, public/ has no such file
        let why = fixed_file_refusal(
            "download",
            &Pattern::parse("/sw.js"),
            &["/robots.txt", "/sw.js"],
        )
        .unwrap();
        assert!(
            why.contains("download path /sw.js is also the site's Service Worker")
                && why.contains("Config::service_worker")
                && !why.contains("public/sw.js"),
            "{why}"
        );
    }

    #[test]
    fn a_required_route_value_is_there_or_the_error_names_what_the_route_has() {
        let params = Pattern::parse("/law/{slug}/{num}")
            .matches("/law/kenpo/9")
            .unwrap();
        assert_eq!(params.require("slug"), Ok("kenpo"));
        assert_eq!(params.require("num"), Ok("9"));
        // A name the route does not have: an error, where get gives None (and unwrap_or_default an empty value)
        assert_eq!(params.get("slag"), None);
        let missing = params.require("slag").unwrap_err();
        assert_eq!(
            missing.to_string(),
            "no route parameter \"slag\" (the route has: slug, num)"
        );
        // A route without parameters
        let none = Pattern::parse("/about").matches("/about").unwrap();
        assert_eq!(
            none.require("id").unwrap_err().to_string(),
            "no route parameter \"id\" (the route has none)"
        );
        // An empty value that is there is a value (the page decides what an empty one means)
        assert_eq!(
            RouteParams(vec![("q".into(), String::new())]).require("q"),
            Ok("")
        );
    }

    #[test]
    fn fixed_segments_win_whatever_the_order() {
        let routes = [
            ("page", "/docs/search"),
            ("download", "/docs/{slug}"),
            ("page", "/{section}/{x}"),
            ("page", "/a/x/{b}"),
            ("page", "/a/{y}/c"),
        ];
        let parsed: Vec<(Pattern, &str)> = routes
            .iter()
            .map(|(k, p)| (Pattern::parse(p), *k))
            .collect();
        let pick = |order: &[usize], path: &str| {
            best_match(order.iter().map(|&i| (&parsed[i].0, i)), path)
                .map(|(i, params)| (routes[i].1, params.get("slug").map(str::to_string)))
        };
        for order in [[0, 1, 2, 3, 4], [4, 3, 2, 1, 0], [1, 2, 0, 4, 3]] {
            assert_eq!(
                pick(&order, "/docs/search"),
                Some(("/docs/search", None)),
                "{order:?}"
            );
            assert_eq!(
                pick(&order, "/docs/intro"),
                Some(("/docs/{slug}", Some("intro".into()))),
                "{order:?}"
            );
            assert_eq!(
                pick(&order, "/blog/1"),
                Some(("/{section}/{x}", None)),
                "{order:?}"
            );
            assert_eq!(
                pick(&order, "/a/x/c"),
                Some(("/a/x/{b}", None)),
                "{order:?}"
            );
            assert_eq!(
                pick(&order, "/a/z/c"),
                Some(("/a/{y}/c", None)),
                "{order:?}"
            );
            assert_eq!(pick(&order, "/nothing"), None);
        }
        assert!(!Pattern::parse("/p/{a}").beats(&Pattern::parse("/p/{b}")));
    }

    #[test]
    fn normalizes_percent_encoding() {
        assert_eq!(normalize_path("/products/1"), "/products/1");
        assert_eq!(normalize_path("/a/%e3%81%82"), "/a/%E3%81%82");
        assert_eq!(normalize_path("/a/%E3%81%82"), "/a/%E3%81%82");
        assert_eq!(normalize_path("/%41%62%2d%7E"), "/Ab-~");
        assert_eq!(normalize_path("/a%2fb"), "/a%2Fb"); // %2F, which stands for /, is not decoded (it would change the path segments)
        assert_eq!(normalize_path("/a,b"), "/a,b");
        // The characters a segment holds as they are: their %xx spelling becomes the character, so a page has one cache
        // entry and one purge tag whichever way its value was written
        assert_eq!(normalize_path("/tags/c%2B%2B"), "/tags/c++");
        assert_eq!(
            normalize_path("/a/%21%24%26%27%28%29%2a%2B%2c%3B%3d%3A%40"),
            "/a/!$&'()*+,;=:@"
        );
        // Not these: they would change the path or are not allowed as they are
        assert_eq!(normalize_path("/a%20b%3Fc%23d%25e"), "/a%20b%3Fc%23d%25e");
        // The Gate's 308 sets the normalized path on a URL: the URL parser must keep these characters as they are, or the
        // redirect would loop
        let mut u = url::Url::parse("https://example.com/").unwrap();
        u.set_path("/a/!$&'()*+,;=:@");
        assert_eq!(u.path(), "/a/!$&'()*+,;=:@");
        assert_eq!(normalize_path("/a%"), "/a%");
        assert_eq!(normalize_path("/a%4"), "/a%4");
        assert_eq!(normalize_path("/a%zz"), "/a%zz");
        for p in ["/a/%e3%81%82", "/%41", "/a%2fb"] {
            assert_eq!(normalize_path(&normalize_path(p)), normalize_path(p), "{p}");
        }
    }

    #[test]
    fn matches_and_captures() {
        let p = Pattern::parse("/products/{id}");
        assert_eq!(p.source(), "/products/{id}");
        assert_eq!(Pattern::parse("/").source(), "/");
        assert_eq!(p.matches("/products/42").unwrap().get("id"), Some("42"));
        for miss in [
            "/products",
            "/products/",
            "/products/1/x",
            "/items/1",
            "products/1",
        ] {
            assert!(p.matches(miss).is_none(), "{miss}");
        }
        assert!(Pattern::parse("/").matches("/").is_some());
    }

    #[test]
    fn param_values_are_decoded() {
        let p = Pattern::parse("/tags/{tag}");
        let value = |path: &str| p.matches(path).map(|m| m.get("tag").unwrap().to_string());
        assert_eq!(value("/tags/c%2B%2B").as_deref(), Some("c++"));
        assert_eq!(value("/tags/%E6%86%B2%E6%B3%95").as_deref(), Some("憲法"));
        assert_eq!(value("/tags/a%20b").as_deref(), Some("a b"));
        assert_eq!(
            value("/tags/a+b").as_deref(),
            Some("a+b"),
            "+ is not a space in a path"
        );
        assert_eq!(
            value("/tags/100%").as_deref(),
            Some("100%"),
            "a % without two hex digits stays"
        );
        assert_eq!(value("/tags/%zz").as_deref(), Some("%zz"));
        // The spelling the Gate redirects to (normalize_path) gives the same value
        assert_eq!(
            value(&normalize_path("/tags/c%2b%2b")).as_deref(),
            Some("c++")
        );
        for miss in [
            "/tags/a%2Fb",
            "/tags/%2f",
            "/tags/%FF",
            "/tags/%E6%86",
            "/tags/a%00b",
            "/tags/a%0Ab",
            "/tags/a%0D%0Ab",
            "/tags/a%09b",
            "/tags/a%5Cb",
            "/tags/a\\b",
            "/tags/%7F",
            "/tags/%C2%85",
        ] {
            assert_eq!(value(miss), None, "{miss}");
        }
        // Fixed segments are compared as written
        assert!(Pattern::parse("/a b").matches("/a%20b").is_none());
    }

    #[test]
    fn parse_refuses_unreachable_and_broken_routes() {
        for ok in [
            "/",
            "/products",
            "/products/{id}",
            "/a/{x}/b/{y_2}",
            "/%E3%81%82",
            "/a,b",
            "/~user",
        ] {
            let _ = Pattern::parse(ok);
        }
        for bad in [
            "products",
            "/products/",
            "//x",
            "/a//b",
            "/a?x=1",
            "/a#b",
            "/%41",
            "/%e3%81%82",
            "/products/{id",
            "/products/id}",
            "/products/{}",
            "/products/{a-b}",
            "/x{id}",
            "/{id}/items/{id}",
        ] {
            assert!(
                std::panic::catch_unwind(|| Pattern::parse(bad)).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn reserved_paths() {
        for r in [
            "/assets",
            "/assets/",
            "/assets/x.js",
            "/__hermet",
            "/__hermet/purge",
        ] {
            assert!(reserved_path(r), "{r}");
        }
        for ok in [
            "/",
            "/asset/x",
            "/assetsx",
            "/products/assets",
            "/x/__hermet",
        ] {
            assert!(!reserved_path(ok), "{ok}");
        }
    }

    /// A declared limit is counted under the route as it is registered: a path without a `{name}` is counted under
    /// itself, and one with a `{name}` under its pattern.
    #[test]
    fn a_pattern_is_written_back_as_it_was_registered() {
        for path in [
            "/",
            "/limited/ws",
            "/api/posts",
            "/rooms/{room}/ws",
            "/audio/{id}",
        ] {
            assert_eq!(Pattern::parse(path).source(), path);
        }
    }

    #[test]
    fn shapes_and_reserved() {
        assert!(Pattern::parse("/products/{id}").same_shape(&Pattern::parse("/products/{slug}")));
        assert!(!Pattern::parse("/products/{id}").same_shape(&Pattern::parse("/products/all")));
        assert!(!Pattern::parse("/products/{id}").same_shape(&Pattern::parse("/products/{id}/x")));
        assert!(!Pattern::parse("/{a}/x").same_shape(&Pattern::parse("/x/{a}")));
        assert!(Pattern::parse("/").same_shape(&Pattern::parse("/")));
        for r in ["/assets/{name}", "/assets/x.js", "/__hermet/purge"] {
            assert!(Pattern::parse(r).reserved(), "{r}");
        }
        for ok in ["/", "/asset/x", "/products/assets", "/assets-guide"] {
            assert!(!Pattern::parse(ok).reserved(), "{ok}");
        }
    }

    #[test]
    fn matches_edge_cases_for_root_slashes_extra_segments_and_decoding() {
        // Root path matches only "/"
        let root = Pattern::parse("/");
        assert_eq!(root.matches("/"), Some(RouteParams::default()));
        for miss in ["", "//", "/a", "/a/"] {
            assert_eq!(root.matches(miss), None, "{miss}");
        }

        // Fixed multi-segment route rejects trailing slashes and extra/missing segments
        let fixed = Pattern::parse("/docs/getting-started");
        assert_eq!(
            fixed.matches("/docs/getting-started"),
            Some(RouteParams::default())
        );
        for miss in [
            "/docs",
            "/docs/",
            "/docs/getting-started/",
            "/docs/getting-started/extra",
            "docs/getting-started",
        ] {
            assert_eq!(fixed.matches(miss), None, "{miss}");
        }

        // Multi-param route decodes segments and rejects empty params, trailing slashes, and extra segments
        let multi = Pattern::parse("/org/{org}/items/{slug}");
        let params = multi
            .matches("/org/acme%20co/items/%E6%86%B2%E6%B3%95")
            .unwrap();
        assert_eq!(params.get("org"), Some("acme co"));
        assert_eq!(params.get("slug"), Some("憲法"));
        for miss in [
            "/org//items/a",
            "/org/acme/items/",
            "/org/acme/items/a/",
            "/org/acme/items/a/extra",
            "/org/acme/items",
            "/org/acme/items/a%2Fb",
        ] {
            assert_eq!(multi.matches(miss), None, "{miss}");
        }
    }

    #[test]
    fn best_match_precedence_and_early_exit() {
        let routes = [
            Pattern::parse("/{a}/{b}/{c}"),
            Pattern::parse("/docs/{section}/{slug}"),
            Pattern::parse("/docs/guide/{slug}"),
            Pattern::parse("/docs/guide/intro"),
            Pattern::parse("/docs/{section}/intro"),
            Pattern::parse("/short/{id}"),
            Pattern::parse("/"),
        ];
        let run = |order: &[usize], path: &str| {
            best_match(order.iter().map(|&i| (&routes[i], i)), path)
                .map(|(i, params)| (routes[i].source(), params))
        };

        for order in [
            [0, 1, 2, 3, 4, 5, 6],
            [6, 5, 4, 3, 2, 1, 0],
            [3, 2, 4, 1, 0, 5, 6],
        ] {
            // All-fixed route beats every parameterized route regardless of order
            assert_eq!(
                run(&order, "/docs/guide/intro").map(|(s, _)| s),
                Some("/docs/guide/intro".into()),
                "{order:?}"
            );
            // Fixed segment earlier beats fixed segment later
            let (src, params) = run(&order, "/docs/guide/setup").unwrap();
            assert_eq!(src, "/docs/guide/{slug}", "{order:?}");
            assert_eq!(params.get("slug"), Some("setup"));
            let (src, params) = run(&order, "/docs/ref/intro").unwrap();
            assert_eq!(src, "/docs/{section}/intro", "{order:?}");
            assert_eq!(params.get("section"), Some("ref"));
            let (src, params) = run(&order, "/docs/ref/api").unwrap();
            assert_eq!(src, "/docs/{section}/{slug}", "{order:?}");
            assert_eq!(params.get("section"), Some("ref"));
            assert_eq!(params.get("slug"), Some("api"));
            // Root and shorter paths do not collide with longer patterns
            assert_eq!(
                run(&order, "/").map(|(s, _)| s),
                Some("/".into()),
                "{order:?}"
            );
            assert_eq!(
                run(&order, "/short/42").map(|(s, p)| (s, p.get("id").map(str::to_string))),
                Some(("/short/{id}".into(), Some("42".into()))),
                "{order:?}"
            );
            // Trailing slash and extra segments do not match
            assert_eq!(run(&order, "/docs/guide/intro/"), None, "{order:?}");
            assert_eq!(run(&order, "/docs/guide/intro/extra"), None, "{order:?}");
        }

        // Duplicate shapes preserve the first registered route
        let dup_fixed = [Pattern::parse("/same"), Pattern::parse("/same")];
        assert_eq!(
            best_match(dup_fixed.iter().enumerate().map(|(i, p)| (p, i)), "/same").map(|(i, _)| i),
            Some(0)
        );
        let dup_param = [Pattern::parse("/items/{a}"), Pattern::parse("/items/{b}")];
        assert_eq!(
            best_match(
                dup_param.iter().enumerate().map(|(i, p)| (p, i)),
                "/items/x"
            )
            .map(|(i, _)| i),
            Some(0)
        );
    }

    #[test]
    fn get_route_lookup_over_50_and_200_routes() {
        check_route_lookups(false);
    }

    /// Times best_match alone. The number of lookups a request saves depends on the route kind.
    /// Run with cargo test --locked --release -p hermet --lib get_route_lookup_timing -- --ignored --nocapture
    #[test]
    #[ignore = "manual best_match benchmark"]
    fn get_route_lookup_timing_over_50_to_200_routes() {
        check_route_lookups(true);
    }

    fn check_route_lookups(time_lookups: bool) {
        use std::hint::black_box;
        use std::time::Instant;

        for route_count in [50usize, 200usize] {
            let mut routes: Vec<(Pattern, usize)> = Vec::with_capacity(route_count);
            for i in 0..route_count {
                let spec = match i % 5 {
                    0 => format!("/section-{i}/index"),
                    1 => format!("/section-{i}/{{slug}}"),
                    2 => format!("/docs/topic-{i}/{{slug}}"),
                    3 => format!("/files/group-{i}/{{name}}/download"),
                    _ => format!("/catalog/cat-{i}/item"),
                };
                routes.push((Pattern::parse(&spec), i));
            }

            let queries = [
                "/section-0/index",
                &format!("/section-{}/index", route_count - 5),
                &format!("/docs/topic-{}/getting-started", route_count - 3),
                &format!("/files/group-{}/report%20v1.pdf/download", route_count - 2),
                "/does/not/exist",
            ];

            let mut trie = RouteTrie::new();
            for (pattern, id) in &routes {
                trie.insert(pattern, *id);
            }

            // Verify expected matches before timing
            assert_eq!(
                best_match(routes.iter().map(|(p, id)| (p, *id)), queries[0]).map(|(id, _)| id),
                Some(0)
            );
            assert_eq!(
                best_match(routes.iter().map(|(p, id)| (p, *id)), queries[1]).map(|(id, _)| id),
                Some(route_count - 5)
            );
            let (doc_id, doc_params) =
                best_match(routes.iter().map(|(p, id)| (p, *id)), queries[2]).unwrap();
            assert_eq!(doc_id, route_count - 3);
            assert_eq!(doc_params.get("slug"), Some("getting-started"));
            let (file_id, file_params) =
                best_match(routes.iter().map(|(p, id)| (p, *id)), queries[3]).unwrap();
            assert_eq!(file_id, route_count - 2);
            assert_eq!(file_params.get("name"), Some("report v1.pdf"));
            assert_eq!(
                best_match(routes.iter().map(|(p, id)| (p, *id)), queries[4]),
                None
            );

            for &q in &queries {
                let linear = best_match(routes.iter().map(|(p, id)| (p, *id)), q);
                let indexed = trie.lookup(q);
                assert_eq!(indexed, linear, "trie mismatch for {q}");
            }

            if !time_lookups {
                continue;
            }
            let iterations = 2_000usize;
            let start = Instant::now();
            let mut matched = 0usize;
            for _ in 0..iterations {
                for &q in &queries {
                    if let Some((id, _)) =
                        best_match(routes.iter().map(|(p, id)| (p, *id)), black_box(q))
                    {
                        matched += id + 1;
                    }
                }
            }
            let elapsed = start.elapsed();
            black_box(matched);
            let total_lookups = (iterations * queries.len()) as u128;
            let ns_per_lookup = elapsed.as_nanos() / total_lookups;
            eprintln!("best_match ({route_count} routes, {total_lookups} lookups): {elapsed:?} (~{ns_per_lookup} ns/lookup)");

            let start_trie = Instant::now();
            let mut matched_trie = 0usize;
            for _ in 0..iterations {
                for &q in &queries {
                    if let Some((id, _)) = trie.lookup(black_box(q)) {
                        matched_trie += id + 1;
                    }
                }
            }
            let elapsed_trie = start_trie.elapsed();
            black_box(matched_trie);
            assert_eq!(matched_trie, matched);
            let trie_ns_per_lookup = elapsed_trie.as_nanos() / total_lookups;
            eprintln!("RouteTrie::lookup ({route_count} routes, {total_lookups} lookups): {elapsed_trie:?} (~{trie_ns_per_lookup} ns/lookup)");
        }
    }

    #[test]
    fn route_trie_matches_best_match_across_permutations_and_edge_cases() {
        let specs = [
            "/",
            "/docs",
            "/docs/search",
            "/docs/{slug}",
            "/docs/guide/intro",
            "/docs/guide/{slug}",
            "/docs/{section}/intro",
            "/docs/{section}/{slug}",
            "/{a}/{b}/{c}",
            "/{section}/{x}",
            "/a/x/{b}",
            "/a/{y}/c",
            "/tags/{tag}",
            "/%E3%81%82/{val}",
            "/bad/a%2Fb/fixed",
            "/bad/{p}/fixed",
        ];
        let parsed: Vec<Pattern> = specs.iter().map(|s| Pattern::parse(s)).collect();

        let paths = [
            "",
            "docs",
            "/",
            "//",
            "/docs",
            "/docs/",
            "/docs/search",
            "/docs/search/",
            "/docs/intro",
            "/docs/guide/intro",
            "/docs/guide/intro/",
            "/docs/guide/intro/extra",
            "/docs/guide/setup",
            "/docs/ref/intro",
            "/docs/ref/api",
            "/docs/ref/c%2B%2B",
            "/blog/1",
            "/blog/1/2",
            "/a/x/c",
            "/a/z/c",
            "/a/x/z",
            "/a//c",
            "/tags/c%2B%2B",
            "/tags/%E6%86%B2%E6%B3%95",
            "/tags/a%20b",
            "/tags/a+b",
            "/tags/100%",
            "/tags/%zz",
            "/tags/a%2Fb",
            "/tags/%2f",
            "/tags/%FF",
            "/tags/%E6%86",
            "/tags/a%00b",
            "/tags/a%0Ab",
            "/tags/a%0D%0Ab",
            "/tags/a%09b",
            "/tags/a%5Cb",
            "/tags/a\\b",
            "/tags/%7F",
            "/tags/%C2%85",
            "/%E3%81%82/hello%20world",
            "/%E3%81%82/bad%2Fseg",
            "/bad/a%2Fb/fixed",
            "/bad/ok/fixed",
            "/bad/a%2Fb/other",
            "/nothing",
        ];

        let n = parsed.len();
        let orders: Vec<Vec<usize>> = vec![
            (0..n).collect(),
            (0..n).rev().collect(),
            (0..n).map(|i| (i * 5 + 3) % n).collect(),
            (0..n).map(|i| (i * 7 + 11) % n).collect(),
        ];

        for order in orders {
            let mut trie = RouteTrie::new();
            for &idx in &order {
                assert_eq!(trie.find_same_shape(&parsed[idx]), None);
                trie.insert(&parsed[idx], idx);
                assert_eq!(trie.find_same_shape(&parsed[idx]), Some(idx));
            }
            // Different parameter names still collide on shape
            assert_eq!(
                trie.find_same_shape(&Pattern::parse("/docs/{other}")),
                Some(3)
            );
            assert_eq!(
                trie.find_same_shape(&Pattern::parse("/a/{other}/c")),
                Some(11)
            );

            for path in paths {
                let expected = best_match(order.iter().map(|&i| (&parsed[i], i)), path);
                let actual = trie.lookup(path);
                assert_eq!(
                    actual, expected,
                    "mismatch for path {path:?} with order {order:?}"
                );
            }
        }

        // Duplicate shapes preserve the first registered route
        let mut dup_trie = RouteTrie::new();
        dup_trie.insert(&Pattern::parse("/items/{a}"), 0usize);
        dup_trie.insert(&Pattern::parse("/items/{b}"), 1usize);
        assert_eq!(
            dup_trie.find_same_shape(&Pattern::parse("/items/{c}")),
            Some(0)
        );
        let (id, params) = dup_trie.lookup("/items/x").unwrap();
        assert_eq!(id, 0);
        assert_eq!(params.get("a"), Some("x"));
    }

    #[test]
    #[ignore = "manual scaling benchmark, compares elapsed times"]
    fn route_trie_lookup_scaling_regression_50_vs_500_routes() {
        use std::hint::black_box;
        use std::time::Instant;

        fn measure_trie(route_count: usize) -> u128 {
            let mut trie = RouteTrie::new();
            for i in 0..route_count {
                let spec = match i % 5 {
                    0 => format!("/section-{i}/index"),
                    1 => format!("/section-{i}/{{slug}}"),
                    2 => format!("/docs/topic-{i}/{{slug}}"),
                    3 => format!("/files/group-{i}/{{name}}/download"),
                    _ => format!("/catalog/cat-{i}/item"),
                };
                trie.insert(&Pattern::parse(&spec), i);
            }
            let queries = [
                "/section-0/index".to_string(),
                format!("/section-{}/index", route_count - 5),
                format!("/docs/topic-{}/getting-started", route_count - 3),
                format!("/files/group-{}/report%20v1.pdf/download", route_count - 2),
                "/does/not/exist".to_string(),
            ];
            let rounds = 5usize;
            let iterations = 400usize;
            let mut samples = Vec::with_capacity(rounds);
            for _ in 0..rounds {
                let start = Instant::now();
                let mut acc = 0usize;
                for _ in 0..iterations {
                    for q in &queries {
                        if let Some((id, _)) = trie.lookup(black_box(q.as_str())) {
                            acc += id + 1;
                        }
                    }
                }
                black_box(acc);
                samples.push(start.elapsed().as_nanos());
            }
            samples.sort_unstable();
            samples[rounds / 2]
        }

        // Warm up once before measuring.
        let _ = measure_trie(50);
        let t50 = measure_trie(50).max(1);
        let t500 = measure_trie(500);
        // 10x routes would grow ~10x under linear scanning; trie stays near-constant (~1x).
        assert!(
            t500 <= t50 * 4,
            "RouteTrie::lookup regressed toward linear scaling: 50 routes={t50}ns, 500 routes={t500}ns (ratio={:.2}x)",
            t500 as f64 / t50 as f64
        );
    }
}
