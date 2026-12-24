//! `#[derive(hermet::Locale)]` as a site writes it (Issue #302): the tag, the prefix and the direction of each language,
//! decided when the site is compiled, and the URLs made from a path.
use hermet::{Dir, Locale, PagePath, Prefix};

#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
pub enum Lang {
    #[locale(default)]
    En,
    Ja,
    #[locale(tag = "pt-br")]
    PtBr,
    #[locale(tag = "zh-Hant")]
    ZhHant,
    Ar,
}

/// The order of the decision of the direction (Issue #302): what the site writes, the script subtag of the tag, the
/// likely script of the language with its region, then of the language; a language CLDR does not list is left to right
#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
enum Directions {
    #[locale(default)]
    Ar,
    #[locale(tag = "ar-Latn")]
    ArLatn,
    #[locale(tag = "az-Arab")]
    AzArab,
    #[locale(tag = "pa-IN")]
    PaIn,
    #[locale(tag = "pa-PK")]
    PaPk,
    #[locale(tag = "sd-IN")]
    SdIn,
    #[locale(tag = "ff-Adlm")]
    FfAdlm,
    // What the site writes comes first, both ways
    #[locale(tag = "ar-EG", dir = "ltr")]
    ArWrittenLtr,
    #[locale(tag = "en", dir = "rtl")]
    EnWrittenRtl,
    // A language CLDR does not list (qaa to qtz are for private use)
    #[locale(tag = "qaa")]
    Unknown,
}

/// The default language has a prefix too
#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
#[locale(prefix = "all")]
pub(crate) enum Prefixed {
    #[locale(default)]
    En,
    Fr,
}

/// A site in one language
#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
enum OnlyHebrew {
    #[locale(default)]
    He,
}

#[test]
fn the_direction_is_decided_in_this_order() {
    use Directions::*;
    for (lang, dir) in [
        (Ar, Dir::Rtl),
        (ArLatn, Dir::Ltr),
        (AzArab, Dir::Rtl),
        (PaIn, Dir::Ltr),
        (PaPk, Dir::Rtl),
        (SdIn, Dir::Ltr),
        (FfAdlm, Dir::Rtl),
        (ArWrittenLtr, Dir::Ltr),
        (EnWrittenRtl, Dir::Rtl),
        (Unknown, Dir::Ltr),
    ] {
        assert_eq!(lang.dir(), dir, "{lang:?} ({})", lang.tag());
    }
    assert_eq!(OnlyHebrew::He.dir().as_str(), "rtl");
}

#[test]
fn a_language_has_its_tag_and_prefix() {
    assert_eq!(Lang::ALL, &[Lang::En, Lang::Ja, Lang::PtBr, Lang::ZhHant, Lang::Ar]);
    assert_eq!(Lang::DEFAULT, Lang::En);
    let tags: Vec<_> = Lang::ALL.iter().map(|l| (l.tag(), l.prefix().map(Prefix::as_str))).collect();
    // The tag in its canonical case (pt-br is written pt-BR), the prefix in lowercase, none for the default language
    assert_eq!(tags, [("en", None), ("ja", Some("ja")), ("pt-BR", Some("pt-br")), ("zh-Hant", Some("zh-hant")), ("ar", Some("ar"))]);
    assert_eq!((Lang::Ar.dir(), Lang::ZhHant.dir()), (Dir::Rtl, Dir::Ltr));
    assert_eq!(Lang::from_tag("PT-br"), Some(Lang::PtBr));
    assert_eq!(Lang::from_tag("zh-hant"), Some(Lang::ZhHant));
    assert_eq!(Lang::from_tag("fr"), None);
    assert_eq!(Prefixed::En.prefix().map(Prefix::as_str), Some("en"));
    assert_eq!((OnlyHebrew::DEFAULT, OnlyHebrew::He.prefix()), (OnlyHebrew::He, None));
    // The trait has the same as the enum's own functions, for code that is generic over the languages
    fn tags_of<L: Locale>() -> Vec<&'static str> {
        L::ALL.iter().map(|l| l.tag()).collect()
    }
    assert_eq!(tags_of::<Prefixed>(), ["en", "fr"]);
}

#[test]
fn the_url_of_a_page_in_a_language() {
    let article: PagePath<Lang> = Lang::path("/articles/1").unwrap();
    assert_eq!(Lang::En.url(&article).as_str(), "/articles/1");
    assert_eq!(Lang::Ja.url(&article).as_str(), "/ja/articles/1");
    assert_eq!(Lang::PtBr.url(&article).as_str(), "/pt-br/articles/1");
    let every: Vec<String> = Lang::urls(&article).iter().map(|u| u.as_str().to_string()).collect();
    assert_eq!(every, ["/articles/1", "/ja/articles/1", "/pt-br/articles/1", "/zh-hant/articles/1", "/ar/articles/1"]);
    // A path that already has a language's prefix is refused, so a URL never has two
    assert!(Lang::path("/ja/articles/1").is_err());
    assert!(Lang::path("/zh-Hant/articles/1").is_err());
    // With a prefix on every language, the default language's too
    let about = Prefixed::path("/about").unwrap();
    assert_eq!(Prefixed::urls(&about).iter().map(|u| u.as_str()).collect::<Vec<_>>(), ["/en/about", "/fr/about"]);
    assert!(Prefixed::path("/en/about").is_err());
    // Without it, /en/about is a path like any other: en is no prefix there
    assert!(Lang::path("/en/about").is_ok());
    // The top page of a language has no / at the end, the form the Gate answers without a redirect (page_path)
    let top = Lang::path("/").unwrap();
    let every: Vec<String> = Lang::urls(&top).iter().map(|u| u.as_str().to_string()).collect();
    assert_eq!(every, ["/", "/ja", "/pt-br", "/zh-hant", "/ar"]);
    for url in &every {
        assert_eq!(&hermet::page_path(url), url);
    }
    assert_eq!(Prefixed::urls(&Prefixed::path("/").unwrap()).iter().map(|u| u.as_str()).collect::<Vec<_>>(), ["/en", "/fr"]);
    // Any other path keeps its spelling, with or without a / at the end: a public file or a generated page may be served
    // at either form, before the Gate, and the path alone does not say which the caller means
    for (path, ja) in [("/docs/setup", "/ja/docs/setup"), ("/docs/setup/", "/ja/docs/setup/")] {
        let page = Lang::path(path).unwrap();
        assert_eq!((Lang::En.url(&page).as_str(), Lang::Ja.url(&page).as_str()), (path, ja));
    }
}

/// A Server Island with the page's query, for a site with languages: the type has its `query()` as without them, and
/// the language of its page. With the feature `locales` only: without it, a context with a language does not compile
#[cfg(feature = "locales")]
#[allow(dead_code)]
fn an_island_with_the_query_and_languages(ctx: &hermet::context::ServerIslandWithQuery<Lang>) -> (Lang, &hermet::Query) {
    (ctx.locale(), ctx.query())
}

/// A path is checked as a browser and the Gate read it, and kept as it was written
#[test]
fn a_path_is_checked_as_it_is_read() {
    // /%6Aa/about is /ja/about once read: in Japanese it would be /ja/ja/about, and in English the Japanese page
    for (path, says) in [("/%6Aa/about", "prefix of the language ja"), ("/ZH-%48ant/x", "prefix of the language zh-Hant")] {
        let e = Lang::path(path).unwrap_err().to_string();
        assert!(e.contains(says), "{path}: {e}");
    }
    // /../about and /%2e%2E/about would resolve to /about in Japanese, and the language would be lost
    for path in ["/../about", "/%2e%2E/about", "/.%2E/about", "/about/.", "/a/%2e/b"] {
        let e = Lang::path(path).unwrap_err().to_string();
        assert!(e.contains("segment . or .."), "{path}: {e}");
    }
    // Accepted paths keep their spelling, encoded text included
    let tag = Lang::path("/tags/%E6%86%B2%E6%B3%95").unwrap();
    assert_eq!(Lang::Ja.url(&tag).as_str(), "/ja/tags/%E6%86%B2%E6%B3%95");
    assert_eq!(Lang::path("/%6Aapan/").unwrap().as_str(), "/%6Aapan/");
}

/// Hand-written implementations: their prefixes are `Prefix`, checked when they are made, so their URLs stay on the site
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ByHand {
    En,
    Ja,
}

impl Locale for ByHand {
    const ALL: &'static [Self] = &[ByHand::En, ByHand::Ja];
    const DEFAULT: Self = ByHand::En;
    fn tag(self) -> &'static str {
        match self {
            ByHand::En => "en",
            ByHand::Ja => "ja",
        }
    }
    fn prefix(self) -> Option<Prefix> {
        const JA: Prefix = Prefix::new("ja");
        match self {
            ByHand::En => None,
            ByHand::Ja => Some(JA),
        }
    }
    fn dir(self) -> Dir {
        Dir::Ltr
    }
}

/// An empty prefix for the default language, which would make /docs/index into //docs/index, another host
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EmptyPrefix {
    En,
}

impl Locale for EmptyPrefix {
    const ALL: &'static [Self] = &[EmptyPrefix::En];
    const DEFAULT: Self = EmptyPrefix::En;
    fn tag(self) -> &'static str {
        "en"
    }
    fn prefix(self) -> Option<Prefix> {
        // Made outside a const, it panics as soon as it is asked for, before any URL exists. In a const, it does not
        // compile (the doctests of Prefix)
        Some(Prefix::new(std::hint::black_box("")))
    }
    fn dir(self) -> Dir {
        Dir::Ltr
    }
}

/// The purges of a page in every language are the `Purge::Page` of each of its URLs (Issue #302, part 5)
#[test]
fn the_purges_of_a_page_in_every_language() {
    let article = Lang::path("/articles/1").unwrap();
    let pages: Vec<hermet::Purge> = Lang::urls(&article).into_iter().map(hermet::Purge::Page).collect();
    assert_eq!(Lang::purges(&article), pages);
    assert_eq!(Lang::purges(&article).len(), Lang::ALL.len());
    assert_eq!(Prefixed::purges(&Prefixed::path("/").unwrap()), [hermet::Purge::Page(hermet::Url::local("/en").unwrap()), hermet::Purge::Page(hermet::Url::local("/fr").unwrap())]);
}

#[test]
fn a_hand_written_language_makes_urls_of_the_site() {
    let docs = ByHand::path("/docs/index").unwrap();
    for url in ByHand::urls(&docs) {
        assert_eq!(hermet::Url::local(url.as_str()), Some(url.clone()));
    }
    // The purges come with the trait
    assert_eq!(<ByHand as hermet::Locale>::purges(&docs).len(), <ByHand as hermet::Locale>::ALL.len());
    assert_eq!(ByHand::Ja.url(&docs).as_str(), "/ja/docs/index");
    assert!(ByHand::path("/%6A%61/docs").is_err());
}

#[test]
#[should_panic(expected = "a language's prefix is not empty")]
fn an_empty_prefix_of_a_hand_written_language_never_makes_a_url() {
    if let Ok(docs) = EmptyPrefix::path("/docs/index") {
        EmptyPrefix::En.url(&docs);
    }
}

#[test]
fn a_prefix_is_one_segment_of_lowercase_letters_digits_and_hyphens() {
    for bad in ["", "ja/jp", "/ja", "JA", "j a", ".", "..", "ja?", "日本"] {
        let made = std::panic::catch_unwind(|| Prefix::new(std::hint::black_box(bad)));
        assert!(made.is_err(), "{bad:?}");
    }
    for ok in ["ja", "pt-br", "zh-hant", "x-0"] {
        assert_eq!(Prefix::new(std::hint::black_box(ok)).as_str(), ok);
    }
}

/// `?` turns a refused path into the error of a `load` or a Server Island
#[test]
fn a_refused_path_is_an_error_of_a_load() {
    fn load() -> hermet::Result<hermet::Url> {
        Ok(Lang::Ja.url(&Lang::path("/a?b")?))
    }
    let e = load().unwrap_err().to_string();
    assert!(e.contains("query string"), "{e}");
}

/// `{hermet:lang}` and `{hermet:dir}` in a template, from the macro to a page generated at build time: a page marked
/// `.unlocalized()` is written in the default language (#302, part 4-a). With the feature `locales` only: without it,
/// the template does not compile.
#[cfg(feature = "locales")]
#[test]
fn a_page_in_one_language_writes_the_default_one() {
    use hermet::{App, Generated, Page};
    static GENERATED: Generated = Generated { head: "", csp: "default-src 'none'", form_redirects: &[], fixed_files: &[], public_origin: None, page_scripts: &[], files: &[], html_key: "", websocket_classes: None, page_styles: &[] };
    #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
    enum Site {
        Ar,
        #[locale(default)]
        En,
    }
    let out = std::env::temp_dir().join(format!("hermet-languages-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    let app: App<Site> = App::new(&GENERATED).locales().page(Page::at("/status", hermet::html!("testdata/html/Languages.html")).prerender().unlocalized());
    assert_eq!(app.write_prerendered(&out), Ok(1));
    let html = std::fs::read_to_string(out.join("status.html")).unwrap();
    assert!(html.contains("<html lang=\"en\" dir=\"ltr\">"), "{html}");
    let _ = std::fs::remove_dir_all(&out);
    let _ = Site::Ar;
}

#[cfg(feature = "locales")]
#[test]
fn localized_fixed_file_refusals_match_exact_messages_in_both_orders() {
    use hermet::{App, Cache, Generated, Page};

    static FIXED_ROOT_AND_NESTED: [&str; 2] = ["/ja", "/ja/about"];
    static GENERATED: Generated = Generated {
        head: "",
        csp: "default-src 'none'",
        form_redirects: &[],
        fixed_files: &FIXED_ROOT_AND_NESTED,
        public_origin: None,
        page_scripts: &[],
        files: &[],
        html_key: "",
        websocket_classes: None,
        page_styles: &[],
    };

    let panic_msg = |f: fn()| -> String {
        let err = std::panic::catch_unwind(f).expect_err("expected localized fixed-file refusal panic");
        if let Some(s) = err.downcast_ref::<String>() {
            s.clone()
        } else if let Some(s) = err.downcast_ref::<&'static str>() {
            (*s).to_string()
        } else {
            panic!("unexpected panic payload type");
        }
    };

    let expected_root = "page path /ja is also the file public/ja (Static Assets serves the file at that URL before the Worker runs, so the route would never be reached). Remove one of them (the page / in a language)";
    let expected_about = "page path /ja/about is also the file public/ja/about (Static Assets serves the file at that URL before the Worker runs, so the route would never be reached). Remove one of them (the page /about in a language)";

    // App::locales before App::page
    let root_after = panic_msg(|| {
        let _app: App<Lang> = App::new(&GENERATED)
            .locales()
            .page(Page::at("/", hermet::html!("testdata/html/Languages.html")).cache(Cache::None));
    });
    assert_eq!(root_after, expected_root);

    let about_after = panic_msg(|| {
        let _app: App<Lang> = App::new(&GENERATED)
            .locales()
            .page(Page::at("/about", hermet::html!("testdata/html/Languages.html")).cache(Cache::None));
    });
    assert_eq!(about_after, expected_about);

    // App::page before App::locales
    let root_before = panic_msg(|| {
        let _app: App<Lang> = App::new(&GENERATED)
            .page(Page::at("/", hermet::html!("testdata/html/Languages.html")).cache(Cache::None))
            .locales();
    });
    assert_eq!(root_before, expected_root);

    let about_before = panic_msg(|| {
        let _app: App<Lang> = App::new(&GENERATED)
            .page(Page::at("/about", hermet::html!("testdata/html/Languages.html")).cache(Cache::None))
            .locales();
    });
    assert_eq!(about_before, expected_about);
}

#[cfg(feature = "locales")]
#[test]
fn localized_fixed_file_checks_skip_unlocalized_excluded_parameterized_and_prefix_substrings() {
    use hermet::{App, Cache, Generated, Page};

    static FIXED_FILES: [&str; 4] = ["/ja/status", "/ja/only-en", "/ja/posts/hello", "/ja-jp/about"];
    static GENERATED: Generated = Generated {
        head: "",
        csp: "default-src 'none'",
        form_redirects: &[],
        fixed_files: &FIXED_FILES,
        public_origin: None,
        page_scripts: &[],
        files: &[],
        html_key: "",
        websocket_classes: None,
        page_styles: &[],
    };

    let _app: App<Lang> = App::new(&GENERATED)
        .locales()
        .page(Page::at("/status", hermet::html!("testdata/html/Languages.html")).cache(Cache::None).unlocalized())
        .page(Page::at("/only-en", hermet::html!("testdata/html/Languages.html")).cache(Cache::None).only_in([Lang::En]))
        .page(Page::at("/posts/{slug}", hermet::html!("testdata/html/Languages.html")).cache(Cache::None))
        .page(Page::at("/about", hermet::html!("testdata/html/Languages.html")).cache(Cache::None));
}

/// Times building a localized `App` with 50 pages, 16 locales, and 50 fixed files.
/// Run with: cargo test --locked --release -p hermet --features locales --test locale localized_app_startup_timing -- --ignored --nocapture
#[cfg(feature = "locales")]
#[test]
#[ignore = "manual localized App startup benchmark"]
fn localized_app_startup_timing() {
    use hermet::{App, Cache, Generated, Page};
    use std::hint::black_box;
    use std::time::Instant;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
    enum SixteenLocales {
        #[locale(default)]
        En,
        Ja,
        Fr,
        De,
        Es,
        It,
        Pt,
        Nl,
        Sv,
        Pl,
        Ko,
        #[locale(tag = "zh-Hant")]
        ZhHant,
        #[locale(tag = "zh-Hans")]
        ZhHans,
        Ar,
        Tr,
        Vi,
    }

    static FIXED_FILES: [&str; 50] = [
        "/robots.txt",
        "/favicon.ico",
        "/manifest.webmanifest",
        "/sw.js",
        "/icons/icon-16.png",
        "/icons/icon-32.png",
        "/icons/icon-48.png",
        "/icons/icon-64.png",
        "/icons/icon-96.png",
        "/icons/icon-128.png",
        "/icons/icon-192.png",
        "/icons/icon-256.png",
        "/icons/icon-512.png",
        "/.well-known/security.txt",
        "/.well-known/apple-app-site-association",
        "/images/hero-1.webp",
        "/images/hero-2.webp",
        "/images/hero-3.webp",
        "/images/hero-4.webp",
        "/images/hero-5.webp",
        "/images/card-1.webp",
        "/images/card-2.webp",
        "/images/card-3.webp",
        "/images/card-4.webp",
        "/images/card-5.webp",
        "/images/card-6.webp",
        "/images/card-7.webp",
        "/images/card-8.webp",
        "/images/card-9.webp",
        "/images/card-10.webp",
        "/downloads/guide-1.pdf",
        "/downloads/guide-2.pdf",
        "/downloads/guide-3.pdf",
        "/downloads/guide-4.pdf",
        "/downloads/guide-5.pdf",
        "/downloads/spec-1.pdf",
        "/downloads/spec-2.pdf",
        "/downloads/spec-3.pdf",
        "/downloads/spec-4.pdf",
        "/downloads/spec-5.pdf",
        "/ja-jp/about",
        "/ja/static-only.txt",
        "/fr/static-only.txt",
        "/de/static-only.txt",
        "/es/static-only.txt",
        "/fonts/sans-regular.woff2",
        "/fonts/sans-bold.woff2",
        "/fonts/mono-regular.woff2",
        "/og/default.png",
        "/og/blog.png",
    ];

    static GENERATED: Generated = Generated {
        head: "",
        csp: "default-src 'none'",
        form_redirects: &[],
        fixed_files: &FIXED_FILES,
        public_origin: None,
        page_scripts: &[],
        files: &[],
        html_key: "",
        websocket_classes: None,
        page_styles: &[],
    };

    const PAGE_PATHS: [&str; 50] = [
        "/",
        "/about",
        "/pricing",
        "/contact",
        "/features",
        "/docs",
        "/docs/getting-started",
        "/docs/install",
        "/docs/routing",
        "/docs/caching",
        "/docs/forms",
        "/docs/islands",
        "/docs/locales",
        "/docs/deploy",
        "/docs/security",
        "/blog",
        "/blog/archive",
        "/blog/authors",
        "/changelog",
        "/roadmap",
        "/company",
        "/company/team",
        "/company/careers",
        "/company/press",
        "/legal/privacy",
        "/legal/terms",
        "/legal/cookies",
        "/support",
        "/support/faq",
        "/support/guides",
        "/posts/{slug}",
        "/docs/{section}/{slug}",
        "/tags/{tag}",
        "/authors/{id}",
        "/products/{category}/{slug}",
        "/events/{year}/{slug}",
        "/customers/{name}",
        "/integrations/{tool}",
        "/templates/{id}",
        "/examples/{name}",
        "/campaign-ja-1",
        "/campaign-ja-2",
        "/campaign-fr-1",
        "/campaign-de-1",
        "/campaign-es-1",
        "/status",
        "/health",
        "/metrics",
        "/internal/ping",
        "/internal/version",
    ];

    let build = || {
        let mut app: App<SixteenLocales> = App::new(&GENERATED).locales();
        for (i, &path) in PAGE_PATHS.iter().enumerate() {
            let body = hermet::html!("testdata/html/Languages.html");
            app = if i >= 45 {
                app.page(Page::at(path, body).cache(Cache::None).unlocalized())
            } else if i >= 40 {
                app.page(Page::at(path, body).cache(Cache::None).only_in([SixteenLocales::Ja]))
            } else {
                app.page(Page::at(path, body).cache(Cache::None))
            };
        }
        app
    };

    black_box(build());
    let iterations = 200usize;
    let start = Instant::now();
    for _ in 0..iterations {
        black_box(build());
    }
    let elapsed = start.elapsed();
    let us_per_build = elapsed.as_micros() as f64 / iterations as f64;
    eprintln!("localized_app_startup (50 pages, 16 locales, 50 fixed_files, {iterations} iters): {elapsed:?} ({us_per_build:.1} us/build)");
}
