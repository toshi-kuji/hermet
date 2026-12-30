//! The running text of a page that is one HTML file for every language: the page's Rust has the words of each language, and
//! this puts them in HTML. A text can have `code`, `**strong**` and `[a link](/path)` in it. A link's path is written
//! without a language, and goes to the page in the reader's language where there is one.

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
            Block::P(text) => Markup::of(&Paragraph { text: inline(lang, text) }),
            Block::List(items) => list(lang, items),
        }
    }
}

pub fn list(lang: Lang, items: &[&'static str]) -> Markup {
    Markup::of(&List { items: Markup::each(items.iter().map(|text| Item { text: inline(lang, text) })) })
}

/// The line that says where to read more, or nothing for an empty text.
pub fn more(lang: Lang, links: &'static str) -> Markup {
    Markup::each((!links.is_empty()).then(|| More { label: lang.pick("More: ", "詳しくは: "), links: inline(lang, links), end: lang.pick(".", "") }))
}

/// One line of text. A `\\` before a mark writes the character itself. A mark that is not closed, or a link that is not a
/// URL, stops the build.
pub fn inline(lang: Lang, text: &str) -> Markup {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(['`', '[', '*', '\\']) {
        let (before, mark) = rest.split_at(at);
        // \*, \[, \` and \\: the character itself
        if let Some(escaped) = mark.strip_prefix('\\') {
            let (character, after) = escaped.split_at_checked(1).unwrap_or_else(|| panic!("a \\ at the end: {text}"));
            parts.push(Markup::of(&Plain { text: before.to_string() }));
            parts.push(Markup::of(&Plain { text: character.to_string() }));
            rest = after;
            continue;
        }
        let (part, after) = if mark.starts_with('`') {
            // Code with a ` in it is between runs of more of them, with a space inside each, as in Markdown
            let quote = &mark[..mark.len() - mark.trim_start_matches('`').len()];
            let (code, after) = mark[quote.len()..].split_once(quote).unwrap_or_else(|| panic!("a ` that is not closed: {text}"));
            let code = if quote.len() > 1 { code.trim_matches(' ') } else { code };
            (Markup::of(&Code { text: code.to_string() }), after)
        } else if let Some(strong) = mark.strip_prefix("**") {
            let (strong, after) = strong.split_once("**").unwrap_or_else(|| panic!("a ** that is not closed: {text}"));
            (Markup::of(&Strong { text: inline(lang, strong) }), after)
        } else if let Some(link) = mark.strip_prefix('[') {
            let (label, link) = link.split_once("](").unwrap_or_else(|| panic!("a [ that is no link: {text}"));
            let (to, after) = link.split_once(')').unwrap_or_else(|| panic!("a link that is not closed: {text}"));
            (Markup::of(&Link { href: href(lang, to), text: inline(lang, label) }), after)
        } else {
            panic!("a * alone: {text}")
        };
        parts.push(Markup::of(&Plain { text: before.to_string() }));
        parts.push(part);
        rest = after;
    }
    parts.push(Markup::of(&Plain { text: rest.to_string() }));
    Markup::each(parts)
}

pub fn href(lang: Lang, to: &str) -> Url {
    if let Some(id) = to.strip_prefix('#') {
        return Url::fragment(id).unwrap_or_else(|| panic!("not an id: {to}"));
    }
    if !to.starts_with('/') {
        return Url::https(to).unwrap_or_else(|| panic!("not a URL: {to}"));
    }
    let (path, id) = to.split_once('#').map_or((to, None), |(path, id)| (path, Some(id)));
    let page = match path.strip_prefix("/guide/") {
        Some(chapter) => guide::chapter_url(lang, chapter),
        None => lang.link(path),
    };
    match id {
        Some(id) => Url::local(&format!("{}#{id}", page.as_str())).unwrap_or_else(|| panic!("not a URL: {to}")),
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
        assert_eq!(html(Lang::En, "a < b, `x<y>` and **c `d`**"), "a &lt; b, <code>x&lt;y&gt;</code> and <strong>c <code>d</code></strong>");
        assert_eq!(html(Lang::En, "2 \\* 3, `` a`b `` `` c`d` ``"), "2 * 3, <code>a`b</code> <code>c`d`</code>");
        assert_eq!(html(Lang::En, "[`load`](/faq#css)"), r##"<a href="/faq#css"><code>load</code></a>"##);
        // The page in Japanese where there is one, else the English page
        assert_eq!(html(Lang::Ja, "[a](/faq#css)[b](/llms.txt)[c](#css)"), r##"<a href="/ja/faq#css">a</a><a href="/llms.txt">b</a><a href="#css">c</a>"##);
    }
}
