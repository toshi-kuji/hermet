//! The base path of a site that is served under a path of its host (`Config::base_path("/blog")`; Issue #625).
//!
//! A path in the site's own code is a path of the site (`/about`), wherever the site is placed. The base path is added at
//! one moment, when a URL leaves Hermet: into HTML, a `Location` header, the site's CSS and JavaScript, `_headers`,
//! `sitemap.xml`. Nothing reads such a URL back and adds the base path again, and nothing decides from the text of a URL
//! whether it has the base path already: a page `/blog/history` of a site at `/blog` is served at `/blog/blog/history`.
//!
//! The base path is empty for a site at the root of its host, or a path that starts with `/` and does not end with one.

use std::borrow::Cow;

/// The environment variable a build gives the base path of its mode in to the programs it starts (the build script of a
/// render package of its own, which reads no configuration; the `assemble` step). Empty for a site without one.
pub const BASE_PATH_ENV: &str = "HERMET_BASE_PATH";

/// Why `base` cannot be a base path. The empty one, of a site at the root, passes.
pub fn check(base: &str) -> Result<(), String> {
    if base.is_empty() {
        return Ok(());
    }
    let ok = base.strip_prefix('/').is_some_and(|rest| {
        rest.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.~".contains(&b))
        })
    });
    if !ok {
        return Err(format!("the base path {base:?} is not a path a site can be placed under: write it with / at the start and none at the end (\"/blog\", \"/products/blog\"), in letters, digits, -, _, . and ~"));
    }
    Ok(())
}

/// Whether `url` is a path of the site, as an author writes it: it starts with one `/`. `//host` and `/\host` name
/// another host to a browser.
pub fn is_site_path(url: &str) -> bool {
    let mut bytes = url.bytes();
    bytes.next() == Some(b'/') && !matches!(bytes.next(), Some(b'/' | b'\\'))
}

/// `url` as it is written for a browser: a path of the site gets the base path, and every other URL stays.
pub fn public_url<'a>(base: &str, url: &'a str) -> Cow<'a, str> {
    if base.is_empty() || !is_site_path(url) {
        Cow::Borrowed(url)
    } else {
        Cow::Owned(format!("{base}{url}"))
    }
}

/// The path of the site for the path of a request: `/blog/about` is `/about` of a site at `/blog`, and `/blog/` is `/`.
/// `None` for a path outside the site, `/blog` itself among them (it is not under `/blog/`).
pub fn site_path<'a>(base: &str, path: &'a str) -> Option<&'a str> {
    path.strip_prefix(base)
        .filter(|rest| base.is_empty() || rest.starts_with('/'))
}

/// The path of a file of the site as the URL of the file has it, without the `/` at the start: `blog/about.html` for
/// `about.html` of a site at `/blog`. The files are at the root of the public directory wherever the site is.
pub fn mounted<'a>(base: &str, rel: &'a str) -> Cow<'a, str> {
    match base.strip_prefix('/') {
        Some(folder) => Cow::Owned(format!("{folder}/{rel}")),
        None => Cow::Borrowed(rel),
    }
}

/// The other way ([`mounted`]). `None` for a path outside the site.
pub fn unmounted<'a>(base: &str, path: &'a str) -> Option<&'a str> {
    match base.strip_prefix('/') {
        Some(folder) => path.strip_prefix(folder)?.strip_prefix('/'),
        None => Some(path),
    }
}

/// Where the base path goes into the value of an attribute that takes a URL: the start of a path of the site, after the
/// whitespace a browser skips.
pub(crate) fn place_in_url(value: &str) -> Option<usize> {
    let start = value.len()
        - value
            .trim_start_matches(|c: char| c.is_ascii_whitespace())
            .len();
    is_site_path(&value[start..]).then_some(start)
}

/// The same for a value with several URLs separated by whitespace (`ping`).
pub(crate) fn places_in_words(value: &str) -> Vec<usize> {
    value
        .split_ascii_whitespace()
        .filter(|word| is_site_path(word))
        .map(|word| word.as_ptr() as usize - value.as_ptr() as usize)
        .collect()
}

/// The same for the candidates of a `srcset`.
pub(crate) fn places_in_srcset(value: &str) -> Vec<usize> {
    crate::prerender::srcset_urls(value)
        .filter(|url| is_site_path(url))
        .map(|url| url.as_ptr() as usize - value.as_ptr() as usize)
        .collect()
}

/// The same for the `content` of `<meta http-equiv="refresh">` (`5; url=/next`, `0; URL='/next'`).
pub(crate) fn place_in_refresh(value: &str) -> Option<usize> {
    let blank = |from: usize| {
        from + value[from..].len()
            - value[from..]
                .trim_start_matches(|c: char| c.is_ascii_whitespace())
                .len()
    };
    let mut at = blank(value.find([';', ','])? + 1);
    if value
        .get(at..at + 3)
        .is_some_and(|word| word.eq_ignore_ascii_case("url"))
    {
        let sign = blank(at + 3);
        if value[sign..].starts_with('=') {
            at = blank(sign + 1);
        }
    }
    if value[at..].starts_with(['"', '\'']) {
        at += 1;
    }
    is_site_path(&value[at..]).then_some(at)
}

/// Trusted HTML ([`crate::validate_trusted_html`]) as a page shows it: the paths of the site in it (`href` of `<a>`, `src`
/// of `<img>`) with the base path. What is stored stays as it is. `html` has passed the check, which leaves one way to
/// write an attribute (a lowercase name, `="`, no `<` in the value).
pub fn trusted_html<'a>(base: &str, html: &'a str) -> Cow<'a, str> {
    if base.is_empty() {
        return Cow::Borrowed(html);
    }
    let bytes = html.as_bytes();
    let mut out = String::with_capacity(html.len() + 16 * base.len());
    let (mut written, mut i) = (0, 0);
    while let Some(open) = html[i..].find('<') {
        i += open + 1;
        // The attributes of one tag: a name, and a value in double quotes, which may hold `>`
        while i < bytes.len() && bytes[i] != b'>' {
            if bytes[i] != b'"' {
                i += 1;
                continue;
            }
            let name = &html[..i];
            let end = html[i + 1..].find('"').map_or(html.len(), |n| i + 1 + n);
            if (name.ends_with(" href=") || name.ends_with(" src="))
                && is_site_path(&html[i + 1..end])
            {
                out.push_str(&html[written..=i]);
                out.push_str(base);
                written = i + 1;
            }
            i = end + 1;
        }
    }
    out.push_str(&html[written..]);
    Cow::Owned(out)
}

/// The part of a cookie's name that keeps the cookies of two sites on one host apart: empty for a site without a base
/// path, whose cookies keep their names, and otherwise `-` and 16 hex digits of the SHA-256 of the base path. The same
/// path gives the same name in every build, and `/a/b` and `/a-b` give two.
pub fn cookie_suffix(base: &str) -> String {
    if base.is_empty() {
        return String::new();
    }
    format!("-{}", crate::hex(&crate::sha256(base.as_bytes())[..8]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_base_path_has_one_spelling() {
        for ok in ["", "/blog", "/products/blog", "/a-b_c.d~e", "/Blog"] {
            assert_eq!(check(ok), Ok(()), "{ok:?}");
        }
        for bad in [
            "/",
            "blog",
            "/blog/",
            "//blog",
            "/a//b",
            "/a/../b",
            "/./a",
            "/a b",
            "/ブログ",
            "/a%20b",
            "/a?b",
            "/a#b",
            "/a*",
            "https://example.com/blog",
            "/<path>",
        ] {
            assert!(check(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_url_gets_the_base_path_by_what_it_names_and_not_by_how_it_starts() {
        for (written, public) in [
            ("/", "/blog/"),
            ("/about", "/blog/about"),
            ("/about?a=/b#c", "/blog/about?a=/b#c"),
            // A page of the site that is itself called /blog/history
            ("/blog/history", "/blog/blog/history"),
            ("/blog", "/blog/blog"),
            ("//example.com/a", "//example.com/a"),
            ("/\\example.com", "/\\example.com"),
            ("https://example.com/about", "https://example.com/about"),
            ("#top", "#top"),
            ("about", "about"),
            ("", ""),
        ] {
            assert_eq!(public_url("/blog", written), public, "{written:?}");
            assert_eq!(public_url("", written), written);
        }
        for (request, path) in [
            ("/blog/", Some("/")),
            ("/blog/about", Some("/about")),
            ("/blog/blog/history", Some("/blog/history")),
            ("/blog", None),
            ("/blogger", None),
            ("/blog-old/a", None),
            ("/about", None),
            ("/", None),
        ] {
            assert_eq!(site_path("/blog", request), path, "{request:?}");
            assert_eq!(site_path("", request), Some(request));
        }
        for (base, path) in [("/a/b", "a/b/index.html"), ("", "index.html")] {
            assert_eq!(mounted(base, "index.html"), path);
            assert_eq!(unmounted(base, path), Some("index.html"));
        }
        assert_eq!(unmounted("/a", "ab/index.html"), None);
    }

    #[test]
    fn the_places_in_a_value_are_found() {
        let put = |value: &str, places: Vec<usize>| {
            let mut out = value.to_string();
            for at in places.into_iter().rev() {
                out.insert_str(at, "/b");
            }
            out
        };
        let srcset = "/a.png 1x, https://x.example/b.png 2x,/c,d.png 3x";
        assert_eq!(
            put(srcset, places_in_srcset(srcset)),
            "/b/a.png 1x, https://x.example/b.png 2x,/b/c,d.png 3x"
        );
        let ping = " /a  https://x.example/ /b";
        assert_eq!(
            put(ping, places_in_words(ping)),
            " /b/a  https://x.example/ /b/b"
        );
        for (content, with) in [
            ("5; url=/next", "5; url=/b/next"),
            ("0;URL='/next'", "0;URL='/b/next'"),
            ("0; /next", "0; /b/next"),
            ("0, url = \"/\"", "0, url = \"/b/\""),
            ("5", "5"),
            ("0; url=https://x.example/", "0; url=https://x.example/"),
            ("0; url=//x.example/", "0; url=//x.example/"),
            ("0; é", "0; é"),
        ] {
            assert_eq!(
                put(content, place_in_refresh(content).into_iter().collect()),
                with
            );
        }
        assert_eq!(place_in_url(" /a"), Some(1));
        assert_eq!(place_in_url("a"), None);
    }

    #[test]
    fn stored_html_is_changed_only_where_it_names_a_path_of_the_site() {
        let html = "<p title=\" href=\" class=\"a\">see href=\"/no\" &amp; <a href=\"/products/10?a=1&amp;b=2\">x</a>, \
            <a href=\"/blog/history\">h</a> <a href=\"#c-1\">n</a> <a href=\"https://example.com/about\">o</a>\
            <img alt=\"/a > /b\" src=\"/i.png\"></p>";
        crate::validate_trusted_html(html).unwrap();
        assert_eq!(
            trusted_html("/blog", html),
            "<p title=\" href=\" class=\"a\">see href=\"/no\" &amp; <a href=\"/blog/products/10?a=1&amp;b=2\">x</a>, \
            <a href=\"/blog/blog/history\">h</a> <a href=\"#c-1\">n</a> <a href=\"https://example.com/about\">o</a>\
            <img alt=\"/a > /b\" src=\"/blog/i.png\"></p>"
        );
        assert!(matches!(trusted_html("", html), Cow::Borrowed(same) if same == html));
    }

    #[test]
    fn the_cookies_of_two_paths_have_two_names() {
        assert_eq!(cookie_suffix(""), "");
        let of = cookie_suffix;
        assert_eq!(of("/blog"), of("/blog"));
        assert_eq!(of("/blog").len(), 17);
        assert_ne!(of("/a/b"), of("/a-b"));
        // Written out: a change of it would log every visitor out
        assert_eq!(
            of("/blog"),
            format!("-{}", &crate::hex(&crate::sha256(b"/blog"))[..16])
        );
    }
}
