//! How long pages are cached, and the Cache-Control the Shared Renderer sets for Workers Cache (the tree in plan chapter 4, chapter 6, 7.1).
//! It also runs outside Workers, so it is tested natively.

/// TTL (seconds) of the until-deploy cache (`PageAt::until_deploy`). The Worker version is part of the cache key, so every deploy starts empty
/// (plan chapter 6). It only needs to be longer than the interval between deploys, so it is 1 year.
pub const UNTIL_DEPLOY_TTL: u32 = 31_536_000;

/// How long to keep a page that reads `Shared` in Workers Cache (principle 1 of plan 3.1; there is no default).
///
/// The until-deploy cache is not here. Only Load pages that do not receive `Shared` can choose
/// `.until_deploy()` in the manifest (plan chapter 6, D18).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cache {
    /// The acceptable staleness can be expressed in seconds (Q4 of the tree)
    Ttl(u32),
    /// No staleness is acceptable. It is stored, but checked with the Shared Renderer before every use (no-cache)
    None,
}

/// How the cache a page actually uses is decided. Used only inside Hermet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CachePolicy {
    /// Changes only on deploy (Q3 of the tree). Shared until the next deploy
    UntilDeploy,
    /// What was chosen with `Cache`
    Chosen(Cache),
}

impl CachePolicy {
    /// Cache-Control for a page that rendered (200).
    pub fn cache_control(self) -> String {
        match self {
            CachePolicy::UntilDeploy => format!("public, max-age={UNTIL_DEPLOY_TTL}"),
            CachePolicy::Chosen(Cache::Ttl(ttl)) => format!("public, max-age={ttl}"),
            CachePolicy::Chosen(Cache::None) => "no-cache".to_string(),
        }
    }
}

/// What a page that chose to be kept across deploys (`Page::keep_across_deploys`) is cached under, beside its path: the
/// value the build made for the site (`Generated::html_key`: the files it serves, its Content-Security-Policy, its
/// templates), the version the site gave the page, the two lengths of time the page is kept for (found, and not
/// found), and the names of the Server Island placeholders in its HTML (`placeholders`: the page's and its layout's).
/// An entry made by an earlier deploy is used only when all five are the same, so a deploy that changes a file, the
/// policy or a template, raises the page's version, changes how long the page is kept, or changes the names of the
/// page's Server Islands, renders it again.
///
/// The placeholders are in the key because the cached HTML holds them and the Gate of the build that answers fills
/// them: HTML with a placeholder that build has no Island for would stay in its loading state. Which templates make a
/// page is Rust (a layout, a `.map`), and Rust is not in the build's value, so two builds with the same value can wire
/// different names (Issue #222). What the Islands return is not in the cache and not in the key. Two layouts whose
/// Islands have the same names give the same key: that change is the site's to mark with the page's version.
///
/// The names are sorted, so the order they are wired in does not matter, and joined with `,` (a `,` or a `%` in a name
/// is written `%2C`, `%25`, so that two lists never give the same text). A page without Server Islands has the four
/// first parts only.
pub fn kept_key(
    html_key: &str,
    page_version: u32,
    ttl: u32,
    not_found_ttl: u32,
    placeholders: &[&str],
) -> String {
    let mut key = format!("{html_key}.{page_version}.{ttl}.{not_found_ttl}");
    if !placeholders.is_empty() {
        let mut names: Vec<String> = placeholders
            .iter()
            .map(|name| name.replace('%', "%25").replace(',', "%2C"))
            .collect();
        names.sort();
        key.push('.');
        key.push_str(&names.join(","));
    }
    key
}

/// The props the Gate calls the Shared Renderer with for a response that goes through the cache. Cloudflare keeps a response
/// under the entrypoint, the path and these props (`ctx.props`), and, since the Worker's cache is shared by its versions
/// (`cross_version_cache`), not under the Worker's version: Hermet names the version here itself.
///
/// - `kept` (from [`kept_key`]): a page kept across deploys. The version is left out, which is what lets a later deploy
///   find the entry.
/// - otherwise the Worker's version, so that every deploy starts empty, as before the cache was shared; with the member
///   type for a page rendered once per member type.
///
/// The Shared Renderer works out the same value for what it is about to return and refuses to return it under any other
/// ([`shared_renderer_props_match`]), so nothing is cached under props this function did not make.
pub fn shared_renderer_props(
    version: &str,
    member: Option<&str>,
    kept: Option<&str>,
) -> serde_json::Value {
    match (kept, member) {
        (Some(kept), _) => serde_json::json!({ "kept": kept }),
        (None, Some(member)) => serde_json::json!({ "version": version, "member": member }),
        (None, None) => serde_json::json!({ "version": version }),
    }
}

/// Whether the props a Shared Renderer call arrived with are the ones the Gate makes for this response ([`shared_renderer_props`]).
pub fn shared_renderer_props_match(
    received: Option<&serde_json::Value>,
    version: &str,
    member: Option<&str>,
    kept: Option<&str>,
) -> bool {
    received == Some(&shared_renderer_props(version, member, kept))
}

/// Why `Page::keep_across_deploys` is refused on a page. `None` means the page can be kept.
///
/// A kept page is public: a page with `only_for` or `cloudflare_access` is not. It also needs a length of time to be kept for, which is what
/// the choice does not change. A page with Server Islands can be kept: the cache holds its shared HTML only, and the
/// Islands run at each request in the build that answers ([`kept_key`] has their names).
pub fn keep_across_deploys_refusal(
    pattern: &str,
    cache: CachePolicy,
    only_for: bool,
    access: bool,
    prerender: bool,
) -> Option<String> {
    let mut why = Vec::new();
    if prerender {
        why.push("it is generated at build time (Static Assets serves it, and nothing of it is in the cache)".to_string());
    } else {
        match cache {
            CachePolicy::Chosen(Cache::Ttl(_)) => {}
            CachePolicy::UntilDeploy => {
                why.push("it is cached with .until_deploy(), which ends at the deploy".to_string())
            }
            CachePolicy::Chosen(Cache::None) => {
                why.push("it is cached with Cache::None, so nothing of it is kept".to_string())
            }
        }
    }
    if only_for {
        why.push("it has only_for (access is restricted)".to_string());
    }
    if access {
        why.push("it has cloudflare_access (access is restricted)".to_string());
    }
    if why.is_empty() {
        return None;
    }
    Some(format!(
        "page {pattern} cannot be kept across deploys: {}. .keep_across_deploys(version) is for a public page that is cached with .cache(Cache::Ttl(seconds))",
        why.join(", ")
    ))
}

/// The tags the Shared Renderer puts on its responses, and how purge is requested (plan 7.4).
///
/// Purge only affects the cache of the entrypoint that calls it. So the Gate (forms and APIs)
/// asks the Shared Renderer with `POST /__hermet/purge`, and the Shared Renderer clears its own cache.
pub const PURGE_PATH: &str = "/__hermet/purge";

/// The tag put on every Shared Renderer response.
pub const SHARED_RENDERER_TAG: &str = "hermet-shared-renderer";

/// What to purge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Purge {
    /// Purge the page at this URL, including equivalent path spellings.
    /// This does not purge other pages by prefix.
    /// If two fixed routes use equivalent spellings, purging either clears both.
    Page(crate::Url),
    /// Pages whose path starts with the prefix (`/products/` etc.)
    Prefix(String),
    /// A tag declared on a page (`Page::tags`)
    Tag(String),
    /// The whole Shared Renderer cache. Used by the scheduled job when the purge queue has grown too long. Can also be queued (plan 7.4, D38)
    Everything,
}

/// The purge queue table (plan 7.4, D38). Lives in the shared-data D1; only Hermet reads and writes it.
/// External import tools write "what to purge" here in the same transaction as the data update.
pub const PURGE_QUEUE_TABLE: &str = "hermet_purge_queue";

/// SQL that creates the purge queue table.
pub const PURGE_QUEUE_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS hermet_purge_queue (\n  id INTEGER PRIMARY KEY AUTOINCREMENT,\n  kind TEXT NOT NULL CHECK (kind IN ('page', 'tag', 'prefix', 'everything')),\n  value TEXT NOT NULL,\n  created INTEGER NOT NULL DEFAULT (unixepoch())\n);";

impl Purge {
    /// Converts to a queue row (kind, value). An invalid target (not `valid`) gives `None`.
    /// `Everything` becomes a row too (kind is `everything`, value is empty). Before, it did not become a row and was silently lost when queued.
    pub fn to_row(&self) -> Option<(&'static str, String)> {
        if !self.valid() {
            return None;
        }
        Some(match self {
            Purge::Page(url) => ("page", url.as_str().to_string()),
            Purge::Tag(tag) => ("tag", tag.clone()),
            // Store the normalized form (what was checked and what is sent are the same)
            Purge::Prefix(prefix) => ("prefix", normalized_prefix(prefix)?),
            Purge::Everything => ("everything", String::new()),
        })
    }

    /// Restores from a queue row. Unreadable rows and invalid targets give `None` (the scheduled job logs and drops just that row, and processes the others).
    /// Validity is decided by the same `valid` as when requesting a purge (`purge_body`).
    pub fn from_row(kind: &str, value: &str) -> Option<Purge> {
        let purge = match kind {
            "page" => Purge::Page(crate::Url::local(value)?),
            "tag" => Purge::Tag(value.to_string()),
            "prefix" => Purge::Prefix(value.to_string()),
            "everything" => Purge::Everything,
            _ => return None,
        };
        purge.valid().then_some(purge)
    }

    /// Whether the target can be purged. `purge_body` and the queue row conversions use the same check for every kind
    /// (before, only prefix was checked, so an empty tag could normally be requested but got a 400 only when it was queued after hitting the limit).
    /// - `Page`: a same-site path (starting with `/`). A `Url::https` URL does not match the Shared Renderer's path tag and cannot be restored from a row, so it is refused
    /// - `Tag`: not empty (unwritable characters or overlong tags are turned into hash tags by `tag_key`, so they can be requested)
    /// - `Prefix`: the normalized form starts with `/`, with characters and length that can be written in Cache-Tag (`normalized_prefix`)
    pub fn valid(&self) -> bool {
        match self {
            Purge::Page(url) => url.as_str().starts_with('/'),
            Purge::Everything => true,
            Purge::Tag(tag) => !tag.is_empty(),
            Purge::Prefix(prefix) => normalized_prefix(prefix).is_some(),
        }
    }
}

/// Whether a value can be written in Cache-Tag (Cloudflare's rules: printable ASCII, no spaces, up to 1024 characters).
/// Hermet also refuses the separator `,`, and `"` and `\`, which cause trouble when written into JSON.
pub fn valid_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 1024
        && tag
            .bytes()
            .all(|c| (0x21..=0x7e).contains(&c) && !matches!(c, b',' | b'"' | b'\\'))
}

/// The first 128 bits of SHA-256 (32 hex characters).
fn short_hash(s: &str) -> String {
    hermet_syntax::hex(&hermet_syntax::sha256(s.as_bytes())[..16])
}

/// Converts a tag set by the site (`Page::tags`, `Purge::Tag`) into the form written in Cache-Tag.
///
/// A writable tag is used as is; an unwritable one (`,`, spaces, too long) becomes `h:<hash>`. Adding and purging both
/// go through the same conversion, so any tag can always be purged (plan 7.4). Before, unwritable tags were silently dropped,
/// leaving cache entries that could not be purged by the dropped tag. Tags in the forms Hermet uses (starting with `h:`, `path:`, `hermet-`)
/// also become `h:<hash>` so they do not mix with the site's tags.
pub fn tag_key(tag: &str) -> String {
    // Cloudflare compares Cache-Tag values without regard to ASCII case.
    let reserved = ["h:", "path:", "hermet-"].iter().any(|prefix| {
        tag.get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
    });
    if valid_tag(tag) && tag.len() <= 128 && !reserved {
        tag.to_string()
    } else {
        format!("h:{}", short_hash(tag))
    }
}

/// The normalized prefix (`normalize_path`). `Some` only if it starts with `/` and has characters and length that can be written in Cache-Tag.
/// Both the check and the send use the result of this one call.
fn normalized_prefix(prefix: &str) -> Option<String> {
    // ? and # cannot start a path, and // can be read as another host, so they are refused (so that it fails with an error instead of silently matching nothing. 2026-11-18)
    if prefix.contains(['?', '#']) || prefix.starts_with("//") {
        return None;
    }
    // Not passed through `as_requested`: a prefix with a character that needs %xx is refused by `valid_tag` below, so the
    // call fails and says so; it does not miss in silence, which is what `Purge::Page` did
    let prefix = crate::normalize_path(prefix);
    (prefix.starts_with('/') && valid_tag(&prefix)).then_some(prefix)
}

/// The tag of a page, shared by the response and its purge. Equivalent route parameter spellings
/// share a tag even when the Gate keeps their paths distinct for fixed routes.
pub fn path_tag(path: &str) -> String {
    // Escape a literal percent before page_path decodes unreserved bytes. Otherwise a following
    // escape can turn it into a new %xx sequence. Leave valid escapes for page_path to normalize.
    let mut escaped = String::new();
    let mut start = 0;
    for (i, byte) in path.bytes().enumerate() {
        let replacement = match byte {
            b'|' => "%7C",
            b'[' => "%5B",
            b']' => "%5D",
            b'%' if !path
                .as_bytes()
                .get(i + 1..i + 3)
                .is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit)) =>
            {
                "%25"
            }
            _ => continue,
        };
        escaped.push_str(&path[start..i]);
        escaped.push_str(replacement);
        start = i + 1;
    }
    let path = if start == 0 {
        path
    } else {
        escaped.push_str(&path[start..]);
        &escaped
    };
    format!("path:{}", short_hash(&page_path(path)))
}

/// Normalizes paths pointing to the same page to one form. The Gate redirects with this function too (308 if different), so it matches how the Shared Renderer is looked up: drops everything after `#` and `?`,
/// normalizes the `%xx` spelling (`normalize_path`), and drops a trailing `/` (kept when the path is just `/`).
/// Both the Shared Renderer response tag and the `Purge::Page` tag are built from this form, so requesting `/products/1/` or
/// `/products/1#details` purges the `/products/1` page (plan 7.2, 7.4).
pub fn page_path(path: &str) -> String {
    let path = path.split(['#', '?']).next().unwrap_or_default();
    let path = as_requested(&crate::normalize_path(path));
    // Drop the trailing /. When it is only / (or // etc.), keep /
    match path.trim_end_matches('/') {
        "" => "/".to_string(),
        trimmed => trimmed.to_string(),
    }
}

/// A path as it arrives in a request: every character a URL parser writes as `%xx` in a path is written so (UTF-8
/// bytes, uppercase hex): everything outside ASCII, controls, the space, and `"` `<` `>` `^` `` ` `` `{` `}`. The set is the
/// one of the `url` crate, which gives a request its path here (2.5.9 or later, which Cargo.toml requires: it writes `^`
/// as `%5E`, as the URL standard does, and 2.5.8 left it; a test compares the two, so a change of the crate shows).
///
/// The Shared Renderer tags a page with the path of its request, which is always in this form. A path a site writes by hand
/// (`Purge::Page(Url::local("/tags/憲法"))`, a row of the purge queue) may hold the characters themselves; without this the
/// two were hashed differently, the purge named a tag no page has, Cloudflare answered success, and the page stayed
/// cached (2026-11-30). A `%` is left as it is: `normalize_path` has already settled the `%xx` that were written.
fn as_requested(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if c.is_ascii()
            && !c.is_ascii_control()
            && !matches!(c, ' ' | '"' | '<' | '>' | '^' | '`' | '{' | '}')
        {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for byte in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

/// The Cache-Tag of a Shared Renderer response. No tags are dropped.
pub fn cache_tag_header(path: &str, page_tags: &[String]) -> String {
    let mut tags = vec![SHARED_RENDERER_TAG.to_string(), path_tag(path)];
    for t in page_tags {
        let key = tag_key(t);
        if !tags.iter().any(|tag| tag.eq_ignore_ascii_case(&key)) {
            tags.push(key);
        }
    }
    tags.join(",")
}

/// The body the Gate sends to the Shared Renderer (the shape of the `cache.purge()` argument). `None` if there is nothing to purge or a prefix is not a path.
pub fn purge_body(items: &[Purge]) -> Option<String> {
    if items.contains(&Purge::Everything) {
        return Some("{\"purgeEverything\":true}".to_string());
    }
    let mut tags = Vec::new();
    let mut prefixes = Vec::new();
    for item in items {
        // The same check as to_row and from_row (if even one target cannot be requested, the whole request is refused)
        if !item.valid() {
            return None;
        }
        match item {
            Purge::Page(url) => tags.push(path_tag(url.as_str())),
            Purge::Tag(tag) => tags.push(tag_key(tag)),
            Purge::Everything => {}
            Purge::Prefix(prefix) => prefixes.push(normalized_prefix(prefix)?),
        }
    }
    if tags.is_empty() && prefixes.is_empty() {
        return None;
    }
    let quote = |v: &[String]| {
        v.iter()
            .map(|s| format!("\"{s}\""))
            .collect::<Vec<_>>()
            .join(",")
    };
    let mut parts = Vec::new();
    if !tags.is_empty() {
        parts.push(format!("\"tags\":[{}]", quote(&tags)));
    }
    if !prefixes.is_empty() {
        parts.push(format!("\"pathPrefixes\":[{}]", quote(&prefixes)));
    }
    Some(format!("{{{}}}", parts.join(",")))
}

/// What a purge names as it is sent to Cloudflare: the tag (of a page, from its normalized path, or one the site
/// declared) or the normalized prefix. Two purges with the same key purge the same pages: `/products/1` and
/// `/products/1/`, or `/tags/憲法` and `/tags/%E6%86%B2%E6%B3%95`. `None` for one that cannot be requested. Made once
/// for each target and kept in a set ([`distinct_purges`], [`take_from_queue`]): a page's key hashes its normalized path.
fn purge_key(item: &Purge) -> Option<(bool, String)> {
    if !item.valid() {
        return None;
    }
    Some(match item {
        Purge::Page(url) => (false, path_tag(url.as_str())),
        Purge::Tag(tag) => (false, tag_key(tag).to_ascii_lowercase()),
        Purge::Prefix(prefix) => (true, normalized_prefix(prefix)?),
        Purge::Everything => (true, String::new()),
    })
}

/// `items` with each target once, the first of the ones that name the same pages ([`purge_key`]), in their order. Done
/// before they are split into calls ([`purge_batches`]), so that a URL named twice is not sent twice, in one call or in
/// two. A target that cannot be requested is kept as it is, so that the check of the whole request still refuses it.
pub fn distinct_purges(items: &[Purge]) -> Vec<Purge> {
    let mut seen = std::collections::HashSet::new();
    items
        .iter()
        .filter(|item| match purge_key(item) {
            Some(key) => seen.insert(key),
            None => true,
        })
        .cloned()
        .collect()
}

/// How many targets one purge can request (Cloudflare's limit: up to 100 tags and prefixes combined).
pub const PURGE_ITEMS_PER_CALL: usize = 100;

/// The body size limit (bytes) for one purge sent to the Shared Renderer. The Shared Renderer entry point stops reading at `BODY_LIMIT` (64 KiB), so this is smaller.
/// A prefix can be up to 1,024 bytes, so sending 100 at once exceeds 100 KiB and the Shared Renderer refuses with 413 (added 2026-11-18 after a review comment).
pub const PURGE_BODY_MAX: usize = 60 * 1024;

/// The size of `{"tags":[],"pathPrefixes":[]}` (with some margin).
const PURGE_BODY_OVERHEAD: usize = 32;

/// The size of one target in the body (`"value",`). `None` for an invalid target.
fn purge_entry_len(item: &Purge) -> Option<usize> {
    let value = match item {
        Purge::Page(url) if item.valid() => path_tag(url.as_str()),
        Purge::Tag(tag) if item.valid() => tag_key(tag),
        Purge::Prefix(prefix) => normalized_prefix(prefix)?,
        Purge::Everything => return Some(0),
        _ => return None,
    };
    Some(value.len() + 3)
}

/// Counts what goes into one purge. Checks both the count (100) and the body size (`PURGE_BODY_MAX`).
/// The Gate's `Deps::purge` and the scheduled job split with the same counting (so neither one alone sends an oversized body).
#[derive(Debug, Clone)]
pub struct PurgeBatch {
    count: usize,
    bytes: usize,
}

impl Default for PurgeBatch {
    fn default() -> Self {
        PurgeBatch {
            count: 0,
            bytes: PURGE_BODY_OVERHEAD,
        }
    }
}

impl PurgeBatch {
    /// Whether `item` fits in this batch. If it does, counts it and returns `true`. The first one always fits (`valid` already refuses a target that exceeds the limit on its own).
    /// An invalid target is not counted and returns `true` (`purge_body` refuses it when sending).
    pub fn try_add(&mut self, item: &Purge) -> bool {
        let Some(len) = purge_entry_len(item) else {
            return true;
        };
        if self.count > 0
            && (self.count + 1 > PURGE_ITEMS_PER_CALL || self.bytes + len > PURGE_BODY_MAX)
        {
            return false;
        }
        self.count += 1;
        self.bytes += len;
        true
    }
}

/// What one purge of the purge queue takes from the front of its rows ([`take_from_queue`]).
#[derive(Debug, PartialEq)]
pub struct QueueTake {
    /// The targets to send, each once, in the order of their rows.
    pub items: Vec<Purge>,
    /// How many rows from the front the purge accounts for: the rows of `items`, the rows naming the same pages as one
    /// of them, and the rows that cannot be read. They are deleted when the purge is accepted; the rows after stay.
    pub taken: usize,
    /// The positions of the rows that cannot be read (`None`), among the ones taken.
    pub unreadable: Vec<usize>,
}

/// Takes from the front of the purge queue's rows what fits in one purge (up to 100 targets, and a body within the
/// Shared Renderer's limit), stopping at the first row that does not fit, which stays queued with the ones after it. A row
/// naming the same pages as a row taken before it ([`purge_key`]: `/a` and `/a/`) is taken without being sent again.
/// Each row's key is made once and looked up in a set: comparing each row with the ones before made the keys of both
/// again for each pair, up to 4,950 pairs for 100 rows, each hashing a normalized path.
pub fn take_from_queue(rows: impl IntoIterator<Item = Option<Purge>>) -> QueueTake {
    let mut take = QueueTake {
        items: Vec::new(),
        taken: 0,
        unreadable: Vec::new(),
    };
    let mut batch = PurgeBatch::default();
    let mut seen = std::collections::HashSet::new();
    for row in rows {
        match row {
            Some(item) => {
                let key = purge_key(&item);
                if !key.as_ref().is_some_and(|key| seen.contains(key)) {
                    if !batch.try_add(&item) {
                        break;
                    }
                    seen.extend(key);
                    take.items.push(item);
                }
            }
            None => take.unreadable.push(take.taken),
        }
        take.taken += 1;
    }
    take
}

/// Splits `items` into chunks that fit in one purge each (returns each range).
pub fn purge_batches(items: &[Purge]) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut batch = PurgeBatch::default();
    for (i, item) in items.iter().enumerate() {
        if !batch.try_add(item) {
            out.push(start..i);
            start = i;
            batch = PurgeBatch::default();
            let _ = batch.try_add(item);
        }
    }
    if start < items.len() {
        out.push(start..items.len());
    }
    out
}

/// Whether a purge response means it was refused by the rate limit (plan 7.4, V15).
/// The form confirmed in production (2026-11-16): `{"success":false,"errors":[{"code":1134,"message":"Unable to purge, rate limit reached. …"}]}`.
/// Identified by code 1134, and as a fallback also by the text "rate limit".
pub fn purge_rate_limited(response: &str) -> bool {
    let compact: String = response
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    compact.contains("\"success\":false")
        && (compact.contains("\"code\":1134")
            || response.to_ascii_lowercase().contains("rate limit"))
}

#[cfg(test)]
mod tests {
    /// `as_requested` writes as `%xx` exactly what the URL parser of the runtime does (the `url` crate, which gives a
    /// request its path): a path that came through the parser is not changed again. `page_path` is also what the Gate
    /// redirects to (308 when it differs from the request's path), so a character the parser leaves must be left here.
    #[test]
    fn a_requests_path_is_already_in_the_form_of_a_purge() {
        let every_ascii: String = (0x20u8..0x7f)
            .filter(|c| !matches!(c, b'/' | b'?' | b'#' | b'%' | b'\\'))
            .map(|c| c as char)
            .collect();
        for raw in [
            format!("/a{every_ascii}z"),
            "/tags/憲法".to_string(),
            "/a b/c\u{7f}d".to_string(),
            "/é/ü".to_string(),
        ] {
            let parsed = url::Url::parse(&format!("https://x{raw}")).unwrap();
            assert_eq!(as_requested(parsed.path()), parsed.path(), "{raw:?}");
            assert_eq!(
                as_requested(&raw),
                parsed.path(),
                "what a site writes becomes what a request has: {raw:?}"
            );
        }
    }

    /// A path written by hand and the path of the request name the same page: the tag of a purge is the tag the Shared Renderer
    /// put on the page, whatever characters the path holds.
    #[test]
    fn a_purge_names_the_page_as_its_request_did() {
        // What the browser sends for /tags/憲法, and what a handler writes after reading the route value
        let requested = "/tags/%E6%86%B2%E6%B3%95";
        for written in [
            "/tags/憲法",
            "/tags/%e6%86%b2%e6%b3%95",
            "/tags/憲法/",
            "/tags/憲法?x=1",
            "/tags/%E6%86%B2法",
        ] {
            assert_eq!(page_path(written), requested, "{written}");
            assert_eq!(path_tag(written), path_tag(requested), "{written}");
        }
        assert_eq!(
            page_path("/a b/\"c\"<d>`{e}^"),
            "/a%20b/%22c%22%3Cd%3E%60%7Be%7D%5E"
        );
        // Plain paths are as they were
        for same in [
            "/",
            "/products/1",
            "/a-b_c.d~e/f",
            "/c++",
            "/x,y;z=1:@",
            "/a%2Fb",
        ] {
            assert_eq!(page_path(same), same);
        }
        // A prefix with such a character is refused, as before: it fails where it is written, and does not miss in silence
        assert_eq!(normalized_prefix("/tags/憲"), None);
        assert_eq!(
            normalized_prefix("/products/").as_deref(),
            Some("/products/")
        );
    }

    #[test]
    /// Each target is sent once, by what it names (Issue #302, part 5): before the split into calls, so a URL named twice
    /// is not sent twice even when the two would be in different calls
    fn a_target_named_twice_is_sent_once() {
        let page = |path: &str| Purge::Page(crate::Url::local(path).unwrap());
        let items = [
            page("/ja/articles/1"),
            page("/articles/1"),
            page("/ja/articles/1/"),
            page("/ja/articles/1#top"),
            Purge::Tag("news".into()),
            Purge::Tag("news".into()),
            Purge::Prefix("/docs".into()),
            Purge::Prefix("/%64ocs".into()),
            page("/articles/1"),
        ];
        assert_eq!(
            distinct_purges(&items),
            [
                page("/ja/articles/1"),
                page("/articles/1"),
                Purge::Tag("news".into()),
                Purge::Prefix("/docs".into())
            ]
        );
        // A page written with its characters and with their %xx is one tag
        assert_eq!(
            distinct_purges(&[page("/tags/憲法"), page("/tags/%E6%86%B2%E6%B3%95")]).len(),
            1
        );
        // A tag a site declares is never the tag of a page (path: is reserved): both are sent
        let tag = Purge::Tag(path_tag("/a"));
        assert_eq!(
            distinct_purges(&[page("/a"), tag.clone()]),
            [page("/a"), tag]
        );
        // 150 targets, each twice, the second time after the first 100: one call of 100 and one of 50, not three calls
        let many: Vec<Purge> = (0..150)
            .chain(0..150)
            .map(|n| page(&format!("/p/{n}")))
            .collect();
        let distinct = distinct_purges(&many);
        assert_eq!(distinct.len(), 150);
        assert_eq!(purge_batches(&distinct), vec![0..100, 100..150]);
        // A target that cannot be requested stays, so the request is still refused as a whole
        let bad = Purge::Tag(String::new());
        assert_eq!(
            distinct_purges(&[bad.clone(), bad.clone(), page("/a")]),
            [bad.clone(), bad.clone(), page("/a")]
        );
        assert!(
            purge_key(&page("/a")) == purge_key(&page("/a/"))
                && purge_key(&page("/a")) != purge_key(&page("/b"))
                && purge_key(&bad).is_none()
        );
    }

    #[test]
    fn the_queue_takes_a_row_naming_the_same_pages_and_stops_at_the_first_that_does_not_fit() {
        let page = |p: &str| Purge::Page(crate::Url::local(p).unwrap());
        // Prefixes of 1,024 bytes, as many as fit in one purge after /a; the next one does not fit
        let long: Vec<Purge> = (0..100)
            .map(|n| Purge::Prefix(format!("/{n:03}{}", "a".repeat(1020))))
            .collect();
        let fit = purge_batches(&[vec![page("/a")], long.clone()].concat())[0].end - 1;
        assert!(fit < 99, "the body, not the count, stops the purge: {fit}");
        let mut rows = vec![Some(page("/a")), Some(page("/a/")), None];
        rows.extend(long[..fit].iter().cloned().map(Some));
        // The same page again when the purge is full: taken, since it is not sent again
        rows.push(Some(page("/a#top")));
        rows.push(Some(long[fit].clone()));
        rows.push(Some(page("/a")));
        let take = take_from_queue(rows);
        assert_eq!(
            take.items,
            [vec![page("/a")], long[..fit].to_vec()].concat()
        );
        // /a, /a/, the unreadable row, the prefixes that fit and /a#top; the prefix that does not fit and the row after stay
        assert_eq!(take.taken, 3 + fit + 1);
        assert_eq!(take.unreadable, [2]);
        assert!(purge_body(&take.items).unwrap().len() <= PURGE_BODY_MAX);
        // Nothing to take; and the same long prefix twice: sent once, both rows taken
        assert_eq!(
            take_from_queue(Vec::new()),
            QueueTake {
                items: Vec::new(),
                taken: 0,
                unreadable: Vec::new()
            }
        );
        assert_eq!(
            take_from_queue([Some(long[0].clone()), Some(long[0].clone())]).taken,
            2
        );
    }

    #[test]
    fn purge_batches_fit_count_and_body() {
        // 100 prefixes of 1,024 bytes: one batch by count, but the body exceeds 100 KiB. Split by the body limit
        let long: Vec<Purge> = (0..100)
            .map(|n| Purge::Prefix(format!("/{n:03}{}", "a".repeat(1020))))
            .collect();
        assert!(
            long.iter().all(|p| p.valid()),
            "a 1,024-byte prefix can be requested"
        );
        assert!(
            purge_body(&long).unwrap().len() > crate::BODY_LIMIT,
            "together they exceed the Shared Renderer's limit"
        );
        let batches = purge_batches(&long);
        assert!(batches.len() >= 2, "{batches:?}");
        let mut next = 0;
        for r in &batches {
            assert_eq!(r.start, next);
            next = r.end;
            let body = purge_body(&long[r.clone()]).unwrap();
            assert!(
                body.len() <= PURGE_BODY_MAX && body.len() <= crate::BODY_LIMIT,
                "{}",
                body.len()
            );
            assert!(r.len() <= PURGE_ITEMS_PER_CALL);
        }
        assert_eq!(next, long.len());
        // Short ones are split by count (100)
        let tags: Vec<Purge> = (0..250).map(|n| Purge::Tag(format!("t{n}"))).collect();
        assert_eq!(purge_batches(&tags), vec![0..100, 100..200, 200..250]);
        assert_eq!(purge_batches(&[]), Vec::<std::ops::Range<usize>>::new());
    }

    #[test]
    fn page_tags_cover_equivalent_spellings_in_responses_and_purges() {
        let route = crate::Pattern::parse("/tags/{name}");
        let page = |path: &str| Purge::Page(crate::Url::local(path).unwrap());
        for (literal, encoded) in [
            ("/tags/a|b", "/tags/a%7Cb"),
            ("/tags/[a", "/tags/%5Ba"),
            ("/tags/a]", "/tags/a%5D"),
            ("/tags/100%", "/tags/100%25"),
        ] {
            let value = |path: &str| {
                route
                    .matches(path)
                    .unwrap()
                    .get("name")
                    .unwrap()
                    .to_string()
            };
            assert_eq!(value(literal), value(encoded));
            let tag = path_tag(encoded);
            assert_eq!(
                cache_tag_header(literal, &[]),
                cache_tag_header(encoded, &[])
            );
            assert_eq!(
                purge_body(&[page(literal)]),
                Some(format!(r#"{{"tags":["{tag}"]}}"#))
            );
            assert_eq!(
                distinct_purges(&[page(literal), page(encoded)]),
                [page(literal)]
            );
            assert_eq!(path_tag(&format!("{literal}/?from=home#top")), tag);
            assert_ne!(path_tag(&format!("/ja{literal}")), tag);
        }
    }

    #[test]
    fn page_tags_protect_literal_percent_signs_before_normalization() {
        for (written, encoded) in [
            ("/%4%41", "/%254A"),
            ("/%4", "/%254"),
            ("/%zz", "/%25zz"),
            ("/%%", "/%25%25"),
            ("/日本語/[a|b]%", "/日本語/%5ba%7cb%5d%25"),
        ] {
            assert_eq!(path_tag(written), path_tag(encoded), "{written}");
        }
        assert_ne!(path_tag("/%4%41"), path_tag("/J"));
        assert_ne!(path_tag("/a%257C"), path_tag("/a|"));
        assert_ne!(path_tag("/a%2Fb"), path_tag("/a/b"));
    }

    #[test]
    fn page_tags_leave_fixed_routes_redirects_and_prefixes_alone() {
        for path in ["/a|b", "/a%7Cb", "/[x]", "/%5Bx%5D", "/100%", "/100%25"] {
            assert_eq!(page_path(path), path);
            assert!(crate::Pattern::parse(path).matches(path).is_some());
            assert_eq!(normalized_prefix(path).as_deref(), Some(path));
        }
        assert!(crate::Pattern::parse("/a|b").matches("/a%7Cb").is_none());
        assert_eq!(page_path("/a%7cb/"), "/a%7Cb");
        for path in ["/", "/tags/c++", "/tags/a%7Cb", "/tags/100%25", "/ja/記事"] {
            assert_eq!(
                path_tag(path),
                format!("path:{}", short_hash(&page_path(path)))
            );
        }
    }

    #[test]
    fn page_path_matches_gate() {
        let base = path_tag("/products/1");
        for same in [
            "/products/1/",
            "/products/1//",
            "/products/1#details",
            "/products/1?x=1",
            "/products/%31",
            "/products/1/?a=1#b",
        ] {
            assert_eq!(path_tag(same), base, "{same}");
        }
        // A value written with %xx or as it is: one page, one tag (Purge::Page of either reaches both requests)
        assert_eq!(path_tag("/tags/c%2B%2B"), path_tag("/tags/c++"));
        assert_eq!(page_path("/"), "/");
        assert_eq!(page_path("//"), "/");
        assert_eq!(page_path("/?a=1"), "/");
        assert_ne!(path_tag("/products/2"), base);
        // The Page in purge_body is requested with the same tag
        let body = purge_body(&[Purge::Page(
            crate::Url::local("/products/1/#details").unwrap(),
        )])
        .unwrap();
        assert!(body.contains(&base), "{body}");
    }

    #[test]
    fn queue_rows_round_trip_and_validate() {
        for p in [
            Purge::Page(crate::Url::local("/products/1").unwrap()),
            Purge::Tag("catalog".into()),
            Purge::Tag("not a valid tag, é".into()),
            Purge::Prefix("/products/".into()),
            Purge::Everything,
        ] {
            let (kind, value) = p.to_row().expect("becomes a row");
            assert_eq!(Purge::from_row(kind, &value), Some(p.clone()), "{p:?}");
            assert!(purge_body(&[p.clone()]).is_some(), "{p:?}");
        }
        // An invalid prefix becomes neither a row nor a purge (same check). A row left in the queue drops only that row
        for bad in [
            "/a b",
            "/a,b",
            "products",
            "",
            "/products/?a=1",
            "/products/#x",
            "//evil/",
        ] {
            let p = Purge::Prefix(bad.into());
            assert!(
                !p.valid() && p.to_row().is_none() && purge_body(&[p]).is_none(),
                "{bad}"
            );
            assert!(Purge::from_row("prefix", bad).is_none(), "{bad}");
        }
        assert!(Purge::from_row("prefix", &format!("/{}", "a".repeat(2000))).is_none());
        assert!(Purge::from_row("tag", "").is_none());
        // An empty tag and an https Page become neither a purge nor a row (the result does not depend on whether the limit refused it)
        for p in [
            Purge::Tag(String::new()),
            Purge::Page(crate::Url::https("https://shop.example/products/1").unwrap()),
            Purge::Page(crate::Url::fragment("details").unwrap()),
        ] {
            assert!(
                !p.valid() && p.to_row().is_none() && purge_body(&[p.clone()]).is_none(),
                "{p:?}"
            );
            assert!(
                purge_body(&[Purge::Tag("ok".into()), p.clone()]).is_none(),
                "{p:?}"
            );
        }
        assert!(Purge::from_row("page", "https://shop.example/products/1").is_none());
        // A prefix is stored in normalized form
        assert_eq!(
            Purge::Prefix("/law/%e3%81%82/".into()).to_row(),
            Some(("prefix", "/law/%E3%81%82/".to_string()))
        );
        assert!(Purge::from_row("unknown", "/x").is_none());
        assert!(PURGE_QUEUE_SCHEMA.contains("'everything'"));
    }

    use super::*;
    use crate::Url;

    #[test]
    fn tag_matching_keeps_the_first_spelling_and_preserves_path_case() {
        let tag = |s: &str| Purge::Tag(s.into());
        let items = [
            tag("News"),
            tag("NEWS"),
            Purge::Prefix("/A".into()),
            Purge::Prefix("/a".into()),
        ];
        assert_eq!(
            distinct_purges(&items),
            [items[0].clone(), items[2].clone(), items[3].clone()]
        );
        assert_eq!(
            cache_tag_header("/", &["News".into(), "NEWS".into()]),
            cache_tag_header("/", &["News".into()])
        );
        assert!(tag_key("あ").starts_with("h:"));
    }

    #[test]
    fn tags_and_purge_body() {
        let p1 = path_tag("/products/1");
        assert!(p1.starts_with("path:") && p1.len() == 5 + 32 && valid_tag(&p1));
        // Unwritable tags are not dropped; they are added as h:<hash>
        let header = cache_tag_header(
            "/products/1",
            &[
                "product-1".into(),
                "bad tag".into(),
                "x,y".into(),
                "product-1".into(),
            ],
        );
        let parts: Vec<&str> = header.split(',').collect();
        assert_eq!(parts.len(), 5, "{header}");
        assert_eq!(
            &parts[..3],
            &["hermet-shared-renderer", p1.as_str(), "product-1"]
        );
        assert!(parts[3].starts_with("h:") && parts[4].starts_with("h:") && parts[3] != parts[4]);
        // Adding and purging produce the same form
        let body = purge_body(&[Purge::Tag("x,y".into())]).unwrap();
        assert_eq!(body, format!(r#"{{"tags":["{}"]}}"#, parts[4]));
        // Tags that could mix with Hermet's forms are hashed
        for t in [
            "hermet-shared-renderer",
            "path:abc",
            "h:abc",
            "HERmet-test",
            "Path:abc",
            "H:abc",
        ] {
            assert!(tag_key(t).starts_with("h:") && tag_key(t) != t, "{t}");
        }
        assert_eq!(tag_key(&"a".repeat(128)), "a".repeat(128));
        assert!(tag_key(&"a".repeat(129)).starts_with("h:"));
        // A path containing , and differences in % case both become one tag
        assert!(valid_tag(&path_tag("/products/red,blue")));
        assert_eq!(path_tag("/a/%e3%81%82"), path_tag("/a/%E3%81%82"));
        let body = purge_body(&[
            Purge::Page(Url::local("/products/1?x=1").unwrap()),
            Purge::Tag("catalog".into()),
            Purge::Prefix("/products/".into()),
        ]);
        assert_eq!(
            body.unwrap(),
            format!(r#"{{"tags":["{p1}","catalog"],"pathPrefixes":["/products/"]}}"#)
        );
        assert!(
            valid_tag("path:/a/b")
                && !valid_tag("")
                && !valid_tag("a b")
                && !valid_tag("あ")
                && !valid_tag("a\"b")
        );
        assert!(purge_body(&[]).is_none());
        assert!(purge_body(&[Purge::Prefix("products".into())]).is_none());
        assert!(purge_body(&[Purge::Prefix("https://x/".into())]).is_none());
    }

    #[test]
    fn rate_limit_response() {
        let limited = r#"{"success":false,"errors":[{"code":1134,"message":"Unable to purge, rate limit reached. Please wait and consider throttling your request speed"}]}"#;
        assert!(purge_rate_limited(limited));
        assert!(purge_rate_limited(
            r#"{ "success": false, "errors": [ { "code": 1134 } ] }"#
        ));
        assert!(!purge_rate_limited(r#"{"success":true,"errors":[]}"#));
        assert!(!purge_rate_limited(
            r#"{"success":false,"errors":[{"code":1001,"message":"Invalid tag"}]}"#
        ));
    }

    #[test]
    fn queue_rows() {
        let page = Purge::Page(Url::local("/products/a,b").unwrap());
        assert_eq!(page.to_row(), Some(("page", "/products/a,b".to_string())));
        assert_eq!(Purge::from_row("page", "/products/a,b"), Some(page));
        assert_eq!(
            Purge::from_row("tag", "law-minpo"),
            Some(Purge::Tag("law-minpo".into()))
        );
        assert_eq!(
            Purge::from_row("prefix", "/law/"),
            Some(Purge::Prefix("/law/".into()))
        );
        for (k, v) in [
            ("page", "products/1"),
            ("page", "//evil"),
            ("tag", ""),
            ("prefix", "law"),
            ("x", "y"),
        ] {
            assert_eq!(Purge::from_row(k, v), None, "{k} {v}");
        }
        // The purge-everything target becomes a queue row too (before, it did not become a row and was silently lost when queued)
        assert_eq!(
            Purge::Everything.to_row(),
            Some(("everything", String::new()))
        );
        assert_eq!(Purge::from_row("everything", ""), Some(Purge::Everything));
        assert_eq!(
            purge_body(&[Purge::Tag("a".into()), Purge::Everything]).unwrap(),
            r#"{"purgeEverything":true}"#
        );
        assert!(PURGE_QUEUE_SCHEMA.contains(PURGE_QUEUE_TABLE));
    }

    /// What the Shared Renderer's responses are kept under (Issue #165): the version for everything that ends at the deploy,
    /// and for a page kept across deploys a value without the version.
    #[test]
    fn shared_renderer_props_name_the_version_or_what_a_kept_page_was_made_of() {
        use serde_json::json;
        assert_eq!(
            shared_renderer_props("v1", None, None),
            json!({ "version": "v1" })
        );
        assert_eq!(
            shared_renderer_props("v1", Some("member"), None),
            json!({ "version": "v1", "member": "member" })
        );
        // A kept page: the same props under every version
        let kept = kept_key("0123abcd", 3, 3600, 60, &[]);
        assert_eq!(kept, "0123abcd.3.3600.60");
        assert_eq!(
            shared_renderer_props("v1", None, Some(&kept)),
            json!({ "kept": "0123abcd.3.3600.60" })
        );
        assert_eq!(
            shared_renderer_props("v1", None, Some(&kept)),
            shared_renderer_props("v2", None, Some(&kept))
        );
        // Each part of the key gives another entry: the site's files, policy and templates, the page's version, and the two lengths of time
        for other in [
            kept_key("0123abce", 3, 3600, 60, &[]),
            kept_key("0123abcd", 4, 3600, 60, &[]),
            kept_key("0123abcd", 3, 300, 60, &[]),
            kept_key("0123abcd", 3, 3600, 61, &[]),
        ] {
            assert_ne!(other, kept);
        }
        // Everything else has the version, so two versions never share it
        assert_ne!(
            shared_renderer_props("v1", None, None),
            shared_renderer_props("v2", None, None)
        );
        assert_ne!(
            shared_renderer_props("v1", Some("member"), None),
            shared_renderer_props("v2", Some("member"), None)
        );
        assert_ne!(
            shared_renderer_props("v1", Some("member"), None),
            shared_renderer_props("v1", Some("staff"), None)
        );
        // The Shared Renderer returns a response only under the props the Gate makes for it
        assert!(shared_renderer_props_match(
            Some(&json!({ "version": "v1" })),
            "v1",
            None,
            None
        ));
        assert!(shared_renderer_props_match(
            Some(&json!({ "kept": "0123abcd.3.3600.60" })),
            "v1",
            None,
            Some(&kept)
        ));
        assert!(shared_renderer_props_match(
            Some(&json!({ "member": "member", "version": "v1" })),
            "v1",
            Some("member"),
            None
        ));
        for (received, member, kept) in [
            // No props (a call that named nothing would be shared by every version)
            (None, None, None),
            (Some(json!({})), None, None),
            (Some(json!(null)), None, None),
            // Another version's, or the wrong kind for the response
            (Some(json!({ "version": "v0" })), None, None),
            (Some(json!({ "version": "v1" })), Some("member"), None),
            (
                Some(json!({ "version": "v1", "member": "staff" })),
                Some("member"),
                None,
            ),
            (
                Some(json!({ "version": "v1" })),
                None,
                Some("0123abcd.3.3600.60"),
            ),
            (
                Some(json!({ "kept": "0123abcd.3.300.60" })),
                None,
                Some("0123abcd.3.3600.60"),
            ),
            (Some(json!({ "kept": "0123abcd.3.3600.60" })), None, None),
            (
                Some(json!({ "version": "v1", "kept": "0123abcd.3.3600.60" })),
                None,
                Some("0123abcd.3.3600.60"),
            ),
        ] {
            assert!(
                !shared_renderer_props_match(received.as_ref(), "v1", member, kept),
                "{received:?} {member:?} {kept:?}"
            );
        }
    }

    /// A kept page with Server Islands (Issue #222): the names of its placeholders are part of what it is cached under,
    /// so HTML an earlier deploy cached is used only by a build that fills the same placeholders.
    #[test]
    fn a_kept_page_is_cached_under_the_names_of_its_server_island_placeholders() {
        let key = |names: &[&str]| kept_key("0123abcd", 3, 3600, 60, names);
        assert_eq!(
            key(&["header", "favorite"]),
            "0123abcd.3.3600.60.favorite,header"
        );
        // The order the Islands are wired in is not part of it
        assert_eq!(key(&["favorite", "header"]), key(&["header", "favorite"]));
        // Another set of names is another entry: one more, one fewer, one renamed, none
        for other in [
            key(&["favorite", "header", "cart"]),
            key(&["favorite"]),
            key(&["favorite", "cart"]),
            key(&[]),
        ] {
            assert_ne!(other, key(&["favorite", "header"]));
        }
        // Two lists never give the same text, whatever the names hold
        assert_eq!(key(&["a,b"]), "0123abcd.3.3600.60.a%2Cb");
        assert_ne!(key(&["a,b"]), key(&["a", "b"]));
        assert_ne!(key(&["a%2Cb"]), key(&["a,b"]));
        // The props carry it, so the Gate and the Shared Renderer name the same entry
        let kept = key(&["favorite"]);
        assert_eq!(
            shared_renderer_props("v1", None, Some(&kept)),
            serde_json::json!({ "kept": "0123abcd.3.3600.60.favorite" })
        );
        assert!(!shared_renderer_props_match(
            Some(&serde_json::json!({ "kept": "0123abcd.3.3600.60" })),
            "v1",
            None,
            Some(&kept)
        ));
    }

    #[test]
    fn keep_across_deploys_is_for_a_public_page_with_a_ttl() {
        let ttl = CachePolicy::Chosen(Cache::Ttl(3600));
        assert_eq!(
            keep_across_deploys_refusal("/articles/{id}", ttl, false, false, false),
            None
        );
        let access = keep_across_deploys_refusal("/a", ttl, false, true, false).expect("refused");
        assert!(access.contains("it has cloudflare_access"), "{access}");
        let said = |cache, only_for, prerender| {
            keep_across_deploys_refusal("/a", cache, only_for, false, prerender).expect("refused")
        };
        assert!(said(ttl, true, false).contains("page /a cannot be kept across deploys: it has only_for (access is restricted). .keep_across_deploys(version) is for a public page that is cached with .cache(Cache::Ttl(seconds))"));
        assert!(said(CachePolicy::UntilDeploy, false, false)
            .contains(".until_deploy(), which ends at the deploy"));
        assert!(said(CachePolicy::Chosen(Cache::None), false, false)
            .contains("Cache::None, so nothing of it is kept"));
        // A generated page says so, and not which cache it has (it has none)
        let generated = said(CachePolicy::Chosen(Cache::None), false, true);
        assert!(
            generated.contains("generated at build time") && !generated.contains("Cache::None"),
            "{generated}"
        );
        // Every reason is named
        let all = said(CachePolicy::UntilDeploy, true, false);
        assert!(
            all.contains("until_deploy") && all.contains("only_for"),
            "{all}"
        );
    }

    #[test]
    fn cache_control_per_choice() {
        assert_eq!(
            CachePolicy::UntilDeploy.cache_control(),
            "public, max-age=31536000"
        );
        assert_eq!(
            CachePolicy::Chosen(Cache::Ttl(300)).cache_control(),
            "public, max-age=300"
        );
        assert_eq!(CachePolicy::Chosen(Cache::None).cache_control(), "no-cache");
    }
}
