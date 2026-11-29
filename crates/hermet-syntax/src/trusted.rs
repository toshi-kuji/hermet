//! Check for trusted HTML (plan 10.3, D29). An allowlist: only what is listed gets through.
//!
//! The check for inserting already-converted HTML stored in a database (the body of an article or a statute) directly into the Renderer.
//! It does not try to interpret and sanitize. It only accepts a narrow syntax that Hermet and browsers read the same way.
//!
//! - Tags: only those used in body text (the list below). Attributes: only those allowed for each tag
//! - `id` must start with `c-` (so it cannot collide with names the page's JS uses; prevents DOM clobbering)
//! - `href`: same-site path, https with a host name, or `#c-…` only. The only character reference allowed in it is `&amp;` (query separator)
//! - Attributes are quoted with `"`. End tags are required. Only nesting that browsers do not rearrange is allowed
//! - Comments, `<!`, `<?`, unknown tags such as `<svg>`, unquoted attributes, and unknown character references are rejected as unreadable

/// Tags with no content.
const VOID: &[&str] = &["br", "hr"];
/// Phrasing tags (their content must also be phrasing tags only).
const PHRASING: &[&str] = &[
    "a", "abbr", "b", "br", "cite", "code", "del", "em", "i", "ins", "mark", "q", "ruby", "rp", "rt", "s", "small", "span",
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
];
/// Attributes allowed on every tag.
const GLOBAL_ATTRS: &[&str] = &["id", "class", "lang", "title"];
/// Attributes allowed per tag.
const TAG_ATTRS: &[(&str, &[&str])] = &[
    ("a", &["href"]),
    ("td", &["colspan", "rowspan"]),
    ("th", &["colspan", "rowspan", "scope"]),
    ("ol", &["start"]),
    ("time", &["datetime"]),
];
/// Character references allowed in text and attribute values. `&#34;` is the same `"` as `&quot;` (Go's standard escaping writes it this way: fhl, goldmark, Hugo, etc.
/// Added 2026-11-21). `href`, `id`, and `class` follow their own rules instead of this list
const ENTITIES: &[&str] = &["&amp;", "&lt;", "&gt;", "&quot;", "&#34;", "&#39;", "&nbsp;"];

fn allowed_tag(name: &str) -> bool {
    PHRASING.contains(&name) || PHRASING_ONLY.contains(&name) || FLOW.contains(&name) || CHILDREN.iter().any(|(t, _)| *t == name) || name == "hr"
}

fn allowed_attr(tag: &str, attr: &str) -> bool {
    GLOBAL_ATTRS.contains(&attr) || TAG_ATTRS.iter().any(|(t, a)| *t == tag && a.contains(&attr))
}

/// Whether a URL is allowed in `href`: a same-site path (starts with `/`, not `//`), https with a host name, or `#c-…`.
/// Allowed characters are alphanumerics, `-._~:/?#@!$'()*+,;=%`, and `&amp;` as a query separator (no whitespace, no `\`).
///
/// Only `&amp;` is decoded back to `&` before checking (we check the value the browser sees after decoding). Other character references (`&#47;` etc.)
/// and a bare `&` not written as `&amp;` are rejected. Since only `&` is decoded, a `/` or `:` cannot appear from a character reference
/// and change the leading form (`/`, `https://`, `#c-`) or the scheme. A decoded `&` is not allowed in the host name or in `#c-…`.
pub fn trusted_href_ok(v: &str) -> bool {
    // `&` may only be written as `&amp;`
    if v.match_indices('&').any(|(i, _)| !v[i..].starts_with("&amp;")) {
        return false;
    }
    let decoded = v.replace("&amp;", "&");
    let v = decoded.as_str();
    let chars_ok = !v.is_empty() && v.bytes().all(|c| c.is_ascii_alphanumeric() || b"-._~:/?#@!$'()*+,;=%&".contains(&c));
    if !chars_ok {
        return false;
    }
    if let Some(rest) = v.strip_prefix("https://") {
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        return !host.is_empty() && host.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-') && !host.starts_with('.') && host.contains('.');
    }
    if let Some(frag) = v.strip_prefix('#') {
        return id_ok(frag);
    }
    // Starting with / and not // means a same-site path, which cannot be a scheme. : is allowed in a path or query
    // (/articles/2026:01, /search?time=12:00. Fixed 2026-11-18. Before that, : was rejected and pages with such links returned 500)
    v.starts_with('/') && !v.starts_with("//")
}

fn id_ok(v: &str) -> bool {
    v.len() > 2 && v.starts_with("c-") && v.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn value_ok(tag: &str, attr: &str, v: &str) -> Result<(), String> {
    match attr {
        "href" => trusted_href_ok(v).then_some(()).ok_or_else(|| format!("a <{tag} href> URL must be a same-site path, https, or #c-… (the only character reference is &amp;; no whitespace): {v}")),
        "id" => id_ok(v).then_some(()).ok_or_else(|| format!("id must start with c- and contain only lowercase letters, digits, and -: {v}")),
        "colspan" | "rowspan" | "start" => (!v.is_empty() && v.len() <= 4 && v.bytes().all(|c| c.is_ascii_digit())).then_some(()).ok_or_else(|| format!("{attr} must be digits only")),
        "scope" => matches!(v, "row" | "col").then_some(()).ok_or_else(|| "scope must be row or col".to_string()),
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

/// Runs the check. On success, returns the element skeleton (in document order, "depth:tag[attribute names]"). Used by the
/// differential test against browsers, to compare with the structure the browser builds.
pub fn check_trusted_html(html: &str) -> Result<Vec<String>, String> {
    let b = html.as_bytes();
    let mut stack: Vec<String> = Vec::new();
    let mut skeleton = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    // Checks text against the rules of its parent
    let flush_text = |text: &mut String, stack: &[String]| -> Result<(), String> {
        if text.is_empty() {
            return Ok(());
        }
        text_ok(text, false)?;
        if let Some(parent) = stack.last() {
            if CHILDREN.iter().any(|(t, _)| t == parent) && !text.chars().all(|c| c.is_ascii_whitespace()) {
                return Err(format!("text is not allowed directly inside <{parent}>"));
            }
        }
        text.clear();
        Ok(())
    };
    while i < b.len() {
        if b[i] != b'<' {
            let c = html[i..].chars().next().unwrap();
            text.push(c);
            i += c.len_utf8();
            continue;
        }
        flush_text(&mut text, &stack)?;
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
            if stack.last().map(String::as_str) != Some(name) {
                return Err(format!("</{name}> does not match the open tag"));
            }
            stack.pop();
            i = j + 1;
            continue;
        }
        // Start tag: attributes
        let mut attrs: Vec<String> = Vec::new();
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
            if attrs.iter().any(|a| a == attr) {
                return Err(format!("<{name}> has the {attr} attribute twice"));
            }
            let v_start = j + 2;
            let Some(len) = html[v_start..].find('"') else {
                return Err(format!("the \" of {attr} on <{name}> is not closed"));
            };
            value_ok(name, attr, &html[v_start..v_start + len])?;
            attrs.push(attr.to_string());
            j = v_start + len + 1;
        }
        // Nesting rules
        let parent = stack.last().map(String::as_str);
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
            if name == "a" && stack.iter().any(|t| t == "a") {
                return Err("<a> is not allowed inside <a>".into());
            }
        }
        attrs.sort();
        skeleton.push(format!("{}:{name}[{}]", stack.len(), attrs.join(",")));
        if !VOID.contains(&name) {
            stack.push(name.to_string());
        }
        i = j;
    }
    flush_text(&mut text, &stack)?;
    if let Some(open) = stack.last() {
        return Err(format!("<{open}> is not closed"));
    }
    Ok(skeleton)
}

#[cfg(test)]
mod tests {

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
            "<p>改行<br>あり</p><hr>",
            "<p><ruby>漢<rt>かん</rt></ruby></p>",
            "<a href=\"https://elaws.e-gov.go.jp/document?lawid=129AC0000000089\">e-Gov</a>",
            "<a href=\"#c-art-2\">下へ</a>",
            // &#34; is the same " as &quot; (the form Go's standard escaping uses; code blocks in fhl output)
            "<pre class=\"highlight\"><code class=\"language-toml\"><span class=\"s2\">&#34;tcp-socket&#34;</span></code></pre>",
            "<p title=\"a &#34;b&#34;\">x</p>",
        ];
        for h in ok {
            assert!(check_trusted_html(h).is_ok(), "{h}: {:?}", check_trusted_html(h));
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
            "<img src=\"/x\">",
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
            assert!(check_trusted_html(h).is_err(), "{h}");
        }
    }
}
