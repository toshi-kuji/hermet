//! The running text of a page that is one HTML file for every language: the page's Rust has the words of each language, and
//! this puts them in HTML. A text can have `code`, `**strong**`, `[a link](/path)` and `{en:a phrase in another language}` in
//! it. A link's path is written without a language, and goes to the page in the reader's language where there is one.

use hermet::{Markup, Url};

use crate::manifest::Lang;
use crate::pages::guide;

/// A paragraph or a list.
pub enum Block {
    P(&'static str),
    List(&'static [&'static str]),
}

impl Block {
    pub fn markup(&self, lang: Lang) -> Markup {
        match self {
            Block::P(text) => Markup::of(&Paragraph {
                text: inline(lang, text),
            }),
            Block::List(items) => list(lang, items),
        }
    }
}

pub fn list(lang: Lang, items: &[&'static str]) -> Markup {
    Markup::of(&List {
        items: Markup::each(items.iter().map(|text| Item {
            text: inline(lang, text),
        })),
    })
}

/// The line that says where to read more, or nothing for an empty text.
pub fn more(lang: Lang, links: &'static str) -> Markup {
    Markup::each((!links.is_empty()).then(|| More {
        label: lang.pick("More: ", "詳しくは: "),
        links: inline(lang, links),
        end: lang.pick(".", ""),
    }))
}

/// One line of text. A `\\` before a mark writes the character itself. A mark that is not closed, an unknown language tag, or
/// a link that is not a URL, stops the build.
pub fn inline(lang: Lang, text: &str) -> Markup {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(['`', '[', '*', '\\', '{']) {
        let (before, mark) = rest.split_at(at);
        // \*, \[, \`, \{, \} and \\: the character itself
        if let Some(escaped) = mark.strip_prefix('\\') {
            let (character, after) = escaped
                .split_at_checked(1)
                .unwrap_or_else(|| panic!("a \\ at the end: {text}"));
            parts.push(Markup::of(&Plain {
                text: before.to_string(),
            }));
            parts.push(Markup::of(&Plain {
                text: character.to_string(),
            }));
            rest = after;
            continue;
        }
        let (part, after) = if mark.starts_with('`') {
            // Code with a ` in it is between runs of more of them, with a space inside each, as in Markdown
            let quote = &mark[..mark.len() - mark.trim_start_matches('`').len()];
            let (code, after) = mark[quote.len()..]
                .split_once(quote)
                .unwrap_or_else(|| panic!("a ` that is not closed: {text}"));
            let code = if quote.len() > 1 {
                code.trim_matches(' ')
            } else {
                code
            };
            (
                Markup::of(&Code {
                    text: code.to_string(),
                }),
                after,
            )
        } else if let Some(strong) = mark.strip_prefix("**") {
            let (strong, after) = strong
                .split_once("**")
                .unwrap_or_else(|| panic!("a ** that is not closed: {text}"));
            (
                Markup::of(&Strong {
                    text: inline(lang, strong),
                }),
                after,
            )
        } else if let Some(link) = mark.strip_prefix('[') {
            let (label, link) = link
                .split_once("](")
                .unwrap_or_else(|| panic!("a [ that is no link: {text}"));
            let (to, after) = link
                .split_once(')')
                .unwrap_or_else(|| panic!("a link that is not closed: {text}"));
            (
                Markup::of(&Link {
                    href: href(lang, to),
                    text: inline(lang, label),
                }),
                after,
            )
        } else if let Some(tagged) = mark.strip_prefix('{') {
            let end =
                closing_brace(tagged).unwrap_or_else(|| panic!("a {{ that is not closed: {text}"));
            let (inner, after) = (&tagged[..end], &tagged[end + 1..]);
            let (tag, content) = inner
                .split_once(':')
                .unwrap_or_else(|| panic!("a language mark without a tag: {text}"));
            let tag =
                language_tag(tag).unwrap_or_else(|| panic!("unknown language tag `{tag}`: {text}"));
            assert!(!content.is_empty(), "empty language mark: {text}");
            let part = match single_link(content) {
                Some((label, to)) => Markup::of(&LinkLang {
                    href: href(lang, to),
                    lang: tag,
                    text: inline(lang, label),
                }),
                None => Markup::of(&SpanLang {
                    lang: tag,
                    text: inline(lang, content),
                }),
            };
            (part, after)
        } else {
            panic!("a * alone: {text}")
        };
        parts.push(Markup::of(&Plain {
            text: before.to_string(),
        }));
        parts.push(part);
        rest = after;
    }
    parts.push(Markup::of(&Plain {
        text: rest.to_string(),
    }));
    Markup::each(parts)
}

/// Plain text of a line with inline marks, keeping code spans and language spans as text and rejecting markup
/// elements that `llms::headings` does not allow (`<strong>`, `<a>`).
#[cfg(not(target_arch = "wasm32"))]
pub fn plain(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    plain_into(text, &mut out)?;
    Ok(out)
}

#[cfg(not(target_arch = "wasm32"))]
fn plain_into(text: &str, out: &mut String) -> Result<(), String> {
    let mut rest = text;
    while let Some(at) = rest.find(['`', '[', '*', '\\', '{']) {
        let (before, mark) = rest.split_at(at);
        out.push_str(before);
        if let Some(escaped) = mark.strip_prefix('\\') {
            let (character, after) = escaped
                .split_at_checked(1)
                .unwrap_or_else(|| panic!("a \\ at the end: {text}"));
            out.push_str(character);
            rest = after;
            continue;
        }
        if mark.starts_with('`') {
            let quote = &mark[..mark.len() - mark.trim_start_matches('`').len()];
            let (code, after) = mark[quote.len()..]
                .split_once(quote)
                .unwrap_or_else(|| panic!("a ` that is not closed: {text}"));
            let code = if quote.len() > 1 {
                code.trim_matches(' ')
            } else {
                code
            };
            out.push_str(code);
            rest = after;
        } else if let Some(strong) = mark.strip_prefix("**") {
            let _ = strong
                .split_once("**")
                .unwrap_or_else(|| panic!("a ** that is not closed: {text}"));
            return Err("<strong> inside code".to_string());
        } else if let Some(link) = mark.strip_prefix('[') {
            let (_, link) = link
                .split_once("](")
                .unwrap_or_else(|| panic!("a [ that is no link: {text}"));
            let _ = link
                .split_once(')')
                .unwrap_or_else(|| panic!("a link that is not closed: {text}"));
            return Err("<a> inside code".to_string());
        } else if let Some(tagged) = mark.strip_prefix('{') {
            let end =
                closing_brace(tagged).unwrap_or_else(|| panic!("a {{ that is not closed: {text}"));
            let (inner, after) = (&tagged[..end], &tagged[end + 1..]);
            let (tag, content) = inner
                .split_once(':')
                .unwrap_or_else(|| panic!("a language mark without a tag: {text}"));
            let _ =
                language_tag(tag).unwrap_or_else(|| panic!("unknown language tag `{tag}`: {text}"));
            assert!(!content.is_empty(), "empty language mark: {text}");
            if single_link(content).is_some() {
                return Err("<a> inside code".to_string());
            }
            plain_into(content, out)?;
            rest = after;
        } else {
            panic!("a * alone: {text}");
        }
    }
    out.push_str(rest);
    Ok(())
}

/// The byte index of the `}` that closes a `{...}` mark, skipping escaped characters, code spans and nested `{...}`.
fn closing_brace(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut depth = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'`' => {
                let start = i;
                while i < bytes.len() && bytes[i] == b'`' {
                    i += 1;
                }
                let quote = &text[start..i];
                let end = text[i..].find(quote)?;
                i += end + quote.len();
            }
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                if depth == 0 {
                    return Some(i);
                }
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

/// Supported inline language tags.
fn language_tag(tag: &str) -> Option<&'static str> {
    match tag {
        "en" => Some("en"),
        "ja" => Some("ja"),
        _ => None,
    }
}

/// If `text` is a single `[label](to)` link with nothing else around it, returns `(label, to)`.
fn single_link(text: &str) -> Option<(&str, &str)> {
    let link = text.strip_prefix('[')?;
    let (label, rest) = link.split_once("](")?;
    let (to, after) = rest.split_once(')')?;
    after.is_empty().then_some((label, to))
}

pub fn href(lang: Lang, to: &str) -> Url {
    if let Some(id) = to.strip_prefix('#') {
        return Url::fragment(id).unwrap_or_else(|| panic!("not an id: {to}"));
    }
    if !to.starts_with('/') {
        return Url::https(to).unwrap_or_else(|| panic!("not a URL: {to}"));
    }
    let (path, id) = to
        .split_once('#')
        .map_or((to, None), |(path, id)| (path, Some(id)));
    let page = match path.strip_prefix("/guide/") {
        Some(chapter) => guide::chapter_url(lang, chapter),
        None => lang.link(path),
    };
    match id {
        Some(id) => Url::local(&format!("{}#{id}", page.as_str()))
            .unwrap_or_else(|| panic!("not a URL: {to}")),
        None => page,
    }
}

struct Plain {
    text: String,
}
hermet::template!(Plain, "components/text/plain.html");

struct Code {
    text: String,
}
hermet::template!(Code, "components/text/code.html");

struct Strong {
    text: Markup,
}
hermet::template!(Strong, "components/text/strong.html");

struct Link {
    href: Url,
    text: Markup,
}
hermet::template!(Link, "components/text/link.html");

struct LinkLang {
    href: Url,
    lang: &'static str,
    text: Markup,
}
hermet::template!(LinkLang, "components/text/link_lang.html");

struct SpanLang {
    lang: &'static str,
    text: Markup,
}
hermet::template!(SpanLang, "components/text/lang.html");

struct Paragraph {
    text: Markup,
}
hermet::template!(Paragraph, "components/text/paragraph.html");

struct List {
    items: Markup,
}
hermet::template!(List, "components/text/list.html");

struct Item {
    text: Markup,
}
hermet::template!(Item, "components/text/item.html");

struct More {
    label: &'static str,
    links: Markup,
    end: &'static str,
}
hermet::template!(More, "components/text/more.html");

#[cfg(test)]
mod tests {
    use super::*;
    use hermet::Template;

    #[test]
    fn marks_and_links() {
        let html = |lang, text: &'static str| inline(lang, text).to_html();
        assert_eq!(
            html(Lang::En, "a < b, `x<y>` and **c `d`**"),
            "a &lt; b, <code>x&lt;y&gt;</code> and <strong>c <code>d</code></strong>"
        );
        assert_eq!(
            html(Lang::En, "2 \\* 3, `` a`b `` `` c`d` ``"),
            "2 * 3, <code>a`b</code> <code>c`d`</code>"
        );
        assert_eq!(
            html(Lang::En, "[`load`](/faq#css)"),
            r##"<a href="/faq#css"><code>load</code></a>"##
        );
        // The page in Japanese where there is one, else the English page
        assert_eq!(
            html(Lang::Ja, "[a](/faq#css)[b](/llms.txt)[c](#css)"),
            r##"<a href="/ja/faq#css">a</a><a href="/llms.txt">b</a><a href="#css">c</a>"##
        );
    }

    #[test]
    fn inline_language_marks_and_links() {
        let html = |lang, text: &'static str| inline(lang, text).to_html();
        assert_eq!(
            html(Lang::Ja, "「{en:Could not load.}」"),
            r#"「<span lang="en">Could not load.</span>」"#
        );
        assert_eq!(
            html(Lang::En, "{ja:こんにちは}"),
            r#"<span lang="ja">こんにちは</span>"#
        );
        // Nesting with strong, code, and escaped characters
        assert_eq!(
            html(Lang::Ja, "**{en:Hermit crab}**"),
            r#"<strong><span lang="en">Hermit crab</span></strong>"#
        );
        assert_eq!(
            html(Lang::Ja, "{en:`Lang::Fr` not covered}"),
            r#"<span lang="en"><code>Lang::Fr</code> not covered</span>"#
        );
        assert_eq!(
            html(Lang::Ja, "{en:for `a { b }` and \\[::1]}"),
            r#"<span lang="en">for <code>a { b }</code> and [::1]</span>"#
        );
        assert_eq!(html(Lang::Ja, r#"POST \{"qty":2}"#), r#"POST {"qty":2}"#);
        // Language-tagged link emits lang and hreflang on the anchor
        assert_eq!(
            html(Lang::Ja, "READMEの{en:[Trusted HTML](https://github.com/toshi-kuji/hermet#trusted-html)}（英語）"),
            r##"READMEの<a href="https://github.com/toshi-kuji/hermet#trusted-html" lang="en" hreflang="en">Trusted HTML</a>（英語）"##,
        );
    }

    #[test]
    #[should_panic(expected = "not closed")]
    fn unclosed_language_mark_panics() {
        let _ = inline(Lang::Ja, "{en:Could not load.");
    }

    #[test]
    #[should_panic(expected = "without a tag")]
    fn missing_language_tag_panics() {
        let _ = inline(Lang::Ja, "{Could not load.}");
    }

    #[test]
    #[should_panic(expected = "unknown language tag")]
    fn unknown_language_tag_panics() {
        let _ = inline(Lang::Ja, "{fr:Bonjour}");
    }

    #[test]
    #[should_panic(expected = "empty language mark")]
    fn empty_language_mark_panics() {
        let _ = inline(Lang::Ja, "{en:}");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn plain_extracts_heading_text_and_rejects_unsupported_tags() {
        assert_eq!(
            plain(r#"2 \* 3, `x<y>`, `` a`b `` and {en:for `a { b }` and \[::1]}"#).unwrap(),
            "2 * 3, x<y>, a`b and for a { b } and [::1]"
        );
        assert_eq!(plain("**bold**").unwrap_err(), "<strong> inside code");
        assert_eq!(plain("[link](/faq)").unwrap_err(), "<a> inside code");
        assert_eq!(plain("{en:[link](/faq)}").unwrap_err(), "<a> inside code");
        assert_eq!(
            plain("{en:see **bold**}").unwrap_err(),
            "<strong> inside code"
        );
    }
}
