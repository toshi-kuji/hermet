//! Links between the finished pages of static generation that name an `id` the linked page does not have (Issue #258).
//!
//! Only what can be known from the finished files is reported. Not looked at: a link to a page that is not among the
//! files (rendered on request), to another site, to a file that is not HTML, or to an address `_redirects` sends
//! elsewhere, and the links of a page with a `<base href>`. An element that a script adds after the page loads is not in
//! the finished HTML, so a link to it is reported: that is why this is a warning and does not stop the build.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ops::ControlFlow,
};

use crate::{
    anchors::{page_named, percent_decoded},
    prerender::{percent_decode, redirect_sources, resolve, scan_core},
};

/// What the check needs of one finished page ([`page_anchors`]).
#[derive(Debug, Default)]
pub struct PageAnchors {
    /// Each `id`, and each `name` of an `<a>`, which a browser looks for as well
    ids: HashSet<String>,
    links: Vec<Link>,
}

#[derive(Debug)]
struct Link {
    /// As written, with character references decoded
    href: String,
    /// The path it leads to, from the root and percent-decoded (`/b/`). `None`: the page it is on
    path: Option<String>,
    fragment: String,
}

/// A link that names an `id` the linked page does not have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingFragment {
    /// The link as written in `href`
    pub href: String,
    /// The URL of the page it leads to. `None`: the page it is on
    pub target: Option<String>,
    /// The URLs of the pages with this link, in order. Never empty
    pub pages: Vec<String>,
}

/// How many of the other pages with the same link a message names. The rest are counted.
const PAGES_NAMED: usize = 10;

impl MissingFragment {
    /// The problem in words. The first page the link is on is for the caller to name.
    pub fn message(&self) -> String {
        let show = crate::display_text;
        let mut text = match &self.target {
            Some(page) => format!("the link \"{}\" names an id that {} does not have. It opens the page and does not scroll", show(&self.href), show(page)),
            None => format!("the link \"{}\" names an id that this page does not have. It does not scroll", show(&self.href)),
        };
        let others = &self.pages[1..];
        if !others.is_empty() {
            let named: Vec<_> = others.iter().take(PAGES_NAMED).map(|page| show(page)).collect();
            text.push_str(&format!(". The same link is on {}", named.join(", ")));
            if others.len() > PAGES_NAMED {
                text.push_str(&format!(" and {} more", others.len() - PAGES_NAMED));
            }
        }
        text
    }
}

/// The fragment of a link that needs an element to scroll to. `None` for the others: an empty one, `top`, and a text
/// fragment (`:~:text=…`; in `x:~:text=…` it is `x`).
fn needs_element(fragment: &str) -> Option<&str> {
    let name = fragment.split(":~:").next().unwrap_or("");
    let top = percent_decoded(name).is_some_and(|name| name.eq_ignore_ascii_case("top"));
    (!name.is_empty() && !top).then_some(name)
}

/// Reads the finished HTML of the page served at `url`.
pub fn page_anchors(url: &str, html: &str) -> PageAnchors {
    let mut page = PageAnchors::default();
    let mut base = false;
    let _ = scan_core(html, None, |el| {
        let is = |name: &str| el.name.eq_ignore_ascii_case(name);
        page.ids.extend(el.attr("id").map(String::from));
        if is("a") {
            page.ids.extend(el.attr("name").map(String::from));
        }
        base |= is("base") && el.has_attr("href");
        if !(is("a") || is("area")) {
            return ControlFlow::<()>::Continue(());
        }
        let Some(href) = el.attr("href") else { return ControlFlow::Continue(()) };
        // A browser drops the whitespace around a URL, and the tabs and line breaks in it
        let clean: String = href.trim_matches(|c: char| c.is_ascii_whitespace() || c.is_ascii_control()).chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
        let Some((before, fragment)) = clean.split_once('#') else { return ControlFlow::Continue(()) };
        let Some(fragment) = needs_element(fragment) else { return ControlFlow::Continue(()) };
        // "#x" and "?q#x" are links to this page
        let path = if before.is_empty() || before.starts_with('?') {
            None
        } else {
            match resolve(url, before) {
                Some(rel) => Some(format!("/{rel}")),
                None => return ControlFlow::Continue(()),
            }
        };
        page.links.push(Link { fragment: fragment.to_string(), path, href: href.into_owned() });
        ControlFlow::Continue(())
    });
    if base {
        page.links.clear();
    }
    page
}

/// The links of `pages` (each under the URL it is served at) that name an `id` the linked page does not have. The same
/// link on several pages is one entry.
///
/// `is_file` says whether a path from the public directory (`feed.xml`) is a file other than a page, and `redirects` is
/// the text of `_redirects`: Static Assets looks at both before it looks for a page.
pub fn missing_fragments(pages: &BTreeMap<String, PageAnchors>, is_file: &dyn Fn(&str) -> bool, redirects: &str) -> Vec<MissingFragment> {
    // None: a source is a pattern, so which addresses are redirected is not known
    let redirected: Option<HashSet<String>> = redirect_sources(redirects).ok().map(|from| from.iter().map(|path| percent_decode(path).trim_end_matches('/').to_string()).collect());
    let is_redirected = |path: &str| redirected.as_ref().is_none_or(|from| from.contains(path.trim_end_matches('/')));
    let mut found: Vec<MissingFragment> = Vec::new();
    let mut index: HashMap<(&str, Option<String>), usize> = HashMap::new();
    for (url, page) in pages {
        for link in &page.links {
            let (ids, target) = match &link.path {
                None => (&page.ids, None),
                Some(path) => {
                    if is_file(&path[1..]) || is_redirected(path) {
                        continue;
                    }
                    let Some(target) = page_named(path, &|url| pages.contains_key(url)).filter(|target| !is_redirected(target)) else { continue };
                    (&pages[&target].ids, Some(target))
                }
            };
            // As a browser compares it: as written, then percent-decoded
            if ids.contains(&link.fragment) || percent_decoded(&link.fragment).is_some_and(|name| ids.contains(&name)) {
                continue;
            }
            let at = *index.entry((&link.href, target.clone())).or_insert_with(|| {
                found.push(MissingFragment { href: link.href.clone(), target, pages: Vec::new() });
                found.len() - 1
            });
            if found[at].pages.last() != Some(url) {
                found[at].pages.push(url.clone());
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(list: &[(&str, &str)]) -> BTreeMap<String, PageAnchors> {
        list.iter().map(|(url, html)| (url.to_string(), page_anchors(url, html))).collect()
    }

    /// The hrefs of `hrefs`, on a page at `/from/a/` beside the pages of `list`, that are reported
    fn reported_with(hrefs: &[&str], list: &[(&str, &str)], redirects: &str) -> Vec<String> {
        let html: String = hrefs.iter().map(|href| format!("<a href=\"{href}\">l</a>")).collect();
        let html = format!("<h1 id=\"own\">O</h1>{html}");
        let mut all = list.to_vec();
        all.push(("/from/a/", &html));
        missing_fragments(&site(&all), &|rel| rel == "feed.xml", redirects).into_iter().map(|link| link.href).collect()
    }

    fn reported(hrefs: &[&str], list: &[(&str, &str)]) -> Vec<String> {
        reported_with(hrefs, list, "")
    }

    const B: &str = "<h2 id=\"x\">X</h2><h2 id='c-節'>S</h2><a name=old></a><p id=\"a&amp;b\"></p><h2 id=\"a b\"></h2><h2 id=\"50%\"></h2>";

    #[test]
    fn a_link_to_an_id_the_page_does_not_have_is_reported() {
        assert_eq!(reported(&["/b/#x", "/b/#gone", "/b/?v=1#gone", "#own", "#gone", "?q=1#own", "?q=1#gone", "/from/a/#gone"], &[("/b/", B)]), ["/b/#gone", "/b/?v=1#gone", "#gone", "?q=1#gone", "/from/a/#gone"]);
        // Relative links, from the page's URL
        assert_eq!(reported(&["../../b/#x", "../../b/#gone", "../c#gone", "./#own", "./#gone"], &[("/b/", B), ("/from/c", "")]), ["../../b/#gone", "../c#gone", "./#gone"]);
        // The reported link, the page it leads to, and the page it is on
        let found = missing_fragments(&site(&[("/a", "<area href=/b#gone>"), ("/b/", B)]), &|_| false, "");
        assert_eq!(found, [MissingFragment { href: "/b#gone".into(), target: Some("/b/".into()), pages: vec!["/a".into()] }]);
        assert_eq!(found[0].message(), "the link \"/b#gone\" names an id that /b/ does not have. It opens the page and does not scroll");
    }

    #[test]
    fn a_page_is_found_under_the_spellings_static_assets_takes() {
        let gone = ["/b#gone", "/b/#gone", "/b/index.html#gone", "/b/index#gone", "/b.html#gone", "/%62/#gone"];
        assert_eq!(reported(&gone, &[("/b/", B)]), gone);
        assert_eq!(reported(&gone, &[("/b", B)]), gone);
        let there = gone.map(|href| href.replace("gone", "x"));
        assert_eq!(reported(&there.each_ref().map(String::as_str), &[("/b/", B)]), [""; 0]);
        // Two pages: each path is its own
        assert_eq!(reported(&["/b#x", "/b/#x", "/b.html#x", "/b/index.html#x"], &[("/b", ""), ("/b/", B)]), ["/b#x", "/b.html#x"]);
    }

    #[test]
    fn the_fragment_is_compared_as_a_browser_compares_it() {
        let there = ["/b/#c-節", "/b/#c-%E7%AF%80", "/b/#old", "/b/#a&amp;b", "/b/#a%20b", "/b/#a b", "/b/#50%", "/b/#50%25", " /b/#x\n"];
        assert_eq!(reported(&there, &[("/b/", B)]), [""; 0]);
        // Case matters, except in top
        assert_eq!(reported(&["/b/#X", "/b/#%E7%AF%80"], &[("/b/", B)]), ["/b/#X", "/b/#%E7%AF%80"]);
    }

    #[test]
    fn a_fragment_that_needs_no_element_is_not_reported() {
        let list = [("/b/", B)];
        assert_eq!(reported(&["/b/#", "#", "/b/#top", "#TOP", "#t%6Fp", "/b/#:~:text=word", "/b/#x:~:text=word"], &list), [""; 0]);
        assert_eq!(reported(&["/b/#gone:~:text=word"], &list), ["/b/#gone:~:text=word"]);
    }

    #[test]
    fn what_cannot_be_known_is_not_reported() {
        // A page rendered on request, another site, another scheme, a file that is not HTML, a repeated /
        let hrefs = ["/about#x", "https://e.example/b/#gone", "//e.example/b/#gone", "mailto:a@e.example#gone", "/feed.xml#gone", "/b//#gone", "/b/.html#gone"];
        assert_eq!(reported(&hrefs, &[("/b/", B), ("/feed.xml", "")]), [""; 0]);
        // <base href> changes where every link of the page leads
        assert_eq!(missing_fragments(&site(&[("/a/", "<base href=\"/c/\"><a href=\"#gone\">g</a><a href=\"/b/#gone\">g</a>"), ("/b/", B)]), &|_| false, ""), []);
        // Comments and the text of <script> hold no links and no ids
        let quiet = site(&[("/a/", "<!-- <a href=\"#gone\"> --><script>'<a href=\"#gone\">'</script><a href=\"#s\">s</a><script>'<p id=\"s\">'</script>")]);
        assert_eq!(missing_fragments(&quiet, &|_| false, "").into_iter().map(|link| link.href).collect::<Vec<_>>(), ["#s"]);
    }

    #[test]
    fn an_address_that_is_redirected_is_not_looked_at() {
        let list = [("/b/", B), ("/d/", B)];
        let hrefs = ["/b/#gone", "/b#gone", "/d/#gone", "#gone"];
        assert_eq!(reported_with(&hrefs, &list, "# old\n/b/ /c/ 301\n"), ["/d/#gone", "#gone"]);
        assert_eq!(reported_with(&hrefs, &list, "/%62 /c/\n"), ["/d/#gone", "#gone"]);
        // A pattern: which paths it takes is not known
        assert_eq!(reported_with(&hrefs, &list, "/old/* /c/:splat\n"), ["#gone"]);
    }

    #[test]
    fn the_same_link_on_several_pages_is_one_entry() {
        let urls: Vec<String> = (10..25).map(|i| format!("/p{i}")).collect();
        let list: Vec<(&str, &str)> = urls.iter().map(|url| (url.as_str(), "<a href=\"#main\">s</a><a href=\"/b#gone\">1</a><a href=\"/b#gone\">2</a>")).chain([("/b", B)]).collect();
        let found = missing_fragments(&site(&list), &|_| false, "");
        assert_eq!(found.iter().map(|link| (link.href.as_str(), link.target.as_deref(), link.pages.len())).collect::<Vec<_>>(), [("#main", None, 15), ("/b#gone", Some("/b"), 15)]);
        assert_eq!(
            found[0].message(),
            "the link \"#main\" names an id that this page does not have. It does not scroll. The same link is on /p11, /p12, /p13, /p14, /p15, /p16, /p17, /p18, /p19, /p20 and 4 more"
        );
        // A relative link that leads to different pages is one entry for each
        let found = missing_fragments(&site(&[("/a/b", "<a href=\"c#gone\">c</a>"), ("/d/b", "<a href=\"c#gone\">c</a>"), ("/a/c", ""), ("/d/c", "")]), &|_| false, "");
        assert_eq!(found.iter().filter_map(|link| link.target.as_deref()).collect::<Vec<_>>(), ["/a/c", "/d/c"]);
    }
}
