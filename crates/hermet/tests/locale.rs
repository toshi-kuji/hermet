//! `#[derive(hermet::Locale)]` as a site writes it (Issue #302): the tag, the prefix and the direction of each language,
//! decided when the site is compiled, and the URLs made from a path.
use hermet::{Dir, Locale, PagePath};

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
    let tags: Vec<_> = Lang::ALL.iter().map(|l| (l.tag(), l.prefix())).collect();
    // The tag in its canonical case (pt-br is written pt-BR), the prefix in lowercase, none for the default language
    assert_eq!(tags, [("en", None), ("ja", Some("ja")), ("pt-BR", Some("pt-br")), ("zh-Hant", Some("zh-hant")), ("ar", Some("ar"))]);
    assert_eq!((Lang::Ar.dir(), Lang::ZhHant.dir()), (Dir::Rtl, Dir::Ltr));
    assert_eq!(Lang::from_tag("PT-br"), Some(Lang::PtBr));
    assert_eq!(Lang::from_tag("zh-hant"), Some(Lang::ZhHant));
    assert_eq!(Lang::from_tag("fr"), None);
    assert_eq!(Prefixed::En.prefix(), Some("en"));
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
