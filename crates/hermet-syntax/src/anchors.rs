//! The `id`s of content a site converts at build time (Markdown to HTML, for example), and the links to them, fitted to
//! the rule of trusted HTML: an `id` there starts with `c-` ([`crate::check_trusted_html`]). A converter writes
//! `<h2 id="setup">` and `<a href="#setup">`; these functions make them `id="c-setup"` and `href="#c-setup"`, on one
//! page and from one page to another. They change nothing else and check nothing: the result goes to the trusted HTML
//! check, which refuses what it does not take.
//!
//! The HTML read here is a converter's, not yet trusted HTML, so it is read loosely: any attribute, quoted with `"` or
//! `'` or not quoted, comments, and `<script>` and `<style>` (whose text is skipped).

use std::collections::{BTreeMap, BTreeSet};

/// One attribute value in a start tag: where it is in the HTML.
struct Value<'a> {
    attr: &'a str,
    start: usize,
    end: usize,
}

/// The `id` and `href` values of the start tags of `html`, in the order they are written.
fn values(html: &str) -> Vec<Value<'_>> {
    let b = html.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while let Some(open) = html[i..].find('<').map(|at| i + at) {
        i = open + 1;
        if html[i..].starts_with("!--") {
            match html[i..].find("-->") {
                Some(end) => i += end + 3,
                None => break,
            }
            continue;
        }
        if !b.get(i).is_some_and(u8::is_ascii_alphabetic) {
            continue;
        }
        let name_start = i;
        while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'-') {
            i += 1;
        }
        let tag = &html[name_start..i];
        // Attributes, up to the > that ends the tag
        loop {
            while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
                i += 1;
            }
            if i >= b.len() {
                return found;
            }
            if b[i] == b'>' {
                i += 1;
                break;
            }
            let attr_start = i;
            while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'>' | b'/')
            {
                i += 1;
            }
            let attr = &html[attr_start..i];
            if attr.is_empty() {
                // A stray = : step over it
                i += 1;
                continue;
            }
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if b.get(i) != Some(&b'=') {
                continue;
            }
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            let (start, end) = match b.get(i) {
                Some(&quote) if quote == b'"' || quote == b'\'' => {
                    let start = i + 1;
                    let Some(len) = html[start..].find(quote as char) else {
                        return found;
                    };
                    i = start + len + 1;
                    (start, start + len)
                }
                _ => {
                    let start = i;
                    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                        i += 1;
                    }
                    (start, i)
                }
            };
            if attr.eq_ignore_ascii_case("id")
                || (attr.eq_ignore_ascii_case("href") && tag.eq_ignore_ascii_case("a"))
            {
                found.push(Value { attr, start, end });
            }
        }
        // The text of <script> and <style> is not HTML: it ends at the element's own end tag (</scripture> is text)
        for raw in ["script", "style"] {
            if tag.eq_ignore_ascii_case(raw) {
                match crate::html::find_end_tag_ci(b, raw.as_bytes(), i) {
                    Some(end) => i = end,
                    None => return found,
                }
                break;
            }
        }
    }
    found
}

/// The `id` as trusted HTML takes it: with the `c-` prefix. An `id` that has it already is the same `id`.
fn content_id(id: &str) -> String {
    if id.starts_with("c-") {
        id.to_string()
    } else {
        format!("c-{id}")
    }
}

/// `%E7%AF%80` as the characters it stands for. `None` when what the bytes give is not text (UTF-8).
fn percent_decoded(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && b[i + 1].is_ascii_hexdigit()
            && b[i + 2].is_ascii_hexdigit()
        {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).expect("two hex digits"));
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// An `id` as the fragment of a link to another page: every byte that is not an ASCII letter, a digit or one of
/// `-._~:@!$()*+,;=/?` is percent-encoded. A link with a path is written in ASCII in trusted HTML
/// ([`crate::trusted_href_ok`]), and a browser decodes the fragment to find the element.
fn fragment_encoded(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~:@!$()*+,;=/?".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The pages a path names when no page is at the path itself, in the order Static Assets looks for them under the
/// default `html_handling` (`auto-trailing-slash`, the one static generation takes): a page at `/b/` is the file
/// `b/index.html`, a page at `/b` is the file `b.html`, and Static Assets answers the other spellings of the address
/// with a 307 to the page (`crates/hermet-cli/tests/front/expected.txt` has the answers of Wrangler's asset worker).
/// The path is read as written: not percent-decoded, and one with a repeated `/` names no page here. A last segment
/// that is `.html` alone (`/b/.html`, `/.html`) is not another spelling of the folder's page.
fn other_spellings(path: &str) -> Vec<String> {
    let mut pages = Vec::new();
    if path.contains("//") {
        return pages;
    }
    if let Some(page) = path.strip_suffix('/') {
        // /b/ for a page at /b
        pages.push(page.to_string());
    } else {
        if let Some(folder) = path
            .strip_suffix("index.html")
            .or_else(|| path.strip_suffix("index"))
            .filter(|folder| folder.ends_with('/'))
        {
            // /b/index.html and /b/index for a page at /b/, or else at /b
            pages.extend([folder.to_string(), folder[..folder.len() - 1].to_string()]);
        } else if let Some(page) = path
            .strip_suffix(".html")
            .filter(|page| !page.ends_with('/'))
        {
            // /b.html for a page at /b, or else at /b/. Not /b/.html, whose last segment is `.html` alone: that is the
            // file b/.html, which Static Assets does not send to /b/
            pages.extend([page.to_string(), format!("{page}/")]);
        }
        // /b for a page at /b/
        pages.push(format!("{path}/"));
    }
    pages.retain(|page| !page.is_empty());
    pages
}

/// The page a path names, as Static Assets finds it: the one at the path itself, or else the one it sends the path to
/// ([`other_spellings`]). `known` says whether there is a page at a path. The rewriting of links below and the check of
/// the finished pages ([`crate::fragments`]) both read a path here, so they cannot disagree.
pub(crate) fn page_named(path: &str, known: &dyn Fn(&str) -> bool) -> Option<String> {
    if known(path) {
        return Some(path.to_string());
    }
    other_spellings(path).into_iter().find(|page| known(page))
}

/// The `id`s of a page's content, as the converter wrote them (the values of `id="…"`, without the `c-` prefix
/// [`rewrite_content_anchors`] adds). Call it for every page first: a link from one page to a heading of another is
/// rewritten only when that page has the `id`.
pub fn collect_content_ids(html: &str) -> BTreeSet<String> {
    values(html)
        .into_iter()
        .filter(|v| v.attr.eq_ignore_ascii_case("id"))
        .map(|v| html[v.start..v.end].to_string())
        .collect()
}

/// `html` with the `c-` prefix on every `id`, and on every link to one of those `id`s. Everything else is as it was.
///
/// - **An `id`** gets `c-` before it. One that starts with `c-` already is left, so the function can run on its own
///   result. Two `id`s of the page that become the same one (`x` and `c-x`) are an error, which names the page and
///   the `id`.
/// - **A link to this page** (`href="#x"`): when the page has the `id` (`x`, also written percent-encoded in the
///   link), the link becomes `#` and the `id` as it is written on the element (`#c-x`, not percent-encoded: that is
///   the form trusted HTML takes for such a link).
/// - **A link to another page** (`href="/page/#x"`, a path that starts with `/`): when `ids_by_page` has the page
///   and the page has the `id`, the fragment becomes the `id` with its prefix, percent-encoded where it is not ASCII
///   (a link with a path is ASCII in trusted HTML). The path and a query before the `#` stay as written, and the
///   query is not part of the page's name.
/// - **Which page a path names**: the page whose key in `ids_by_page` is the path, character for character. When
///   there is none, the page Static Assets sends that address to (with a 307, under the default `html_handling`):
///   for a page at `/page/`, the paths `/page`, `/page/index.html`, `/page/index` and `/page.html`; for a page at
///   `/page`, the paths `/page/`, `/page.html`, `/page/index.html` and `/page/index`. Where two pages could be
///   meant, the order is Static Assets' own (`/page.html` is the page at `/page` before the one at `/page/`;
///   `/page/index.html` the other way round). The path is compared as written: not percent-decoded, and one
///   with a repeated `/` (`/page//`) is not looked for under another spelling.
/// - **A page whose ids are not rewritten, at another spelling of a page that is in `ids_by_page`** (the site has
///   `/page` from a template and `/page/` from converted content): put it in `ids_by_page` too, with an empty set.
///   The path then names that page, and a link to it (`/page#x`) stays as written. Without the entry the path would
///   be read as `/page/`, and a link that worked would get the prefix.
/// - Any other link stays as written: a fragment the page does not have, a page that is not in `ids_by_page`,
///   another site, a relative path (resolve those to `/…` first).
///
/// `page_path` is this page's key in `ids_by_page`, the form its links to other pages are written in (`/guide/a/`).
/// `ids_by_page` holds what [`collect_content_ids`] returned for each page. The links of this page to itself, written
/// without a path (`#x`) or with this page's (`/guide/a/#x`, or another spelling of it as above), are read against
/// `html` itself, so a site of one page can pass an empty map.
pub fn rewrite_content_anchors(
    html: &str,
    page_path: &str,
    ids_by_page: &BTreeMap<String, BTreeSet<String>>,
) -> Result<String, String> {
    let found = values(html);
    let mut own: BTreeMap<String, &str> = BTreeMap::new();
    for v in found.iter().filter(|v| v.attr.eq_ignore_ascii_case("id")) {
        let written = &html[v.start..v.end];
        if let Some(other) = own
            .insert(content_id(written), written)
            .filter(|other| *other != written)
        {
            return Err(format!(
                "{page_path}: the ids \"{other}\" and \"{written}\" are both \"{}\" once the c- prefix is added (an id in trusted HTML starts with c-). Rename one of them",
                content_id(written)
            ));
        }
    }
    let own_ids: BTreeSet<&str> = own.values().copied().collect();
    // The id a fragment names on a page that has `ids`, with its prefix: only one that is an id as trusted HTML
    // takes it is written into a link (the check refuses the others where they are, on the element)
    let target = |has: &dyn Fn(&str) -> bool, fragment: &str| -> Option<String> {
        let name = percent_decoded(fragment)
            .filter(|name| has(name))
            .or_else(|| has(fragment).then(|| fragment.to_string()))?;
        let id = content_id(&name);
        id.strip_prefix("c-")
            .is_some_and(|rest| {
                crate::fragment_name_ok(rest) && !id.contains('%') && !id.contains(":~:")
            })
            .then_some(id)
    };

    let mut out = String::with_capacity(html.len() + 2 * found.len());
    let mut at = 0;
    for v in &found {
        let written = &html[v.start..v.end];
        let fixed = if v.attr.eq_ignore_ascii_case("id") {
            (!written.starts_with("c-")).then(|| content_id(written))
        } else if let Some(fragment) = written.strip_prefix('#') {
            target(&|name| own_ids.contains(name), fragment).map(|id| format!("#{id}"))
        } else if written.starts_with('/') && !written.starts_with("//") {
            written.find('#').and_then(|hash| {
                let path = written[..hash].split('?').next().unwrap_or("");
                // The page the path names: the one at the path itself, or else the one Static Assets sends it to
                let known = |page: &str| page == page_path || ids_by_page.contains_key(page);
                let page = page_named(path, &known)?;
                // This page under its own path: its ids are the ones of `html`, as for a link without a path
                let id = if page == page_path {
                    target(&|name| own_ids.contains(name), &written[hash + 1..])
                } else {
                    let ids = ids_by_page.get(&page)?;
                    target(&|name| ids.contains(name), &written[hash + 1..])
                };
                id.map(|id| format!("{}#{}", &written[..hash], fragment_encoded(&id)))
            })
        } else {
            None
        };
        if let Some(fixed) = fixed {
            out.push_str(&html[at..v.start]);
            out.push_str(&fixed);
            at = v.end;
        }
    }
    out.push_str(&html[at..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check_trusted_html;

    fn pages(list: &[(&str, &str)]) -> BTreeMap<String, BTreeSet<String>> {
        list.iter()
            .map(|(path, html)| (path.to_string(), collect_content_ids(html)))
            .collect()
    }

    #[test]
    fn ids_are_collected_as_written() {
        let html = "<h1 id=\"top\">T</h1><h2 id='c-kept'>K</h2><h2 ID=bare class=x>B</h2><p data-id=\"no\">p</p><!-- <h2 id=\"hidden\"> --><script>'<h2 id=\"js\">'</script><h2 id=\"節\">節</h2>";
        assert_eq!(
            collect_content_ids(html),
            ["top", "c-kept", "bare", "節"].map(String::from).into()
        );
        assert_eq!(
            collect_content_ids("no tags, a < b, <p>text</p>"),
            BTreeSet::new()
        );
        // The text of <script> and <style> ends at the element's own end tag, not at one that starts the same way
        let raw = "<script>a = '</scripture><h2 id=\"js\">';</script><style>p::after { content: '</stylesheet><h2 id=\"css\">' }</STYLE><h2 id=\"after\">A</h2><a href=\"#js\">j</a>";
        assert_eq!(collect_content_ids(raw), ["after".to_string()].into());
        assert_eq!(
            rewrite_content_anchors(raw, "/", &BTreeMap::new()).unwrap(),
            raw.replace("id=\"after\"", "id=\"c-after\"")
        );
        // What cannot be read to its end gives what was read before it
        assert_eq!(
            collect_content_ids("<h1 id=\"a\">A</h1><h2 id=\"open"),
            ["a".to_string()].into()
        );
    }

    #[test]
    fn ids_and_the_links_to_them_get_the_prefix() {
        let a = concat!(
            "<h1 id=\"見出し-一\">見出し 一</h1>\n<h2 id=\"c-kept\">K</h2>\n",
            "<p><a href=\"#%E8%A6%8B%E5%87%BA%E3%81%97-%E4%B8%80\">up</a> <a href=\"#見出し-一\">up2</a> <a href=\"#c-kept\">k</a> <a href=\"#gone\">g</a> ",
            "<a href=\"/b/#x\">B</a> <a href=\"/b/#%E7%AF%80\">B2</a> <a href=\"/b/#節\">B3</a> <a href=\"/b/#gone\">B4</a> <a href=\"/b/?v=1&amp;n=2#x\">Q</a> ",
            "<a href=\"/a/#c-kept\">self</a> <a href=\"/about#x\">A</a> <a href=\"/about?p=/b/#x\">A2</a> <a href=\"https://e.example/#x\">E</a> <a href=\"//e.example/b/#x\">E2</a> ",
            "<a href=\"b/#x\">rel</a> <link href=\"#x\"> a &lt; b</p>\n"
        );
        let b = "<h2 id=\"x\">X</h2><h2 id=\"節\">節</h2><h2 id=\"q☎️\">q</h2>";
        let ids = pages(&[("/a/", a), ("/b/", b)]);
        let fitted = rewrite_content_anchors(a, "/a/", &ids).unwrap();
        assert_eq!(
            fitted,
            concat!(
                "<h1 id=\"c-見出し-一\">見出し 一</h1>\n<h2 id=\"c-kept\">K</h2>\n",
                // This page: the id as written on the element, whichever way the link wrote it
                "<p><a href=\"#c-見出し-一\">up</a> <a href=\"#c-見出し-一\">up2</a> <a href=\"#c-kept\">k</a> <a href=\"#gone\">g</a> ",
                // Another page: ASCII, with the query kept
                "<a href=\"/b/#c-x\">B</a> <a href=\"/b/#c-%E7%AF%80\">B2</a> <a href=\"/b/#c-%E7%AF%80\">B3</a> <a href=\"/b/#gone\">B4</a> <a href=\"/b/?v=1&amp;n=2#c-x\">Q</a> ",
                "<a href=\"/a/#c-kept\">self</a> <a href=\"/about#x\">A</a> <a href=\"/about?p=/b/#x\">A2</a> <a href=\"https://e.example/#x\">E</a> <a href=\"//e.example/b/#x\">E2</a> ",
                "<a href=\"b/#x\">rel</a> <link href=\"#x\"> a &lt; b</p>\n"
            )
        );
        // Running it on its own result changes nothing
        let again = pages(&[
            ("/a/", &fitted),
            ("/b/", &rewrite_content_anchors(b, "/b/", &ids).unwrap()),
        ]);
        assert_eq!(
            rewrite_content_anchors(&fitted, "/a/", &again).unwrap(),
            fitted
        );
        // A heading with an emoji: the id on the element, and the link to it from another page
        assert_eq!(
            rewrite_content_anchors(b, "/b/", &ids).unwrap(),
            "<h2 id=\"c-x\">X</h2><h2 id=\"c-節\">節</h2><h2 id=\"c-q☎️\">q</h2>"
        );
        let link = rewrite_content_anchors(
            "<p><a href=\"/b/#q%E2%98%8E%EF%B8%8F\">q</a></p>",
            "/c/",
            &ids,
        )
        .unwrap();
        assert_eq!(link, "<p><a href=\"/b/#c-q%E2%98%8E%EF%B8%8F\">q</a></p>");
        check_trusted_html(&link).unwrap();
        // One page alone needs no list: a link to itself is read against the page, without a path and with its own
        assert_eq!(
            rewrite_content_anchors(
                "<h2 id=\"x\">X</h2><a href=\"#x\">x</a>",
                "/",
                &BTreeMap::new()
            )
            .unwrap(),
            "<h2 id=\"c-x\">X</h2><a href=\"#c-x\">x</a>"
        );
        let one = "<h2 id=\"setup\">S</h2><h2 id=\"節\">節</h2><a href=\"/a/#setup\">s</a> <a href=\"/a/?v=1#%E7%AF%80\">n</a> <a href=\"/a/#gone\">g</a> <a href=\"/b/#setup\">b</a>";
        assert_eq!(
            rewrite_content_anchors(one, "/a/", &BTreeMap::new()).unwrap(),
            "<h2 id=\"c-setup\">S</h2><h2 id=\"c-節\">節</h2><a href=\"/a/#c-setup\">s</a> <a href=\"/a/?v=1#c-%E7%AF%80\">n</a> <a href=\"/a/#gone\">g</a> <a href=\"/b/#setup\">b</a>"
        );
        // The page's own HTML decides, also when the map holds something else for it
        let stale: BTreeMap<String, BTreeSet<String>> =
            [("/a/".to_string(), ["other".to_string()].into())].into();
        assert_eq!(
            rewrite_content_anchors(
                "<h2 id=\"x\">X</h2><a href=\"/a/#x\">x</a> <a href=\"/a/#other\">o</a>",
                "/a/",
                &stale
            )
            .unwrap(),
            "<h2 id=\"c-x\">X</h2><a href=\"/a/#c-x\">x</a> <a href=\"/a/#other\">o</a>"
        );
    }

    /// The links of `hrefs` on a page at `/from/`, each rewritten or left: the hrefs as they come out
    fn hrefs_after(hrefs: &[&str], ids: &BTreeMap<String, BTreeSet<String>>) -> Vec<String> {
        hrefs
            .iter()
            .map(|href| {
                let out =
                    rewrite_content_anchors(&format!("<a href=\"{href}\">l</a>"), "/from/", ids)
                        .unwrap();
                out.strip_prefix("<a href=\"")
                    .and_then(|rest| rest.strip_suffix("\">l</a>"))
                    .unwrap()
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn another_spelling_of_a_page_s_address_is_that_page() {
        // A page at /b/ (the file b/index.html): Static Assets sends these four addresses to it
        let ids = pages(&[("/b/", "<h2 id=\"x\">X</h2>")]);
        assert_eq!(
            hrefs_after(
                &[
                    "/b/#x",
                    "/b#x",
                    "/b/index.html#x",
                    "/b/index#x",
                    "/b.html#x",
                    "/b?v=1#x",
                    "/b#gone"
                ],
                &ids
            ),
            [
                "/b/#c-x",
                "/b#c-x",
                "/b/index.html#c-x",
                "/b/index#c-x",
                "/b.html#c-x",
                "/b?v=1#c-x",
                "/b#gone"
            ]
        );
        // A page at /b (the file b.html)
        let ids = pages(&[("/b", "<h2 id=\"x\">X</h2>")]);
        assert_eq!(
            hrefs_after(
                &[
                    "/b#x",
                    "/b/#x",
                    "/b.html#x",
                    "/b/index.html#x",
                    "/b/index#x",
                    "/b/?v=1#x",
                    "/b/#gone"
                ],
                &ids
            ),
            [
                "/b#c-x",
                "/b/#c-x",
                "/b.html#c-x",
                "/b/index.html#c-x",
                "/b/index#c-x",
                "/b/?v=1#c-x",
                "/b/#gone"
            ]
        );
        // The home page
        let ids = pages(&[("/", "<h2 id=\"x\">X</h2>")]);
        assert_eq!(
            hrefs_after(&["/#x", "/index.html#x", "/index#x"], &ids),
            ["/#c-x", "/index.html#c-x", "/index#c-x"]
        );
        // What Static Assets does not send to the page stays as written: another page, a longer path, a repeated /,
        // another spelling with %, and the path of a page that is not in the map
        let ids = pages(&[
            ("/b/", "<h2 id=\"x\">X</h2>"),
            ("/deep/index/", "<h2 id=\"y\">Y</h2>"),
        ]);
        let left = [
            "/c#x",
            "/b/c#x",
            "/b//#x",
            "//b#x",
            "/%62/#x",
            "/b/index.htm#x",
            "/b.htm#x",
            "/bindex.html#x",
            "/about#x",
            "/#x",
            "/index.html#x",
        ];
        assert_eq!(hrefs_after(&left, &ids), left);
        // /deep/index is not a page here and /deep/ is not either: it is the folder /deep/index/
        assert_eq!(
            hrefs_after(
                &[
                    "/deep/index#y",
                    "/deep/index/index.html#y",
                    "/deep/index.html#y"
                ],
                &ids
            ),
            [
                "/deep/index#c-y",
                "/deep/index/index.html#c-y",
                "/deep/index.html#y"
            ]
        );
    }

    #[test]
    fn a_path_that_ends_in_a_segment_of_html_alone_is_not_the_folder_s_page() {
        // /b/.html is the file b/.html. Static Assets does not send it to /b/ (b/index.html), nor /.html to the home
        // page, so those links stay as written; /b.html is still the page at /b/
        let ids = pages(&[("/", "<h2 id=\"x\">X</h2>"), ("/b/", "<h2 id=\"x\">X</h2>")]);
        assert_eq!(
            hrefs_after(&["/b/.html#x", "/.html#x", "/b.html#x"], &ids),
            ["/b/.html#x", "/.html#x", "/b.html#c-x"]
        );
        // The same for a link to the page itself
        assert_eq!(
            rewrite_content_anchors(
                "<h2 id=\"x\">X</h2><a href=\"/b/.html#x\">1</a>",
                "/b/",
                &BTreeMap::new()
            )
            .unwrap(),
            "<h2 id=\"c-x\">X</h2><a href=\"/b/.html#x\">1</a>"
        );
        // A folder that is named .html is a page like any other: /b/.html is sent to /b/.html/ (b/.html/index.html)
        let ids = pages(&[("/b/.html/", "<h2 id=\"x\">X</h2>")]);
        assert_eq!(
            hrefs_after(
                &["/b/.html#x", "/b/.html/#x", "/b/.html/index.html#x"],
                &ids
            ),
            ["/b/.html#c-x", "/b/.html/#c-x", "/b/.html/index.html#c-x"]
        );
    }

    #[test]
    fn two_pages_at_b_and_b_slash_are_kept_apart() {
        // b.html and b/index.html in one site: each path is its own page, and the other spellings go where Static
        // Assets sends them (/b.html to /b, /b/index.html to /b/)
        let ids = pages(&[
            ("/b", "<h2 id=\"flat\">F</h2><h2 id=\"both\">B</h2>"),
            ("/b/", "<h2 id=\"folder\">D</h2><h2 id=\"both\">B</h2>"),
        ]);
        assert_eq!(
            hrefs_after(
                &[
                    "/b#flat",
                    "/b#folder",
                    "/b/#folder",
                    "/b/#flat",
                    "/b.html#flat",
                    "/b.html#folder",
                    "/b/index.html#folder",
                    "/b/index.html#flat",
                    "/b/index#folder",
                    "/b#both",
                    "/b/#both"
                ],
                &ids
            ),
            [
                "/b#c-flat",
                "/b#folder",
                "/b/#c-folder",
                "/b/#flat",
                "/b.html#c-flat",
                "/b.html#folder",
                "/b/index.html#c-folder",
                "/b/index.html#flat",
                "/b/index#c-folder",
                "/b#c-both",
                "/b/#c-both"
            ]
        );
    }

    #[test]
    fn a_page_whose_ids_are_not_rewritten_is_listed_with_no_ids() {
        // The site has /b from a template (its ids keep their names: id="x") and /b/ from converted content (its
        // id="x" becomes c-x). Static Assets answers /b with the template's page, so /b#x must stay as written
        let converted = "<h2 id=\"x\">X</h2>";
        let hrefs = ["/b#x", "/b.html#x", "/b/#x", "/b/index.html#x"];
        // Listed with an empty set, /b is that page: a link to it stays, also in the spelling Static Assets sends
        // to it (/b.html)
        let mut ids = pages(&[("/b/", converted)]);
        ids.insert("/b".to_string(), BTreeSet::new());
        assert_eq!(
            hrefs_after(&hrefs, &ids),
            ["/b#x", "/b.html#x", "/b/#c-x", "/b/index.html#c-x"]
        );
        // Not listed, /b is read as the page at /b/, and the link that worked gets the prefix: what the entry is for
        let ids = pages(&[("/b/", converted)]);
        assert_eq!(
            hrefs_after(&hrefs, &ids),
            ["/b#c-x", "/b.html#c-x", "/b/#c-x", "/b/index.html#c-x"]
        );
        // The other way round: /b/ from a template, /b from converted content
        let mut ids = pages(&[("/b", converted)]);
        ids.insert("/b/".to_string(), BTreeSet::new());
        assert_eq!(
            hrefs_after(&hrefs, &ids),
            ["/b#c-x", "/b.html#c-x", "/b/#x", "/b/index.html#x"]
        );
    }

    #[test]
    fn a_link_to_the_page_itself_in_another_spelling_is_read_against_the_page() {
        // No map is needed, as for the page's own path
        let html = "<h2 id=\"x\">X</h2><a href=\"/a#x\">1</a> <a href=\"/a/index.html#x\">2</a> <a href=\"/a#gone\">3</a> <a href=\"/b#x\">4</a>";
        assert_eq!(
            rewrite_content_anchors(html, "/a/", &BTreeMap::new()).unwrap(),
            "<h2 id=\"c-x\">X</h2><a href=\"/a#c-x\">1</a> <a href=\"/a/index.html#c-x\">2</a> <a href=\"/a#gone\">3</a> <a href=\"/b#x\">4</a>"
        );
        // Another page at the path as written comes first: /a is that page, not this one at /a/
        let ids = pages(&[("/a", "<h2 id=\"y\">Y</h2>")]);
        assert_eq!(
            rewrite_content_anchors("<h2 id=\"x\">X</h2><a href=\"/a#x\">1</a> <a href=\"/a#y\">2</a> <a href=\"/a/#x\">3</a>", "/a/", &ids).unwrap(),
            "<h2 id=\"c-x\">X</h2><a href=\"/a#x\">1</a> <a href=\"/a#c-y\">2</a> <a href=\"/a/#c-x\">3</a>"
        );
    }

    #[test]
    fn what_is_fitted_passes_the_trusted_html_check() {
        let body = "<h2 id=\"ひらがな\">h</h2>\n<p><a href=\"#%E3%81%B2%E3%82%89%E3%81%8C%E3%81%AA\">a</a> <a href=\"/b/#%E7%AF%80\">b</a></p>";
        let ids = pages(&[("/a/", body), ("/b/", "<h2 id=\"節\">節</h2>")]);
        assert!(check_trusted_html(body).is_err());
        check_trusted_html(&rewrite_content_anchors(body, "/a/", &ids).unwrap()).unwrap();
    }

    #[test]
    fn two_ids_that_become_one_are_an_error() {
        let ids = BTreeMap::new();
        let why = rewrite_content_anchors(
            "<h2 id=\"x\">X</h2><h2 id=\"c-x\">X2</h2>",
            "/guide/a/",
            &ids,
        )
        .unwrap_err();
        assert!(
            why.starts_with("/guide/a/: the ids \"x\" and \"c-x\" are both \"c-x\""),
            "{why}"
        );
        let why = rewrite_content_anchors(
            "<h2 id=\"c-x\">X2</h2><p>t</p><h2 id=\"x\">X</h2>",
            "/guide/a/",
            &ids,
        )
        .unwrap_err();
        assert!(
            why.starts_with("/guide/a/: the ids \"c-x\" and \"x\" are both \"c-x\""),
            "{why}"
        );
        // The same id written twice is the converter's to say: nothing here makes it one
        assert_eq!(
            rewrite_content_anchors("<h2 id=\"x\">X</h2><h2 id=\"x\">X</h2>", "/", &ids).unwrap(),
            "<h2 id=\"c-x\">X</h2><h2 id=\"c-x\">X</h2>"
        );
    }

    #[test]
    fn a_link_is_not_made_into_what_the_check_would_misread() {
        // The fragment decodes to characters an id cannot have: the link stays as written (nothing is written into
        // the attribute that could end it), and the check refuses the id where it is
        let ids = pages(&[(
            "/b/",
            "<h2 id='a\"b'>q</h2><h2 id=\"a b\">s</h2><h2 id=\"50%\">p</h2>",
        )]);
        for href in ["/b/#a%22b", "/b/#a%20b", "/b/#50%25", "/b/#%FF"] {
            let html = format!("<p><a href=\"{href}\">x</a></p>");
            assert_eq!(
                rewrite_content_anchors(&html, "/a/", &ids).unwrap(),
                html,
                "{href}"
            );
        }
        let own = "<h2 id=\"a b\">s</h2><a href=\"#a%20b\">x</a>";
        assert_eq!(
            rewrite_content_anchors(own, "/a/", &ids).unwrap(),
            "<h2 id=\"c-a b\">s</h2><a href=\"#a%20b\">x</a>"
        );
        assert!(check_trusted_html("<h2 id=\"c-a b\">s</h2>").is_err());
    }

    #[test]
    fn raw_tags_with_mixed_case_utf8_and_eof_are_scanned_in_place() {
        // Mixed-case start/end tags, UTF-8 text inside/after raw blocks, and prefix false positives
        let html = concat!(
            "<h1 id=\"before\">B</h1>",
            "<SCRIPT>const s = '見出し </scripture> <h2 id=\"in-js\">';</ScRiPt>",
            "<STYLE>/* ☎️ </stylesheet> <h2 id=\"in-css\"> */</Style\n>",
            "<h2 id=\"節\">節</h2><a href=\"#節\">link</a>",
        );
        assert_eq!(
            collect_content_ids(html),
            ["before", "節"].map(String::from).into()
        );
        let rewritten = rewrite_content_anchors(html, "/", &BTreeMap::new()).unwrap();
        assert_eq!(
            rewritten,
            html.replace("id=\"before\"", "id=\"c-before\"")
                .replace("id=\"節\"", "id=\"c-節\"")
                .replace("href=\"#節\"", "href=\"#c-節\"")
        );

        // Unclosed raw tag and truncated `</script` at EOF stop scanning without panicking
        let truncated = "<h1 id=\"ok\">O</h1><script><h2 id=\"hidden\"></h2></script";
        assert_eq!(collect_content_ids(truncated), ["ok".to_string()].into());
        assert_eq!(
            rewrite_content_anchors(truncated, "/", &BTreeMap::new()).unwrap(),
            truncated.replace("id=\"ok\"", "id=\"c-ok\"")
        );
    }

    fn build_large_raw_html(blocks: usize, target_bytes: usize) -> String {
        let mut html = String::with_capacity(target_bytes + 4096);
        let pad_per_block = target_bytes
            .saturating_div(blocks.max(1))
            .saturating_sub(140);
        let pad = "a".repeat(pad_per_block);
        for k in 0..blocks {
            if k % 2 == 0 {
                html.push_str(&format!(
                    "<h2 id=\"sec-{k}\">S{k}</h2><a href=\"#sec-{k}\">L</a>\
                     <script>const x = '</scripture><h2 id=\"fake-{k}\">';/*{pad}*/</SCRIPT>"
                ));
            } else {
                html.push_str(&format!(
                    "<h2 id=\"sec-{k}\">S{k}</h2><a href=\"#sec-{k}\">L</a>\
                     <style>/* </stylesheet><h2 id=\"fake-{k}\"> {pad} */</Style\n>"
                ));
            }
        }
        html
    }

    #[test]
    fn large_page_with_many_raw_blocks_collects_and_rewrites_all_anchors() {
        let blocks = 500;
        let html = build_large_raw_html(blocks, 1024 * 1024);
        let ids = collect_content_ids(&html);
        assert_eq!(ids.len(), blocks);
        assert!(ids.contains("sec-0"));
        assert!(ids.contains("sec-499"));
        assert!(!ids.contains("fake-0"));

        let rewritten = rewrite_content_anchors(&html, "/page/", &BTreeMap::new()).unwrap();
        assert!(rewritten.contains("id=\"c-sec-0\""));
        assert!(rewritten.contains("href=\"#c-sec-499\""));
        assert!(rewritten.contains("id=\"fake-0\""));
        assert!(!rewritten.contains("id=\"c-fake-0\""));
    }

    /// Compares the legacy suffix-lowercasing raw-tag scan against the in-place `find_end_tag_ci` scan
    /// across 125, 250, and 500 `<script>`/`<style>` blocks up to ~1 MiB
    /// (run by hand: `cargo test --release -p hermet-syntax raw_end_tag_scaling_bench -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn raw_end_tag_scaling_bench() {
        use std::hint::black_box;
        use std::time::Instant;

        fn legacy_values(html: &str) -> Vec<Value<'_>> {
            let b = html.as_bytes();
            let mut found = Vec::new();
            let mut i = 0;
            while let Some(open) = html[i..].find('<').map(|at| i + at) {
                i = open + 1;
                if html[i..].starts_with("!--") {
                    match html[i..].find("-->") {
                        Some(end) => i += end + 3,
                        None => break,
                    }
                    continue;
                }
                if !b.get(i).is_some_and(u8::is_ascii_alphabetic) {
                    continue;
                }
                let name_start = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'-') {
                    i += 1;
                }
                let tag = &html[name_start..i];
                loop {
                    while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
                        i += 1;
                    }
                    if i >= b.len() {
                        return found;
                    }
                    if b[i] == b'>' {
                        i += 1;
                        break;
                    }
                    let attr_start = i;
                    while i < b.len()
                        && !b[i].is_ascii_whitespace()
                        && !matches!(b[i], b'=' | b'>' | b'/')
                    {
                        i += 1;
                    }
                    let attr = &html[attr_start..i];
                    if attr.is_empty() {
                        i += 1;
                        continue;
                    }
                    while i < b.len() && b[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    if b.get(i) != Some(&b'=') {
                        continue;
                    }
                    i += 1;
                    while i < b.len() && b[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    let (start, end) = match b.get(i) {
                        Some(&quote) if quote == b'"' || quote == b'\'' => {
                            let start = i + 1;
                            let Some(len) = html[start..].find(quote as char) else {
                                return found;
                            };
                            i = start + len + 1;
                            (start, start + len)
                        }
                        _ => {
                            let start = i;
                            while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                                i += 1;
                            }
                            (start, i)
                        }
                    };
                    if attr.eq_ignore_ascii_case("id")
                        || (attr.eq_ignore_ascii_case("href") && tag.eq_ignore_ascii_case("a"))
                    {
                        found.push(Value { attr, start, end });
                    }
                }
                for raw in ["script", "style"] {
                    if tag.eq_ignore_ascii_case(raw) {
                        let lower = html[i..].to_ascii_lowercase();
                        match crate::html::find_end_tag(&lower, raw, 0) {
                            Some(end) => i += end,
                            None => return found,
                        }
                    }
                }
            }
            found
        }

        for (blocks, bytes) in [
            (125usize, 256 * 1024usize),
            (250, 512 * 1024),
            (500, 1024 * 1024),
        ] {
            let html = build_large_raw_html(blocks, bytes);
            let t0 = Instant::now();
            let old = black_box(legacy_values(black_box(&html)));
            let old_ms = t0.elapsed().as_secs_f64() * 1000.0;

            let iters = 20;
            let t1 = Instant::now();
            let mut new_len = 0;
            for _ in 0..iters {
                new_len = black_box(values(black_box(&html))).len();
            }
            let new_ms = (t1.elapsed().as_secs_f64() * 1000.0) / iters as f64;
            assert_eq!(old.len(), new_len);
            eprintln!(
                "blocks={blocks:3} size={:7} B | legacy={old_ms:7.2} ms | in_place={new_ms:6.3} ms | speedup={:6.1}x",
                html.len(),
                old_ms / new_ms.max(1e-6)
            );
        }
    }
}
