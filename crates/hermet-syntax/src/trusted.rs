//! Check for trusted HTML (plan 10.3, D29). An allowlist: only what is listed gets through.
//!
//! The check for inserting already-converted HTML stored in a database (the body of an article or a statute) directly into the Shared Renderer.
//! It does not try to interpret and sanitize. It only accepts a narrow syntax that Hermet and browsers read the same way.
//!
//! - Tags: only those used in body text (the list below). Attributes: only those allowed for each tag
//! - `id` must start with `c-`: the prefix is reserved for this content, and the site's templates and Client Islands use
//!   other ids, so an id here is not one the page's JS looks for (DOM clobbering). After the
//!   prefix, a list of what is refused, not of what is allowed: whitespace, control characters, `"` `'` `<` `>` `&`
//!   `` ` ``, the characters that change the direction of text, `%` and `:~:`. A heading id in any script passes, with
//!   an emoji or a combining mark in it, and a footnote id such as `c-fn:1`
//! - `href`: same-site path, https with a host name, or `#c-…` only (`#` and an allowed `id`). The only character reference
//!   allowed in it is `&amp;` (query separator)
//! - `<img>`: `src` is a same-site path, and `alt` is required
//! - `role`: the three values a converter writes on footnotes (`<a href>`; `<div>`, `<section>`), plus `region` on `<div>` for a scrollable region such as a wrapped table
//! - `tabindex`: `"0"` only, on `<div>` and `<pre>` only (so a scrollable table wrapper or code block can be focused and scrolled from the keyboard without JavaScript)
//! - Attributes are quoted with `"`. End tags are required. Only nesting that browsers do not rearrange is allowed
//! - Comments, `<!`, `<?`, unknown tags such as `<svg>`, unquoted attributes, and unknown character references are rejected as unreadable

/// Tags with no content.
const VOID: &[&str] = &["br", "hr", "img", "source"];
/// Phrasing tags (their content must also be phrasing tags only).
const PHRASING: &[&str] = &[
    "a", "abbr", "b", "br", "cite", "code", "del", "em", "i", "img", "ins", "mark", "picture", "q", "ruby", "rp", "rt", "s", "small", "span",
    "strong", "sub", "sup", "time", "u",
];
/// Tags whose content can only be phrasing tags.
const PHRASING_ONLY: &[&str] = &["p", "h1", "h2", "h3", "h4", "h5", "h6", "pre", "dt"];
/// Tags that can also contain other blocks (paragraphs, lists, tables, and so on).
const FLOW: &[&str] = &["div", "section", "article", "blockquote", "li", "dd", "td", "th", "figure", "figcaption", "caption"];
/// Tags that are allowed only inside specific parents (so browsers do not rearrange them).
const PARENT: &[(&str, &[&str])] = &[
    ("li", &["ul", "ol"]),
    ("dt", &["dl"]),
    ("dd", &["dl"]),
    ("tr", &["thead", "tbody", "tfoot"]),
    ("td", &["tr"]),
    ("th", &["tr"]),
    ("thead", &["table"]),
    ("tbody", &["table"]),
    ("tfoot", &["table"]),
    ("caption", &["table"]),
    ("rt", &["ruby"]),
    ("rp", &["ruby"]),
    ("figcaption", &["figure"]),
    ("source", &["picture"]),
];
/// Tags that can only contain specific children (whitespace text is allowed).
const CHILDREN: &[(&str, &[&str])] = &[
    ("ul", &["li"]),
    ("ol", &["li"]),
    ("dl", &["dt", "dd"]),
    ("table", &["caption", "thead", "tbody", "tfoot"]),
    ("thead", &["tr"]),
    ("tbody", &["tr"]),
    ("tfoot", &["tr"]),
    ("tr", &["td", "th"]),
    ("picture", &["source", "img"]),
];
/// Attributes allowed on every tag. `aria-label` is text (a name for a region such as the footnotes; added 2026-12-06, Issue #128).
/// `aria-labelledby` and `aria-describedby` reference `c-…` ids, and `aria-hidden` is `"true"` or `"false"`.
const GLOBAL_ATTRS: &[&str] = &["id", "class", "lang", "title", "aria-label", "aria-labelledby", "aria-describedby", "aria-hidden"];
/// The values of `role`, each with the tags that may carry it: the ones a Markdown converter writes on footnotes
/// (goldmark's form, as fhl 0.8.0 writes them), from the Digital Publishing WAI-ARIA Module, plus `region` on `<div>`
/// (a named scrollable region such as a wrapped Markdown table). They say what the element is to a screen reader: the
/// link to a note, the link back from a note (each an `<a>` with `href`: a link that leads there), the section of notes
/// (a `<div>` or `<section>`), and a named region (`<div>`). A role on another tag (a paragraph called a link), and a
/// role that changes how an element is operated (`button`, `dialog`) or hides it (`presentation`), do not pass.
const ROLES: &[(&str, &[&str])] = &[
    ("doc-noteref", &["a"]),
    ("doc-backlink", &["a"]),
    ("doc-endnotes", &["div", "section"]),
    ("region", &["div"]),
];
/// Attributes allowed per tag.
const TAG_ATTRS: &[(&str, &[&str])] = &[
    ("a", &["href"]),
    ("div", &["tabindex"]),
    ("img", &["src", "alt", "width", "height", "loading", "decoding"]),
    ("source", &["srcset", "media", "width", "height"]),
    ("pre", &["tabindex"]),
    ("td", &["colspan", "rowspan", "headers"]),
    ("th", &["colspan", "rowspan", "scope", "headers"]),
    ("ol", &["start"]),
    ("time", &["datetime"]),
];
/// Attributes a tag must have. An `<img>` without `src` shows nothing, and one without `alt` gives a screen reader the
/// file's name (a decorative image says so with `alt=""`). A `<source>` inside `<picture>` must name its `srcset`.
const REQUIRED_ATTRS: &[(&str, &[&str])] = &[("img", &["src", "alt"]), ("source", &["srcset"])];
/// Character references allowed in text and attribute values. `&#34;` is the same `"` as `&quot;` (Go's standard escaping writes it this way: fhl, goldmark, Hugo, etc.
/// Added 2026-11-21). `href`, `id`, and `class` follow their own rules instead of this list
const ENTITIES: &[&str] = &["&amp;", "&lt;", "&gt;", "&quot;", "&#34;", "&#39;", "&nbsp;"];

fn allowed_tag(name: &str) -> bool {
    PHRASING.contains(&name) || PHRASING_ONLY.contains(&name) || FLOW.contains(&name) || CHILDREN.iter().any(|(t, _)| *t == name) || VOID.contains(&name)
}

fn allowed_attr(tag: &str, attr: &str) -> bool {
    GLOBAL_ATTRS.contains(&attr) || (attr == "role" && ROLES.iter().any(|(_, tags)| tags.contains(&tag))) || TAG_ATTRS.iter().any(|(t, a)| *t == tag && a.contains(&attr))
}

/// Whether a URL is allowed in `href`: a same-site path (starts with `/`, not `//`), https with a host name, or `#c-…`.
/// Allowed characters are alphanumerics, `-._~:/?#@!$'()*+,;=%`, and `&amp;` as a query separator (no whitespace, no `\`).
/// `#c-…` is `#` and an `id` this check allows ([`id_ok`]), so a link on the page can name every `id` on it: its characters
/// are the `id`'s, not the ones above (2026-12-06, Issue #128; what an `id` may hold: Issue #217).
///
/// Checks the original bytes without allocating a decoded copy, which gives the same result as decoding `&amp;` to `&`
/// first: every `&` must begin `&amp;` (bare `&` and other character references such as `&#47;` are rejected), the
/// spelling `&amp;` contains only characters already in the allowed URL set and introduces no URL delimiters (`/`, `:`,
/// `?`, `#`) that could change the leading form (`/`, `https://`, `#c-`) or the `https://` host boundary, and both the
/// host name check and `id_ok` (for `#c-…`) still reject `&`.
pub fn trusted_href_ok(v: &str) -> bool {
    // `&` may only be written as `&amp;`
    if v.match_indices('&').any(|(i, _)| !v[i..].starts_with("&amp;")) {
        return false;
    }
    // A link to a place on the same page: the id, as it is written there (no character reference: & is not in an id)
    if let Some(frag) = v.strip_prefix('#') {
        return id_ok(frag);
    }
    let chars_ok = !v.is_empty() && v.bytes().all(|c| c.is_ascii_alphanumeric() || b"-._~:/?#@!$'()*+,;=%&".contains(&c));
    if !chars_ok {
        return false;
    }
    if let Some(rest) = v.strip_prefix("https://") {
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        return !host.is_empty() && host.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-') && !host.starts_with('.') && host.contains('.');
    }
    // Starting with / and not // means a same-site path, which cannot be a scheme. : is allowed in a path or query
    // (/articles/2026:01, /search?time=12:00. Fixed 2026-11-18. Before that, : was rejected and pages with such links returned 500)
    v.starts_with('/') && !v.starts_with("//")
}

/// Whether a URL is allowed in `<img src>`: a same-site path, by the rules of [`trusted_href_ok`]. The page's policy
/// loads images from the site alone (`img-src 'self'`), so another site's image would not show.
fn trusted_src_ok(v: &str) -> bool {
    v.starts_with('/') && trusted_href_ok(v)
}

/// Whether `name` can be the `id` of an element and be linked to with `#` and the same characters: not empty, and none
/// of whitespace, control characters, `"` `'` `<` `>` `&` `` ` ``, and the characters that change the direction of text
/// (U+061C, U+200E, U+200F, U+202A to U+202E, U+2066 to U+2069). None of what is left ends an attribute value or starts
/// a character reference, and a browser writes none of it another way in a fragment. `Url::fragment` and the `id` of
/// trusted HTML ([`id_ok`]) both ask here, so a name one takes is not refused by the other for these characters.
pub fn fragment_name_ok(name: &str) -> bool {
    let direction = |c: char| matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    !name.is_empty() && !name.chars().any(|c| c.is_whitespace() || c.is_control() || "\"'<>&`".contains(c) || direction(c))
}

/// An `id`: `c-`, then anything [`fragment_name_ok`] takes, without `%` and without `:~:`. The prefix is reserved for
/// this content whatever follows it: the site's templates and Client Islands use other ids (nothing checks that they
/// do).
///
/// What is refused is listed, not what is allowed (2026-12-08, Issue #217): a heading as people write it gives an id
/// with a variation selector (U+FE0F, after an emoji), a zero width joiner, a combining voiced sound mark (U+3099) or
/// a virama (U+094D), none of which is a letter or a digit, and no list of allowed characters keeps up with them.
/// Until then the rest was letters and digits of any script and `-` `_` `.` `:` (Issue #128), and until 2026-12-06
/// lowercase ASCII letters, digits and `-`.
///
/// `%` and `:~:` are refused because a link in trusted HTML is the id as written (`href="#c-…"`), and a browser reads
/// those two as something else than the id: where no element has the fragment as written it decodes `%41`, and
/// Chromium takes what follows `:~:` as a fragment directive. (`Url::fragment` takes them, and encodes them.)
fn id_ok(v: &str) -> bool {
    v.strip_prefix("c-").is_some_and(|rest| fragment_name_ok(rest) && !v.contains('%') && !v.contains(":~:"))
}

/// One or more `c-…` ids separated by single ASCII spaces (`headers`, `aria-labelledby`, `aria-describedby`).
fn idrefs_ok(v: &str) -> bool {
    !v.is_empty() && v.split(' ').all(id_ok)
}

/// Safe viewport media query for `<source media>`: one or more `(min-width|max-width|min-height|max-height: <1..4 digits><px|em|rem>)`
/// clauses joined by ` and `.
fn media_ok(v: &str) -> bool {
    !v.is_empty()
        && v.split(" and ").all(|part| {
            let Some(inner) = part.strip_prefix('(').and_then(|s| s.strip_suffix(')')) else {
                return false;
            };
            let Some((feature, value)) = inner.split_once(": ") else {
                return false;
            };
            if !matches!(feature, "min-width" | "max-width" | "min-height" | "max-height") {
                return false;
            }
            let Some(num) = value
                .strip_suffix("rem")
                .or_else(|| value.strip_suffix("px"))
                .or_else(|| value.strip_suffix("em"))
            else {
                return false;
            };
            !num.is_empty() && num.len() <= 4 && num.bytes().all(|c| c.is_ascii_digit())
        })
}

fn value_ok(tag: &str, attr: &str, v: &str) -> Result<(), String> {
    match attr {
        "href" => trusted_href_ok(v).then_some(()).ok_or_else(|| format!("a <{tag} href> URL must be a same-site path, https, or #c-… (the only character reference is &amp;; no whitespace): {v}")),
        "src" => trusted_src_ok(v).then_some(()).ok_or_else(|| format!("a <{tag} src> URL must be a same-site path starting with / (the only character reference is &amp;; no whitespace): {v}")),
        "srcset" => trusted_src_ok(v).then_some(()).ok_or_else(|| format!("a <{tag} srcset> URL must be a same-site path starting with / (the only character reference is &amp;; no whitespace): {v}")),
        "media" => media_ok(v).then_some(()).ok_or_else(|| format!("media must be a viewport width/height query such as (max-width: 700px): {v:?}")),
        "loading" => matches!(v, "lazy" | "eager").then_some(()).ok_or_else(|| format!("loading must be lazy or eager: {v:?}")),
        "decoding" => matches!(v, "async" | "sync" | "auto").then_some(()).ok_or_else(|| format!("decoding must be async, sync, or auto: {v:?}")),
        "id" => id_ok(v).then_some(()).ok_or_else(|| format!("id must start with c-, and what follows must not be empty or hold whitespace, a control character, \" ' < > & `, a character that changes the direction of text, % or :~: : {v:?}")),
        "headers" | "aria-labelledby" | "aria-describedby" => idrefs_ok(v).then_some(()).ok_or_else(|| format!("{attr} must be one or more c-… ids separated by single spaces: {v:?}")),
        "aria-hidden" => matches!(v, "true" | "false").then_some(()).ok_or_else(|| format!("aria-hidden must be true or false: {v:?}")),
        "tabindex" => (v == "0").then_some(()).ok_or_else(|| format!("tabindex must be 0: {v:?}")),
        "colspan" | "rowspan" | "start" | "width" | "height" => (!v.is_empty() && v.len() <= 4 && v.bytes().all(|c| c.is_ascii_digit())).then_some(()).ok_or_else(|| format!("{attr} must be digits only")),
        "role" => {
            if ROLES.iter().any(|(role, tags)| *role == v && tags.contains(&tag)) {
                Ok(())
            } else {
                let allowed: Vec<&str> = ROLES.iter().filter(|(_, tags)| tags.contains(&tag)).map(|(role, _)| *role).collect();
                Err(format!("role on <{tag}> must be {}: {v}", allowed.join(" or ")))
            }
        }
        "scope" => matches!(v, "row" | "col" | "rowgroup" | "colgroup").then_some(()).ok_or_else(|| "scope must be row, col, rowgroup, or colgroup".to_string()),
        "class" => v.split(' ').all(|c| !c.is_empty() && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then_some(()).ok_or_else(|| format!("class must be names of alphanumerics, -, and _ separated by single spaces: {v}")),
        _ => text_ok(v, true),
    }
}

/// Characters in text and attribute values. Only listed character references. No control characters (except newline and tab).
fn text_ok(v: &str, in_attr: bool) -> Result<(), String> {
    let mut i = 0;
    while i < v.len() {
        let rest = &v[i..];
        if rest.starts_with('&') {
            let Some(e) = ENTITIES.iter().find(|e| rest.starts_with(*e)) else {
                return Err(format!("the only character references allowed are {}", ENTITIES.join(" ")));
            };
            i += e.len();
            continue;
        }
        let c = rest.chars().next().unwrap();
        if (c.is_control() && !matches!(c, '\n' | '\t')) || (in_attr && c == '<') {
            return Err(format!("character not allowed: {c:?}"));
        }
        i += c.len_utf8();
    }
    Ok(())
}

/// Runs the check without building the element skeleton. Used by callers that only need pass or fail.
pub fn validate_trusted_html(html: &str) -> Result<(), String> {
    check_trusted_html_inner(html, None)
}

/// Runs the check. On success, returns the element skeleton (in document order, "depth:tag[attribute names]"). Used by the
/// differential test against browsers, to compare with the structure the browser builds.
pub fn check_trusted_html(html: &str) -> Result<Vec<String>, String> {
    let mut skeleton = Vec::new();
    check_trusted_html_inner(html, Some(&mut skeleton))?;
    Ok(skeleton)
}

fn check_trusted_html_inner(html: &str, mut skeleton: Option<&mut Vec<String>>) -> Result<(), String> {
    let b = html.as_bytes();
    let mut stack: Vec<&str> = Vec::new();
    // Whether an <a> is open. One flag is enough: a closing tag must match the innermost open tag, and an <a> inside an
    // <a> is refused, so at most one is open at a time. (Until 2026-12-07 every <a> looked through the whole stack, so
    // the cost of a link grew with the depth it was at.)
    let mut in_link = false;
    let mut attrs: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'<' {
            let start = i;
            let end = b[i..].iter().position(|&c| c == b'<').map_or(b.len(), |off| i + off);
            let span = &html[start..end];
            text_ok(span, false)?;
            if let Some(&parent) = stack.last() {
                if CHILDREN.iter().any(|(t, _)| *t == parent) && !span.bytes().all(|c| c.is_ascii_whitespace()) {
                    return Err(format!("text is not allowed directly inside <{parent}>"));
                }
            }
            i = end;
            continue;
        }
        let closing = b.get(i + 1) == Some(&b'/');
        let name_start = i + if closing { 2 } else { 1 };
        let mut j = name_start;
        while j < b.len() && (b[j].is_ascii_lowercase() || (j > name_start && b[j].is_ascii_digit())) {
            j += 1;
        }
        let name = &html[name_start..j];
        if name.is_empty() {
            return Err("write < as &lt; (comments, <!…>, <?…>, and uppercase tags are not allowed either)".into());
        }
        if !allowed_tag(name) {
            return Err(format!("<{name}> is not allowed"));
        }
        if closing {
            if b.get(j) != Some(&b'>') {
                return Err(format!("malformed </{name}> (no attributes or whitespace allowed)"));
            }
            if stack.last().copied() != Some(name) {
                return Err(format!("</{name}> does not match the open tag"));
            }
            stack.pop();
            if name == "a" {
                in_link = false;
            }
            i = j + 1;
            continue;
        }
        // Start tag: attributes
        attrs.clear();
        loop {
            if b.get(j) == Some(&b'>') {
                j += 1;
                break;
            }
            if b.get(j) != Some(&b' ') {
                return Err(format!("malformed <{name}> (one space before each attribute, values in \"…\"; /> is not allowed)"));
            }
            j += 1;
            let a_start = j;
            while j < b.len() && (b[j].is_ascii_lowercase() || b[j] == b'-') {
                j += 1;
            }
            let attr = &html[a_start..j];
            if attr.is_empty() || b.get(j) != Some(&b'=') || b.get(j + 1) != Some(&b'"') {
                return Err(format!("attributes of <{name}> must be written as name=\"value\""));
            }
            if !allowed_attr(name, attr) {
                return Err(format!("the {attr} attribute is not allowed on <{name}>"));
            }
            if attrs.contains(&attr) {
                return Err(format!("<{name}> has the {attr} attribute twice"));
            }
            let v_start = j + 2;
            let Some(len) = html[v_start..].find('"') else {
                return Err(format!("the \" of {attr} on <{name}> is not closed"));
            };
            value_ok(name, attr, &html[v_start..v_start + len])?;
            attrs.push(attr);
            j = v_start + len + 1;
        }
        if let Some((_, required)) = REQUIRED_ATTRS.iter().find(|(t, _)| *t == name) {
            if let Some(missing) = required.iter().find(|r| !attrs.contains(r)) {
                return Err(format!("<{name}> must have the {missing} attribute"));
            }
        }
        // A role that says "a link to a note" is on a link
        if name == "a" && attrs.contains(&"role") && !attrs.contains(&"href") {
            return Err("<a> with role must have the href attribute".into());
        }
        // Nesting rules
        let parent = stack.last().copied();
        if let Some((_, parents)) = PARENT.iter().find(|(t, _)| *t == name) {
            if !parent.is_some_and(|p| parents.contains(&p)) {
                return Err(format!("<{name}> is only allowed inside <{}>", parents.join("> or <")));
            }
        }
        if let Some(p) = parent {
            if let Some((_, kids)) = CHILDREN.iter().find(|(t, _)| *t == p) {
                if !kids.contains(&name) {
                    return Err(format!("<{name}> is not allowed inside <{p}>"));
                }
            } else if (PHRASING.contains(&p) || PHRASING_ONLY.contains(&p)) && !PHRASING.contains(&name) {
                return Err(format!("<{name}> is not allowed inside <{p}> (phrasing tags only)"));
            }
            if name == "a" && in_link {
                return Err("<a> is not allowed inside <a>".into());
            }
        }
        if let Some(skeleton) = skeleton.as_deref_mut() {
            attrs.sort_unstable();
            skeleton.push(format!("{}:{name}[{}]", stack.len(), attrs.join(",")));
        }
        if !VOID.contains(&name) {
            stack.push(name);
            if name == "a" {
                in_link = true;
            }
        }
        i = j;
    }
    if let Some(open) = stack.last() {
        return Err(format!("<{open}> is not closed"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {

    /// A link inside a link is refused at any depth; a link after a closed link is accepted. Whether a link is open is
    /// one flag, so this is the rule the walk through the open elements gave (#150).
    #[test]
    fn a_link_inside_a_link_is_refused_at_any_depth() {
        use super::check_trusted_html;
        let inside = |html: &str| check_trusted_html(html).unwrap_err().contains("<a> is not allowed inside <a>");
        assert!(inside("<p><a href=\"/a\"><a href=\"/b\">x</a></a></p>"));
        assert!(inside("<p><a href=\"/a\"><em><span><b><a href=\"/b\">x</a></b></span></em></a></p>"));
        // A link that closed is over: the next one, beside it or deeper, is a link of its own
        assert!(check_trusted_html("<p><a href=\"/a\">x</a><a href=\"/b\">y</a></p>").is_ok());
        assert!(check_trusted_html("<p><a href=\"/a\"><em>x</em></a><em><span><a href=\"/b\">y</a></span></em></p>").is_ok());
        assert!(check_trusted_html("<p><em><a href=\"/a\">x</a></em></p><p><a href=\"/b\">y</a></p>").is_ok());
        // And an element opened after the link closed does not bring it back
        assert!(inside("<p><a href=\"/a\">x</a><em><a href=\"/b\"><span><a href=\"/c\">z</a></span></a></em></p>"));
        // Many links at a depth of 200: each is checked without looking through the 200 open elements
        let deep = format!("<p>{}{}{}</p>", "<span>".repeat(200), "<a href=\"/a\">x</a>".repeat(2000), "</span>".repeat(200));
        assert_eq!(check_trusted_html(&deep).map(|s| s.len()), Ok(1 + 200 + 2000));
    }

    /// Prints what a link costs at several depths (run by hand: cargo test --release -p hermet-syntax link_cost -- --ignored --nocapture).
    #[test]
    #[ignore]
    fn link_cost_by_depth() {
        for depth in [1usize, 50, 200, 800] {
            let html = |links: usize| format!("<p>{}{}{}</p>", "<span>".repeat(depth), "<a href=\"/a\">x</a>".repeat(links), "</span>".repeat(depth));
            let time = |links: usize, f: fn(&str)| {
                let page = html(links);
                let start = std::time::Instant::now();
                for _ in 0..20 {
                    f(&page);
                }
                start.elapsed().as_nanos() as f64 / 20.0
            };
            let (few_chk, many_chk) = (time(1000, |p| { super::check_trusted_html(p).unwrap(); }), time(21000, |p| { super::check_trusted_html(p).unwrap(); }));
            let (few_val, many_val) = (time(1000, |p| { super::validate_trusted_html(p).unwrap(); }), time(21000, |p| { super::validate_trusted_html(p).unwrap(); }));
            println!(
                "depth {depth}: check={:.0} ns, validate={:.0} ns per added link",
                (many_chk - few_chk) / 20000.0,
                (many_val - few_val) / 20000.0,
            );
        }
    }

    /// Compares `check_trusted_html` and `validate_trusted_html` on an article-sized HTML document
    /// (run by hand: cargo test --release -p hermet-syntax article_validation_cost -- --ignored --nocapture).
    #[test]
    #[ignore]
    fn article_validation_cost() {
        let mut article = String::new();
        for i in 0..40 {
            article.push_str(&format!(
                "<h2 id=\"c-sec-{i}\">第{i}節 解説</h2>\
                <p>第一条　この法律は、<a href=\"https://example.go.jp/law?id={i}&amp;art=2\">第二条</a>の定めにより &amp; <strong>強く</strong>規定する。<sup id=\"c-fnref:{i}\"><a href=\"#c-fn:{i}\" class=\"footnote-ref\" role=\"doc-noteref\">{i}</a></sup></p>\
                <ul>\n  <li>項目一: <code>&#34;value&#34;</code></li>\n  <li>項目二: <a href=\"/articles/2026:01?page={i}&amp;lang=ja\">参照</a></li>\n</ul>\
                <figure><img src=\"/img/fig-{i}.png?v=1&amp;w=640\" alt=\"図{i}\" width=\"640\" height=\"480\"><figcaption>図{i}</figcaption></figure>"
            ));
        }
        article.push_str("<section role=\"doc-endnotes\" aria-label=\"Footnotes\"><hr><ol>");
        for i in 0..40 {
            article.push_str(&format!(
                "<li id=\"c-fn:{i}\"><p>脚注 {i}。&nbsp;<a href=\"#c-fnref:{i}\" class=\"footnote-backref\" role=\"doc-backlink\">↩</a></p></li>"
            ));
        }
        article.push_str("</ol></section>");

        let iters = 500;
        let t_check = std::time::Instant::now();
        for _ in 0..iters {
            std::hint::black_box(super::check_trusted_html(&article).unwrap());
        }
        let check_us = t_check.elapsed().as_nanos() as f64 / iters as f64 / 1000.0;

        let t_val = std::time::Instant::now();
        for _ in 0..iters {
            std::hint::black_box(super::validate_trusted_html(&article).unwrap());
        }
        let val_us = t_val.elapsed().as_nanos() as f64 / iters as f64 / 1000.0;

        println!(
            "article ({} bytes): check_trusted_html={check_us:.1} us, validate_trusted_html={val_us:.1} us ({:.2}x)",
            article.len(),
            check_us / val_us,
        );
    }

    #[test]
    fn href_query_ampersand() {
        // : is allowed in a same-site path. It can become a scheme only when the value does not start with /
        assert!(trusted_href_ok("/articles/2026:01") && trusted_href_ok("/search?time=12:00"));
        assert!(!trusted_href_ok("javascript:alert(1)") && !trusted_href_ok("//evil.example:443/"));
        // The query separator can be written as &amp; (the browser decodes it to &)
        for ok in [
            "https://example.go.jp/law?id=1&amp;art=2",
            "/products?a=1&amp;b=2",
            "/a/b?x=1&amp;y=2#c-z",
            "https://elaws.e-gov.go.jp/document?lawid=1&amp;from=a&amp;to=b",
        ] {
            assert!(trusted_href_ok(ok), "{ok}");
        }
        for bad in [
            // Bare & (a browser may read it as a character reference: &not, &copy, etc.)
            "/products?a=1&b=2",
            "/x?a=1&not=2",
            // Character references other than &amp;
            "/&#47;evil.example",
            "java&#115;cript:alert(1)",
            "/x&#38;y",
            "/x&amp",
            "/x&ampy",
            // A decoded & ends up in the host name or in #c-
            "https://ex&amp;ample.com/",
            "#c-a&amp;b",
            // Decoding does not change the leading form (//, scheme)
            "&amp;//evil.example",
            "javascript&amp;:x",
        ] {
            assert!(!trusted_href_ok(bad), "{bad}");
        }
    }

    use super::*;

    #[test]
    fn accepts_body_html() {
        let ok = [
            "",
            "第一条　この法律は、",
            "<p>第一条　この法律は、<a href=\"/law/minpo/2\">第二条</a>の定めにより &amp; <strong>強く</strong>。</p>",
            "<h2 id=\"c-art-1\">第一章</h2><p class=\"note small\">注</p>",
            "<ul><li>一</li><li><p>二</p></li></ul>",
            "<table><tbody><tr><th scope=\"row\">a</th><td colspan=\"2\">b</td></tr></tbody></table>",
            "<table><thead><tr><th id=\"c-h1\" scope=\"colgroup\" colspan=\"2\">G</th></tr><tr><th id=\"c-h2\" scope=\"col\">A</th><th id=\"c-h3\" scope=\"col\">B</th></tr></thead><tbody><tr><th scope=\"rowgroup\" headers=\"c-h1\">R</th><td headers=\"c-h1 c-h2\">1</td><td headers=\"c-h1 c-h3\">2</td></tr></tbody></table>",
            "<section aria-labelledby=\"c-sec-1 c-sec-2\" aria-describedby=\"c-fn:1\"><h2 id=\"c-sec-1\">Title</h2><p aria-hidden=\"false\">Body <a href=\"#c-fn:1\" aria-label=\"Back\"><span aria-hidden=\"true\">↩</span></a></p></section>",
            "<p>改行<br>あり</p><hr>",
            "<p><ruby>漢<rt>かん</rt></ruby></p>",
            "<a href=\"https://elaws.e-gov.go.jp/document?lawid=129AC0000000089\">e-Gov</a>",
            "<a href=\"#c-art-2\">下へ</a>",
            // An id in another script, and a footnote id with a colon; the link to each (Issue #128)
            "<h2 id=\"c-1721-ストレージが2種類あった理由\">1.7.2.1</h2><p><a href=\"#c-1721-ストレージが2種類あった理由\">上へ</a></p>",
            "<p>本文<sup id=\"c-fnref:1\"><a href=\"#c-fn:1\" class=\"footnote-ref\">1</a></sup></p><section aria-label=\"Footnotes\"><ol><li id=\"c-fn:1\"><p>脚注 <a href=\"#c-fnref:1\">戻る</a></p></li></ol></section>",
            "<p id=\"c-Section_2.1\">a</p>",
            // Headings as people write them (Issue #217): an emoji with its variation selector, an emoji sequence joined
            // with U+200D, a combining voiced sound mark, Devanagari with a virama, a combining accent; the link to each
            "<h2 id=\"c-お問い合わせ-☎\u{fe0f}\">a</h2><p><a href=\"#c-お問い合わせ-☎\u{fe0f}\">上へ</a></p>",
            "<h2 id=\"c-家族-👨\u{200d}👩\u{200d}👧\">a</h2><p><a href=\"#c-家族-👨\u{200d}👩\u{200d}👧\">上へ</a></p>",
            "<h2 id=\"c-か\u{3099}いと\u{3099}\">a</h2><p><a href=\"#c-か\u{3099}いと\u{3099}\">上へ</a></p>",
            "<h2 id=\"c-हिन्दी-शीर्षक\">a</h2><p><a href=\"#c-हिन्दी-शीर्षक\">ऊपर</a></p>",
            "<h2 id=\"c-cafe\u{301}\">a</h2><p><a href=\"#c-cafe\u{301}\">up</a></p>",
            // Punctuation that ends no attribute value and starts no character reference
            "<h2 id=\"c-q+a=b;c\">a</h2>",
            "<h2 id=\"c-1.2(a)/b?c=d\">a</h2><p><a href=\"#c-1.2(a)/b?c=d\">up</a></p>",
            "<section role=\"doc-endnotes\" aria-label=\"Footnotes\"><ol><li id=\"c-fn:2\"><p>注 <a role=\"doc-backlink\" href=\"#c-fnref:2\">戻る</a></p></li></ol></section>",
            // Footnotes as fhl 0.8.0 writes them, with the ids prefixed and the two numeric character references written as characters
            "<p>本文<sup id=\"c-fnref:1\"><a href=\"#c-fn:1\" class=\"footnote-ref\" role=\"doc-noteref\">1</a></sup></p><div class=\"footnotes\" role=\"doc-endnotes\"><hr><ol><li id=\"c-fn:1\"><p>脚注。&nbsp;<a href=\"#c-fnref:1\" class=\"footnote-backref\" role=\"doc-backlink\">\u{21a9}\u{fe0e}</a></p></li></ol></div>",
            "<p><img src=\"/img/fig1.png\" alt=\"図1 構成\" title=\"構成図\" width=\"640\" height=\"480\"></p>",
            "<figure><img src=\"/img/a.png?v=1&amp;w=2\" alt=\"\"><figcaption>図</figcaption></figure>",
            "<a href=\"/x\"><img src=\"/x.png\" alt=\"x\"></a>",
            // &#34; is the same " as &quot; (the form Go's standard escaping uses; code blocks in fhl output)
            "<pre class=\"highlight\"><code class=\"language-toml\"><span class=\"s2\">&#34;tcp-socket&#34;</span></code></pre>",
            "<pre tabindex=\"0\"><code>fn main() {}</code></pre>",
            "<div class=\"md-table\" role=\"region\" aria-label=\"a\" tabindex=\"0\"><table><tbody><tr><td>a</td></tr></tbody></table></div>",
            "<p title=\"a &#34;b&#34;\">x</p>",
        ];
        for h in ok {
            assert!(check_trusted_html(h).is_ok(), "{h}: {:?}", check_trusted_html(h));
            assert_eq!(validate_trusted_html(h), Ok(()), "{h}");
        }
        assert_eq!(check_trusted_html("<p>a<em>b</em></p><hr>").unwrap(), vec!["0:p[]", "1:em[]", "0:hr[]"]);
    }

    #[test]
    fn rejects_everything_else() {
        let bad = [
            "<script>alert(1)</script>",
            "<p onclick=\"x\">a</p>",
            "<p style=\"color:red\">a</p>",
            "<a href=\"javascript:alert(1)\">x</a>",
            "<a href=\"java&#115;cript:alert(1)\">x</a>",
            "<a href=\"JAVASCRIPT:alert(1)\">x</a>",
            "<a href=\"//evil.example/\">x</a>",
            "<a href=\"http://example.com/\">x</a>",
            "<a href=\"https://\">x</a>",
            "<a href=\"/a b\">x</a>",
            "<a href=\"data:text/html,x\">x</a>",
            "<a href='/x'>x</a>",
            "<a href=/x>x</a>",
            // <img>: src and alt are required; src is a same-site path
            "<img src=\"/x\">",
            "<img alt=\"x\">",
            "<img src=\"https://example.com/x.png\" alt=\"x\">",
            "<img src=\"//evil.example/x.png\" alt=\"x\">",
            "<img src=\"img/x.png\" alt=\"x\">",
            "<img src=\"#c-x\" alt=\"x\">",
            "<img src=\"data:image/png;base64,AAAA\" alt=\"x\">",
            "<img src=\"/x.png\" alt=\"x\" width=\"10px\">",
            "<img src=\"/x.png\" alt=\"x\" onerror=\"x\">",
            "<img src=\"/x.png\" alt=\"x\" srcset=\"/y.png 2x\">",
            "<img src=\"/x.png\" alt=\"x\"></img>",
            "<ul><img src=\"/x.png\" alt=\"x\"></ul>",
            // An id needs the prefix and something after it; no whitespace, control character, quote, <, >, &, backtick,
            // character that changes the direction of text, % or :~: in it
            "<p id=\"見出し\">a</p>",
            "<p id=\"fn:1\">a</p>",
            "<p id=\"c-a b\">a</p>",
            "<p id=\"c-a\u{3000}b\">a</p>",
            "<p id=\"c-a&amp;b\">a</p>",
            "<p id=\"c-a'b\">a</p>",
            "<p id=\"c-a>b\">a</p>",
            "<p id=\"c-%E3%81%82\">a</p>",
            "<p id=\"c-\">a</p>",
            "<p id=\"c-a\tb\">a</p>",
            "<p id=\"c-a\u{0}b\">a</p>",
            "<p id=\"c-a\u{85}b\">a</p>",
            "<p id=\"c-a`b\">a</p>",
            "<p id=\"c-a<b\">a</p>",
            "<p id=\"c-a&quot;b\">a</p>",
            "<p id=\"c-a\u{202e}b\">a</p>",
            "<p id=\"c-a\u{200f}b\">a</p>",
            "<p id=\"c-a\u{2066}b\">a</p>",
            "<p id=\"c-a\u{61c}b\">a</p>",
            "<p id=\"c-100%\">a</p>",
            "<p id=\"c-part:~:notes\">a</p>",
            "<a href=\"#c-part:~:notes\">x</a>",
            "<a href=\"#c-100%\">x</a>",
            "<a href=\"#c-a\u{202e}b\">x</a>",
            "<a href=\"#fn:1\">x</a>",
            "<a href=\"#見出し\">x</a>",
            "<a href=\"#c-a b\">x</a>",
            "<a href=\"#\">x</a>",
            // Another script is for #c-… alone: a path and a host name stay ASCII
            "<a href=\"/記事\">x</a>",
            "<a href=\"https://例え.jp/\">x</a>",
            "<p aria-label=\"<x>\">a</p>",
            // aria-hidden: only "true" or "false"
            "<p aria-hidden=\"\">a</p>",
            "<p aria-hidden=\"yes\">a</p>",
            "<p aria-hidden=\"TRUE\">a</p>",
            "<p aria-hidden=\"False\">a</p>",
            "<p aria-hidden=\"true \">a</p>",
            "<p aria-hidden=\"1\">a</p>",
            // tabindex: only "0", and only on <div> and <pre>
            "<div tabindex=\"\">a</div>",
            "<div tabindex=\"-1\">a</div>",
            "<div tabindex=\"1\">a</div>",
            "<div tabindex=\"2\">a</div>",
            "<div tabindex=\"-2\">a</div>",
            "<div tabindex=\"+0\">a</div>",
            "<div tabindex=\"-0\">a</div>",
            "<div tabindex=\"00\">a</div>",
            "<div tabindex=\" 0\">a</div>",
            "<div tabindex=\"0 \">a</div>",
            "<pre tabindex=\"-1\"><code>x</code></pre>",
            "<pre tabindex=\"abc\"><code>x</code></pre>",
            "<p tabindex=\"0\">a</p>",
            "<h2 id=\"c-sec-1\" tabindex=\"0\">Heading</h2>",
            "<section tabindex=\"0\"><p>a</p></section>",
            "<span tabindex=\"0\">a</span>",
            "<a href=\"/x\" tabindex=\"0\">a</a>",
            "<table tabindex=\"0\"><tbody><tr><td>a</td></tr></tbody></table>",
            // scope: only row, col, rowgroup, colgroup, and only on <th>
            "<table><tbody><tr><th scope=\"\">a</th></tr></tbody></table>",
            "<table><tbody><tr><th scope=\"auto\">a</th></tr></tbody></table>",
            "<table><tbody><tr><th scope=\"COL\">a</th></tr></tbody></table>",
            "<table><tbody><tr><th scope=\"row col\">a</th></tr></tbody></table>",
            "<table><tbody><tr><td scope=\"col\">a</td></tr></tbody></table>",
            // headers (only on <td>/<th>), aria-labelledby, aria-describedby: non-empty single-space-separated c-… ids
            "<p headers=\"c-h1\">a</p>",
            "<table><tbody><tr><td headers=\"\">a</td></tr></tbody></table>",
            "<table><tbody><tr><td headers=\"h1\">a</td></tr></tbody></table>",
            "<table><tbody><tr><td headers=\"c-h1 h2\">a</td></tr></tbody></table>",
            "<table><tbody><tr><th headers=\" c-h1\">a</th></tr></tbody></table>",
            "<table><tbody><tr><td headers=\"c-h1 \">a</td></tr></tbody></table>",
            "<table><tbody><tr><td headers=\"c-h1  c-h2\">a</td></tr></tbody></table>",
            "<table><tbody><tr><td headers=\"c-h1\tc-h2\">a</td></tr></tbody></table>",
            "<table><tbody><tr><td headers=\"c-h1\nc-h2\">a</td></tr></tbody></table>",
            "<table><tbody><tr><td headers=\"c-\">a</td></tr></tbody></table>",
            "<table><tbody><tr><td headers=\"c-100%\">a</td></tr></tbody></table>",
            "<table><tbody><tr><td headers=\"c-a:~:b\">a</td></tr></tbody></table>",
            "<table><tbody><tr><td headers=\"c-a&amp;b\">a</td></tr></tbody></table>",
            "<table><tbody><tr><td headers=\"c-a\u{202e}b\">a</td></tr></tbody></table>",
            "<section aria-labelledby=\"\">a</section>",
            "<section aria-labelledby=\"sec-1\">a</section>",
            "<section aria-labelledby=\"c-sec-1  c-sec-2\">a</section>",
            "<section aria-labelledby=\"c-sec-1\tc-sec-2\">a</section>",
            "<section aria-labelledby=\" c-sec-1\">a</section>",
            "<section aria-labelledby=\"c-sec-1 \">a</section>",
            "<section aria-labelledby=\"c-a<b\">a</section>",
            "<section aria-labelledby=\"c-a>b\">a</section>",
            "<section aria-labelledby=\"c-a'b\">a</section>",
            "<section aria-labelledby=\"c-a`b\">a</section>",
            "<section aria-labelledby=\"c-a\u{0}b\">a</section>",
            "<p aria-describedby=\"\">a</p>",
            "<p aria-describedby=\"fn:1\">a</p>",
            "<p aria-describedby=\"c-fn:1 fn:2\">a</p>",
            "<p aria-describedby=\"c-fn:1\u{3000}c-fn:2\">a</p>",
            "<p aria-describedby=\"c-fn:1%20c-fn:2\">a</p>",
            "<p aria-describedby=\"c-a:~:b\">a</p>",
            // role: the three footnote values alone, one value
            "<p role=\"note\">a</p>",
            "<a href=\"/x\" role=\"button\">a</a>",
            "<p role=\"presentation\">a</p>",
            "<a href=\"#c-x\" role=\"doc-noteref doc-backlink\">a</a>",
            "<a href=\"#c-x\" role=\"DOC-NOTEREF\">a</a>",
            "<a href=\"#c-x\" role=\"\">a</a>",
            // Each value on its own tags: the two links on <a> with href, the section of notes on <div> or <section>
            "<p role=\"doc-noteref\">a</p>",
            "<sup role=\"doc-noteref\">1</sup>",
            "<a role=\"doc-noteref\">1</a>",
            "<a role=\"doc-backlink\" id=\"c-x\">1</a>",
            "<a href=\"#c-x\" role=\"doc-endnotes\">a</a>",
            "<div role=\"doc-noteref\">a</div>",
            "<section role=\"doc-backlink\">a</section>",
            "<ol role=\"doc-endnotes\"><li>a</li></ol>",
            "<article role=\"doc-endnotes\">a</article>",
            "<p role=\"region\" aria-label=\"x\">a</p>",
            "<section role=\"region\" aria-label=\"x\"><p>a</p></section>",
            "<svg><script>x</script></svg>",
            "<math></math>",
            "<!-- c -->",
            "<![CDATA[x]]>",
            "<?x?>",
            "<P>a</P>",
            "<p>a",
            "<p>a</div>",
            "</p>",
            "<p><div>a</div></p>",
            "<p><p>a</p></p>",
            "<li>a</li>",
            "<table><tr><td>a</td></tr></table>",
            "<table>x<tbody></tbody></table>",
            "<ul>x<li>a</li></ul>",
            "<a href=\"/a\"><a href=\"/b\">x</a></a>",
            "<p id=\"main\">a</p>",
            "<p id=\"c-\">a</p>",
            "<p name=\"x\">a</p>",
            "<p data-island=\"header\">a</p>",
            "<template>x</template>",
            "<hermet-patch for=\"x\">a</hermet-patch>",
            "a &copy; b",
            "a &#60; b",
            // Other character references that look like &#34;
            "a &#345; b",
            "a &#034; b",
            "a &#x22; b",
            "a &#34 b",
            // &#34; is not allowed in href either (only &amp;)
            "<a href=\"/x?q=&#34;a&#34;\">x</a>",
            "<p title=\"a\" title=\"b\">x</p>",
            "<p  title=\"a\">x</p>",
            "<br/>",
            "<p title=\"<x>\">a</p>",
            "a\u{0}b",
            "<td>a</td>",
            "<p>< b</p>",
        ];
        for h in bad {
            let expected = check_trusted_html(h).map(|_| ());
            assert!(expected.is_err(), "{h}");
            assert_eq!(validate_trusted_html(h), expected, "{h}");
        }
    }

    #[test]
    fn validate_matches_check_on_edge_cases() {
        let cases = [
            // &amp; in href and src (valid and invalid)
            "<a href=\"https://example.go.jp/law?id=1&amp;art=2\">x</a>",
            "<a href=\"/products?a=1&amp;b=2\">x</a>",
            "<img src=\"/img/a.png?v=1&amp;w=2\" alt=\"a\">",
            "<a href=\"https://ex&amp;ample.com/\">x</a>",
            "<a href=\"/products?a=1&b=2\">x</a>",
            "<a href=\"&amp;//evil.example\">x</a>",
            "<a href=\"javascript&amp;:x\">x</a>",
            "<img src=\"/img/a.png?v=1&w=2\" alt=\"a\">",
            "<img src=\"https://example.com/a.png?v=1&amp;w=2\" alt=\"a\">",
            // role valid and failure messages
            "<a href=\"#c-1\" role=\"doc-noteref\">1</a>",
            "<a href=\"#c-1\" role=\"doc-backlink\">1</a>",
            "<section role=\"doc-endnotes\"><p>note</p></section>",
            "<a href=\"#c-1\" role=\"doc-endnotes\">1</a>",
            "<div role=\"doc-noteref\">x</div>",
            "<section role=\"unknown\">x</section>",
            // Text and whitespace inside CHILDREN-restricted tags
            "<ul>\n\t <li>a</li>\r\n</ul>",
            "<ul>\u{3000}<li>a</li></ul>",
            "<ul>text<li>a</li></ul>",
            "<table>\n<tbody>\n<tr>\n<td>a</td>\n</tr>\n</tbody>\n</table>",
            "<table><tbody>text<tr><td>a</td></tr></tbody></table>",
            "<tr>text<td>a</td></tr>",
            // Consecutive start tags: attrs.clear() leaves no stale attributes
            "<a href=\"/a\" role=\"doc-noteref\">1</a><a role=\"doc-noteref\">2</a>",
            "<img src=\"/a.png\" alt=\"a\"><img src=\"/b.png\">",
            "<p title=\"a\" id=\"c-1\">x</p><p title=\"b\">y</p>",
            // Multi-byte UTF-8 text spans without and with trailing tags
            "日本語のテキストのみ",
            "<p>日本語<a href=\"/a\">リンク</a>終わり</p>",
            "<ul>日本語<li>a</li></ul>",
            // Table scope/headers and ARIA attributes (valid and invalid)
            "<table><tbody><tr><th scope=\"colgroup\">a</th><th scope=\"rowgroup\" headers=\"c-h1\">b</th><td headers=\"c-h1 c-h2\">c</td></tr></tbody></table>",
            "<table><tbody><tr><th scope=\"invalid\">a</th></tr></tbody></table>",
            "<table><tbody><tr><td headers=\"c-h1  c-h2\">a</td></tr></tbody></table>",
            "<section aria-labelledby=\"c-sec-1 c-sec-2\" aria-describedby=\"c-fn:1\"><span aria-hidden=\"true\">x</span><span aria-hidden=\"false\">y</span></section>",
            "<p aria-hidden=\"TRUE\">a</p>",
            "<p aria-labelledby=\"sec-1\">a</p>",
            "<p aria-describedby=\"\">a</p>",
            "<div class=\"md-table\" role=\"region\" aria-label=\"a\" tabindex=\"0\"><table><tbody><tr><td>a</td></tr></tbody></table></div>",
            "<section tabindex=\"0\"><p>a</p></section>",
            "<div tabindex=\"-1\">a</div>",
            "<div tabindex=\"1\">a</div>",
            "<div tabindex=\"\">a</div>",
        ];
        for h in cases {
            assert_eq!(validate_trusted_html(h), check_trusted_html(h).map(|_| ()), "{h}");
        }
        // Verify exact role, scope, aria-hidden, and IDREF error messages
        assert_eq!(
            validate_trusted_html("<a href=\"#c-1\" role=\"doc-endnotes\">1</a>").unwrap_err(),
            "role on <a> must be doc-noteref or doc-backlink: doc-endnotes",
        );
        assert_eq!(
            validate_trusted_html("<div role=\"doc-noteref\">x</div>").unwrap_err(),
            "role on <div> must be doc-endnotes or region: doc-noteref",
        );
        assert_eq!(
            validate_trusted_html("<table><tbody><tr><th scope=\"invalid\">a</th></tr></tbody></table>").unwrap_err(),
            "scope must be row, col, rowgroup, or colgroup",
        );
        assert_eq!(
            validate_trusted_html("<p aria-hidden=\"TRUE\">a</p>").unwrap_err(),
            "aria-hidden must be true or false: \"TRUE\"",
        );
        assert_eq!(
            validate_trusted_html("<table><tbody><tr><td headers=\"c-h1  c-h2\">a</td></tr></tbody></table>").unwrap_err(),
            "headers must be one or more c-… ids separated by single spaces: \"c-h1  c-h2\"",
        );
        assert_eq!(
            validate_trusted_html("<p aria-labelledby=\"sec-1\">a</p>").unwrap_err(),
            "aria-labelledby must be one or more c-… ids separated by single spaces: \"sec-1\"",
        );
        assert_eq!(
            validate_trusted_html("<p aria-describedby=\"\">a</p>").unwrap_err(),
            "aria-describedby must be one or more c-… ids separated by single spaces: \"\"",
        );
        assert_eq!(
            validate_trusted_html("<div tabindex=\"1\">a</div>").unwrap_err(),
            "tabindex must be 0: \"1\"",
        );
        assert_eq!(
            validate_trusted_html("<div tabindex=\"-1\">a</div>").unwrap_err(),
            "tabindex must be 0: \"-1\"",
        );
        assert_eq!(
            validate_trusted_html("<div tabindex=\"\">a</div>").unwrap_err(),
            "tabindex must be 0: \"\"",
        );
    }

    #[test]
    fn picture_source_and_img_hints() {
        let ok = [
            "<p><picture><source media=\"(max-width: 700px)\" srcset=\"/figures/en-1-11-small.svg\" width=\"350\" height=\"456\"><img src=\"/figures/en-1-11-wide.svg\" alt=\"Diagram\" width=\"740\" height=\"468\" loading=\"lazy\" decoding=\"async\"></picture></p>",
            "<picture><source media=\"(min-width: 400px) and (max-width: 700px)\" srcset=\"/figures/a.svg\"><img src=\"/figures/b.svg\" alt=\"\" loading=\"eager\" decoding=\"sync\"></picture>",
            "<picture><source srcset=\"/figures/a.svg?v=1&amp;w=2\" media=\"(max-height: 44rem)\"><img src=\"/figures/b.svg\" alt=\"b\" decoding=\"auto\"></picture>",
            "<p><img src=\"/figures/en-1-1.svg\" alt=\"Flow\" loading=\"lazy\" decoding=\"async\"></p>",
            "<figure><picture>\n  <source media=\"(max-width: 45em)\" srcset=\"/figures/s.svg\">\n  <img src=\"/figures/w.svg\" alt=\"fig\">\n</picture><figcaption>Caption</figcaption></figure>",
        ];
        for h in ok {
            assert!(check_trusted_html(h).is_ok(), "{h}: {:?}", check_trusted_html(h));
            assert_eq!(validate_trusted_html(h), Ok(()), "{h}");
        }

        let bad = [
            // <source> outside <picture>, missing srcset, or with closing tag
            "<p><source srcset=\"/a.svg\"></p>",
            "<picture><source media=\"(max-width: 700px)\"><img src=\"/a.svg\" alt=\"a\"></picture>",
            "<picture><source srcset=\"/a.svg\"></source><img src=\"/a.svg\" alt=\"a\"></picture>",
            // Disallowed children or text inside <picture>
            "<picture>text<img src=\"/a.svg\" alt=\"a\"></picture>",
            "<picture><p>a</p><img src=\"/a.svg\" alt=\"a\"></picture>",
            // Invalid srcset
            "<picture><source srcset=\"https://example.com/a.svg\"><img src=\"/a.svg\" alt=\"a\"></picture>",
            "<picture><source srcset=\"//evil.example/a.svg\"><img src=\"/a.svg\" alt=\"a\"></picture>",
            "<picture><source srcset=\"a.svg\"><img src=\"/a.svg\" alt=\"a\"></picture>",
            "<picture><source srcset=\"/a.svg 2x\"><img src=\"/a.svg\" alt=\"a\"></picture>",
            "<picture><source srcset=\"/a.svg?x=1&y=2\"><img src=\"/a.svg\" alt=\"a\"></picture>",
            // Invalid media
            "<picture><source media=\"\" srcset=\"/a.svg\"><img src=\"/a.svg\" alt=\"a\"></picture>",
            "<picture><source media=\"all\" srcset=\"/a.svg\"><img src=\"/a.svg\" alt=\"a\"></picture>",
            "<picture><source media=\"(max-width: 700px\" srcset=\"/a.svg\"><img src=\"/a.svg\" alt=\"a\"></picture>",
            "<picture><source media=\"(max-width: -1px)\" srcset=\"/a.svg\"><img src=\"/a.svg\" alt=\"a\"></picture>",
            "<picture><source media=\"(max-width: 70000px)\" srcset=\"/a.svg\"><img src=\"/a.svg\" alt=\"a\"></picture>",
            "<picture><source media=\"(max-width: px)\" srcset=\"/a.svg\"><img src=\"/a.svg\" alt=\"a\"></picture>",
            "<picture><source media=\"(max-width: 700vw)\" srcset=\"/a.svg\"><img src=\"/a.svg\" alt=\"a\"></picture>",
            "<picture><source media=\"(color: red)\" srcset=\"/a.svg\"><img src=\"/a.svg\" alt=\"a\"></picture>",
            "<picture><source media=\"(max-width: 700px) or (min-width: 100px)\" srcset=\"/a.svg\"><img src=\"/a.svg\" alt=\"a\"></picture>",
            "<picture><source media=\"(max-width: 700px); background: url(x)\" srcset=\"/a.svg\"><img src=\"/a.svg\" alt=\"a\"></picture>",
            // Invalid loading / decoding
            "<img src=\"/a.svg\" alt=\"a\" loading=\"auto\">",
            "<img src=\"/a.svg\" alt=\"a\" loading=\"LAZY\">",
            "<img src=\"/a.svg\" alt=\"a\" loading=\"\">",
            "<img src=\"/a.svg\" alt=\"a\" decoding=\"lazy\">",
            "<img src=\"/a.svg\" alt=\"a\" decoding=\"ASYNC\">",
            "<img src=\"/a.svg\" alt=\"a\" decoding=\"\">",
            // Attributes on wrong tag
            "<p loading=\"lazy\">a</p>",
            "<p decoding=\"async\">a</p>",
            "<picture><source srcset=\"/a.svg\" loading=\"lazy\"><img src=\"/a.svg\" alt=\"a\"></picture>",
        ];
        for h in bad {
            let expected = check_trusted_html(h).map(|_| ());
            assert!(expected.is_err(), "{h}");
            assert_eq!(validate_trusted_html(h), expected, "{h}");
        }
    }
}
