//! `srcset` in a template (#242): the URL of each candidate is a `SrcsetUrl`, and its descriptor is text.
//!
//! With `HERMET_SRCSET_OUT=/path/cases.json`, the HTML is also written for `tests/srcset_browser.mjs`, which checks the
//! candidate a browser chooses.

use hermet::{Cache, ImageRoute, Srcset, SrcsetUrl, Template, Url};

struct Images {
    logo_1x: SrcsetUrl,
    logo_2x: SrcsetUrl,
    logo_3x: SrcsetUrl,
    small: SrcsetUrl,
    large: SrcsetUrl,
    webp: SrcsetUrl,
    webp_2x: SrcsetUrl,
}
hermet::template!(Images, "testdata/Srcset.html");

/// Paths that `Url::local` takes, with characters that could be read as a separator, a descriptor or the end of the value.
const ODD: &[&str] = &[
    "/a;b.png",
    "/a(b.png",
    "/a)b.png",
    "/a%2Cb%202x.png",
    "/a\"b'c.png",
    "/a<b>c.png",
    "/a.png?x=1&y=2&amp;z",
    "/a.png?w=2x",
    "/a&sol;b&comma;c.png",
    "/a\u{a0}2x.png",
    "/a\u{3000}b.png",
    "/a\u{2028}b.png",
    "/日本語.png",
    "/2x",
];

fn candidate(path: &str) -> SrcsetUrl {
    SrcsetUrl::new(Url::local(path).unwrap_or_else(|| panic!("{path:?} is not a Url"))).unwrap()
}

fn images(name: impl Fn(&str) -> String) -> Images {
    let url = |file: &str| candidate(&name(file));
    Images {
        logo_1x: url("1x"),
        logo_2x: url("2x"),
        logo_3x: url("3x"),
        small: url("small"),
        large: url("large"),
        webp: url("webp"),
        webp_2x: url("webp-2x"),
    }
}

#[test]
fn each_candidate_is_written_with_its_descriptor() {
    let html = images(|file| format!("/{file}.png?a=1&b=2")).to_html();
    assert!(html.contains(r#"src="/1x.png?a=1&amp;b=2" srcset="/1x.png?a=1&amp;b=2 1x, /2x.png?a=1&amp;b=2 2x, /3x.png?a=1&amp;b=2 3x""#), "{html}");
    assert!(
        html.contains(
            "srcset=\"\n  /small.png?a=1&amp;b=2 640w,\n  /large.png?a=1&amp;b=2 1280w\n\""
        ),
        "{html}"
    );
    assert!(
        html.contains(r#"srcset="/webp.png?a=1&amp;b=2, /webp-2x.png?a=1&amp;b=2 2x""#),
        "{html}"
    );
}

/// What separates the candidates of a list is refused, and not encoded: the error says which URL.
#[test]
fn a_url_that_could_be_two_candidates_is_refused() {
    for path in [
        "/a b.png",
        "/a.png 2x",
        "/a,b.png",
        ",/a.png",
        "/a.png,",
        "/a.png, /b.png",
        "/a.png?x=1,2",
    ] {
        // Url::https and Url::local differ in what they take, and both can hold a comma
        let urls = [
            Url::local(path),
            Url::https(&format!("https://example.com{path}")),
        ];
        for url in urls.into_iter().flatten() {
            let why = SrcsetUrl::new(url.clone()).unwrap_err().to_string();
            assert!(
                why.contains(&format!("{:?}", url.as_str()))
                    && why.contains("whitespace or a comma"),
                "{why}"
            );
        }
    }
    for url in [
        Url::https("https://example.com/a b.png"),
        Url::https("https://example.com/a.png?w=640"),
    ]
    .into_iter()
    .flatten()
    {
        assert!(SrcsetUrl::new(url).is_ok());
    }
}

/// The only candidate of a list, in a field that holds the `SrcsetUrl` behind something that dereferences to it, a type of
/// the site too: these compiled before `Srcset` could be the whole value.
#[test]
fn the_value_may_be_behind_a_reference() {
    struct Own(SrcsetUrl);
    impl std::ops::Deref for Own {
        type Target = SrcsetUrl;
        fn deref(&self) -> &SrcsetUrl {
            &self.0
        }
    }
    struct Behind {
        by_ref: &'static SrcsetUrl,
        by_ref_ref: &'static &'static SrcsetUrl,
        boxed: Box<SrcsetUrl>,
        rc: std::rc::Rc<SrcsetUrl>,
        arc: std::sync::Arc<SrcsetUrl>,
        cow: std::borrow::Cow<'static, SrcsetUrl>,
        by_mut: &'static mut SrcsetUrl,
        pinned: std::pin::Pin<Box<SrcsetUrl>>,
        own: Own,
        list: &'static Srcset,
    }
    hermet::template!(Behind, "testdata/SrcsetBehind.html");
    const PHOTOS: ImageRoute = ImageRoute::r2(
        "/photos",
        hermet::Images::binding("IMAGES"),
        hermet::R2::binding("PHOTOS"),
    )
    .widths(&[400])
    .cache(Cache::Ttl(60));
    let url = || candidate("/a.png");
    let by_ref: &'static SrcsetUrl = Box::leak(Box::new(url()));
    let html = Behind {
        by_ref,
        by_ref_ref: Box::leak(Box::new(by_ref)),
        boxed: url().into(),
        rc: url().into(),
        arc: url().into(),
        cow: std::borrow::Cow::Owned(url()),
        by_mut: Box::leak(Box::new(url())),
        pinned: Box::pin(url()),
        own: Own(url()),
        list: Box::leak(Box::new(PHOTOS.srcset("a.jpg").unwrap())),
    }
    .to_html();
    assert_eq!(html.matches(r#"srcset="/a.png""#).count(), 9, "{html}");
    assert!(
        html.contains(r#"srcset="/photos/400/a.jpg 400w""#),
        "{html}"
    );
}

#[test]
fn material_for_the_browser() {
    let mut cases = Vec::new();
    for odd in ["/plain.png"].iter().chain(ODD) {
        // The file each candidate names, as a query or after it, so that every URL is the odd one and still its own
        let name = |file: &str| {
            format!(
                "{odd}{}{file}",
                if odd.contains('?') {
                    "&file="
                } else {
                    "?file="
                }
            )
        };
        let images = images(name);
        cases.push(serde_json::json!({ "path": odd, "html": images.to_html(), "urls": {
            "1x": images.logo_1x.as_str(), "2x": images.logo_2x.as_str(), "3x": images.logo_3x.as_str(),
            "small": images.small.as_str(), "large": images.large.as_str(), "webp": images.webp.as_str(), "webp-2x": images.webp_2x.as_str(),
        } }));
    }
    if let Ok(path) = std::env::var("HERMET_SRCSET_OUT") {
        std::fs::write(path, serde_json::to_string(&cases).unwrap()).unwrap();
    }
}

/// The whole list from an image route, or one URL, in the same place of a template
#[test]
fn one_field_is_the_whole_list() {
    struct Photo {
        photo: Url,
        photo_srcset: Srcset,
        sizes: &'static str,
        one: SrcsetUrl,
    }
    hermet::template!(Photo, "testdata/SrcsetOfAnImageRoute.html");
    const PHOTOS: ImageRoute = ImageRoute::r2(
        "/photos",
        hermet::Images::binding("IMAGES"),
        hermet::R2::binding("PHOTOS"),
    )
    .widths(&[400, 800])
    .cache(Cache::Ttl(60));
    let html = Photo {
        photo: PHOTOS.src("a b.jpg").unwrap(),
        photo_srcset: PHOTOS.srcset("a b.jpg").unwrap(),
        sizes: "(max-width: 600px) 100vw, 600px",
        one: candidate("/a.png"),
    }
    .to_html();
    assert!(html.contains(r#"<img src="/photos/800/a%20b.jpg" srcset="/photos/400/a%20b.jpg 400w, /photos/800/a%20b.jpg 800w" sizes="(max-width: 600px) 100vw, 600px" alt="">"#), "{html}");
    assert!(html.contains(r#"<img srcset="/a.png" alt="">"#), "{html}");
}
