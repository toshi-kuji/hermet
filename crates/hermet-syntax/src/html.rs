//! Reads start and end tags using the same boundaries as an HTML parser (2026-11-18, written after review feedback).
//!
//! The scan that extracts CSS and JS, the scan that reads `class` attributes, and the `<script>` and comment checks each read
//! start tags on their own, and each read them differently (a `'` inside an unquoted value was taken as an opening quote,
//! `<script-loader>` was read as `<script>`, and so on). They are now in one place, and every scan uses it.
//!
//! Where this follows HTML tokenization:
//! - A tag name runs up to whitespace, `/`, or `>` (the name of `<script-loader>` is `script-loader`)
//! - An attribute name runs up to whitespace, `/`, `>`, or `=` (a leading `=` is part of the name). `'` and `"` in a name are ordinary characters
//! - A value can be quoted only right after `=` (whitespace in between is allowed). `'` and `"` inside an unquoted value are also ordinary characters
//! - The tag runs until `>`. If there is no `>`, it runs to the end of the document

/// An attribute. Positions are byte offsets into the string passed in (the lowercased one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Attr<'a> {
    /// Name (sliced from the lowercased string)
    pub name: &'a str,
    /// Range of the value (inside the quotes). `None` for an attribute with no value
    pub value: Option<(usize, usize)>,
    /// Whether the value was quoted
    pub quoted: bool,
}

/// A start tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StartTag<'a> {
    /// Tag name (lowercase)
    pub name: &'a str,
    pub attrs: Vec<Attr<'a>>,
    /// Whether it ended with `/>`
    pub self_closing: bool,
    /// End of the tag (just after `>`). The string length if there is no `>`
    pub end: usize,
}

impl StartTag<'_> {
    /// Finds an attribute by name.
    pub fn attr(&self, name: &str) -> Option<&Attr<'_>> {
        self.attrs.iter().find(|a| a.name == name)
    }
}

pub(crate) fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')
}

/// Whether a tag name ends here (the next character is whitespace, `/`, or `>`).
pub(crate) fn tag_name_ends(c: Option<&u8>) -> bool {
    matches!(c, Some(c) if is_space(*c) || *c == b'/' || *c == b'>')
}

/// Reads a start tag (`<` followed by a letter) at `at`, if there is one. `lower` is the lowercased string.
pub(crate) fn start_tag(lower: &str, at: usize) -> Option<StartTag<'_>> {
    let b = lower.as_bytes();
    if b.get(at) != Some(&b'<') || !b.get(at + 1).is_some_and(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut j = at + 1;
    while j < b.len() && !is_space(b[j]) && b[j] != b'/' && b[j] != b'>' {
        j += 1;
    }
    let name = &lower[at + 1..j];
    let mut attrs = Vec::new();
    let mut self_closing = false;
    loop {
        while j < b.len() && is_space(b[j]) {
            j += 1;
        }
        match b.get(j) {
            None => {
                return Some(StartTag {
                    name,
                    attrs,
                    self_closing,
                    end: b.len(),
                })
            }
            Some(b'>') => {
                return Some(StartTag {
                    name,
                    attrs,
                    self_closing,
                    end: j + 1,
                })
            }
            Some(b'/') => {
                self_closing = b.get(j + 1) == Some(&b'>');
                j += 1;
                continue;
            }
            _ => {}
        }
        self_closing = false;
        // Attribute name (a leading = is part of the name)
        let name_start = j;
        j += 1;
        while j < b.len() && !is_space(b[j]) && !matches!(b[j], b'/' | b'>' | b'=') {
            j += 1;
        }
        let attr_name = &lower[name_start..j];
        while j < b.len() && is_space(b[j]) {
            j += 1;
        }
        if b.get(j) != Some(&b'=') {
            attrs.push(Attr {
                name: attr_name,
                value: None,
                quoted: false,
            });
            continue;
        }
        j += 1;
        while j < b.len() && is_space(b[j]) {
            j += 1;
        }
        match b.get(j) {
            Some(&q @ (b'"' | b'\'')) => {
                let start = j + 1;
                let end = lower[start..]
                    .find(q as char)
                    .map_or(b.len(), |e| start + e);
                attrs.push(Attr {
                    name: attr_name,
                    value: Some((start, end)),
                    quoted: true,
                });
                j = (end + 1).min(b.len());
            }
            Some(b'>') | None => attrs.push(Attr {
                name: attr_name,
                value: Some((j, j)),
                quoted: false,
            }),
            _ => {
                let start = j;
                while j < b.len() && !is_space(b[j]) && b[j] != b'>' {
                    j += 1;
                }
                attrs.push(Attr {
                    name: attr_name,
                    value: Some((start, j)),
                    quoted: false,
                });
            }
        }
    }
}

/// Whether `at` is an end tag for `name` (`</name` followed by a name boundary).
pub(crate) fn is_end_tag(lower: &str, at: usize, name: &str) -> bool {
    let b = lower.as_bytes();
    b[at..].starts_with(b"</")
        && b[at + 2..].starts_with(name.as_bytes())
        && tag_name_ends(b.get(at + 2 + name.len()))
}

/// Position of the first end tag for `name` at or after `from`.
pub(crate) fn find_end_tag(lower: &str, name: &str, from: usize) -> Option<usize> {
    let pat = format!("</{name}");
    let mut k = from;
    while let Some(e) = lower.get(k..)?.find(&pat) {
        let at = k + e;
        if is_end_tag(lower, at, name) {
            return Some(at);
        }
        k = at + pat.len();
    }
    None
}

/// Finds the first `</{lower_name}` (ASCII case-insensitive) at or after `from` where the name ends (`tag_name_ends`).
pub(crate) fn find_end_tag_ci(b: &[u8], lower_name: &[u8], from: usize) -> Option<usize> {
    let pat_len = 2 + lower_name.len();
    let limit = b.len().checked_sub(pat_len)?;
    let mut i = from;
    while i <= limit {
        let rel = b[i..].iter().position(|&c| c == b'<')?;
        let pos = i + rel;
        if pos > limit {
            return None;
        }
        if b[pos + 1] == b'/'
            && b[pos + 2..pos + pat_len].eq_ignore_ascii_case(lower_name)
            && tag_name_ends(b.get(pos + pat_len))
        {
            return Some(pos);
        }
        i = pos + 1;
    }
    None
}

/// If the end tag at `at` (`</name`) has only HTML whitespace and `>` after the name, the position just after `>`.
/// `None` if there is no `>` (cut off at the end of the file, or runs into the next tag) or if attributes follow the name.
/// Browsers also read `</script x>` as an end tag, so this is not a hole in the defense, but the build stops on it as a typo (2026-11-21, added after review).
pub(crate) fn plain_end_tag_end(lower: &str, at: usize, name: &str) -> Option<usize> {
    let b = lower.as_bytes();
    let mut j = at + 2 + name.len();
    while j < b.len() && is_space(b[j]) {
        j += 1;
    }
    (b.get(j) == Some(&b'>')).then_some(j + 1)
}

/// Message for a malformed end tag.
pub(crate) fn broken_end_tag(name: &str) -> String {
    format!("the end tag </{name}> is not closed correctly (missing >, or attributes after the name). Write </{name}>")
}

/// End of an end tag (just after `>`).
pub(crate) fn end_tag_end(lower: &str, at: usize) -> usize {
    lower[at..].find('>').map_or(lower.len(), |e| at + e + 1)
}

/// Whether a `<template>` start tag is declarative Shadow DOM (`shadowrootmode` is `open` or `closed`).
pub(crate) fn is_dsd(lower: &str, tag: &StartTag<'_>) -> bool {
    tag.name == "template"
        && tag
            .attr("shadowrootmode")
            .and_then(|a| a.value)
            .is_some_and(|(s, e)| matches!(&lower[s..e], "open" | "closed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(src: &str) -> StartTag<'_> {
        start_tag(src, 0).unwrap()
    }

    #[test]
    fn quotes_only_after_equals() {
        // A ' inside an unquoted value is an ordinary character. The tag ends at the first >
        let src = "<img alt=bob's><style>";
        let t = tag(src);
        assert_eq!(t.name, "img");
        assert_eq!(t.end, "<img alt=bob's>".len());
        assert_eq!(
            t.attr("alt")
                .map(|a| &src[a.value.unwrap().0..a.value.unwrap().1]),
            Some("bob's")
        );
        // A " in a name is also an ordinary character
        let src = "<p a\"b=1 c>x";
        let t = tag(src);
        assert_eq!(t.end, "<p a\"b=1 c>".len());
        assert_eq!(
            t.attrs.iter().map(|a| a.name).collect::<Vec<_>>(),
            vec!["a\"b", "c"]
        );
        // A quote after = encloses the value. A > inside it does not end the tag
        let src = "<p title=\"a > b\" class = 'x'>";
        let t = tag(src);
        assert_eq!(t.end, src.len());
        assert!(t.attr("class").unwrap().quoted);
    }

    #[test]
    fn names_and_forms() {
        assert_eq!(tag("<script-loader>").name, "script-loader");
        assert_eq!(tag("<script>").name, "script");
        assert!(tag("<script/>").self_closing);
        assert!(
            !tag("<a href=/x/>").self_closing,
            "a trailing / in an unquoted value is part of the value"
        );
        assert!(start_tag("< p>", 0).is_none() && start_tag("<1>", 0).is_none());
        assert_eq!(
            tag("<p title=\"x").end,
            "<p title=\"x".len(),
            "runs to the end if not closed"
        );
        assert!(
            is_end_tag("</script >", 0, "script") && !is_end_tag("</script-loader>", 0, "script")
        );
        assert_eq!(find_end_tag("a</styles></style>", "style", 0), Some(10));
        assert_eq!(plain_end_tag_end("</script>", 0, "script"), Some(9));
        assert_eq!(plain_end_tag_end("</title \n>x", 0, "title"), Some(10));
        for (bad, name) in [
            ("</script", "script"),
            ("</script ", "script"),
            ("</script\n<p>", "script"),
            ("</style x>", "style"),
            ("</style/>", "style"),
        ] {
            assert_eq!(plain_end_tag_end(bad, 0, name), None, "{bad:?}");
        }
        let dsd = "<template data-x=\"shadowrootmode\" shadowrootmode=open>";
        assert!(is_dsd(dsd, &tag(dsd)));
        let not = "<template data-note=\"shadowrootmode\">";
        assert!(!is_dsd(not, &tag(not)));
    }

    #[test]
    fn find_end_tag_ci_matches_case_insensitively_with_boundaries() {
        // Mixed case with various tag-name terminators
        let s = "alert(1)</SCRIPT>";
        assert_eq!(find_end_tag_ci(s.as_bytes(), b"script", 0), Some(8));

        let s = "body { color: red; }</Style\n><p>";
        assert_eq!(find_end_tag_ci(s.as_bytes(), b"style", 0), Some(20));

        let s = "x</ScRiPt\t>y";
        assert_eq!(find_end_tag_ci(s.as_bytes(), b"script", 0), Some(1));

        let s = "x</STYLE/>y";
        assert_eq!(find_end_tag_ci(s.as_bytes(), b"style", 0), Some(1));

        // Prefix false positives stay raw text until the real end tag
        let s = "'</scripture></script-loader>'</SCRIPT >";
        let pos = find_end_tag_ci(s.as_bytes(), b"script", 0).unwrap();
        assert_eq!(&s[pos..], "</SCRIPT >");

        let s = "content: '</stylesheet>';</Style\r\n>";
        let pos = find_end_tag_ci(s.as_bytes(), b"style", 0).unwrap();
        assert_eq!(&s[pos..], "</Style\r\n>");

        // Non-ASCII UTF-8 bytes before and after: returned offset is a valid UTF-8 boundary
        let s = "/* 見出し ☎️ */</ScRiPt><h2 id=\"節\">節</h2>";
        let pos = find_end_tag_ci(s.as_bytes(), b"script", 0).unwrap();
        assert!(s.is_char_boundary(pos));
        assert_eq!(&s[pos..], "</ScRiPt><h2 id=\"節\">節</h2>");

        // `from` offset skips earlier end tags
        let s = "</script>mid</SCRIPT>";
        assert_eq!(find_end_tag_ci(s.as_bytes(), b"script", 0), Some(0));
        assert_eq!(find_end_tag_ci(s.as_bytes(), b"script", 1), Some(12));
        assert_eq!(find_end_tag_ci(s.as_bytes(), b"script", s.len()), None);
        assert_eq!(find_end_tag_ci(s.as_bytes(), b"script", s.len() + 5), None);

        // Unclosed or truncated end tags at EOF return None
        assert_eq!(find_end_tag_ci(b"no closing tag", b"script", 0), None);
        assert_eq!(find_end_tag_ci(b"x</script", b"script", 0), None);
        assert_eq!(find_end_tag_ci(b"x</SCRIPT", b"script", 0), None);
        assert_eq!(find_end_tag_ci(b"x</style", b"style", 0), None);
    }
}
