//! `#[derive(hermet::Locale)]`: the languages of a site, as an enum with one variant per language (Issue #302).
//!
//! Everything about a language is decided here, when the site is compiled: its tag (checked against the form of BCP 47
//! and written in its canonical case), its prefix in a URL, and its direction. The impl it writes has only the result,
//! as `match` arms, so a site's Wasm holds no table and no code to decide them.
//!
//! The direction comes from Unicode CLDR ([`crate::cldr_direction`], made by `scripts/cldr-direction.cjs`), in this
//! order:
//! 1. what the site writes: `#[locale(dir = "rtl")]`;
//! 2. the script subtag of the tag (`az-Arab` is right to left, `ar-Latn` left to right);
//! 3. the likely script of the language with its region (`pa-PK` is Arabic, so right to left), then of the language alone
//!    (`ar`);
//! 4. left to right, for a language CLDR does not list.
//!
//! A tag without a language CLDR knows is not given a direction from its region alone (CLDR would take the region's
//! main script for `xyz-PK`): the site writes `dir` for it.

use crate::cldr_direction::{REGIONS, RTL_LANGUAGES, RTL_SCRIPTS};
use proc_macro::{Delimiter, Group, Span, TokenStream, TokenTree};

pub(crate) struct Problem {
    pub msg: String,
    pub at: Span,
}

fn problem<T>(msg: impl Into<String>, at: Span) -> Result<T, Problem> {
    Err(Problem {
        msg: msg.into(),
        at,
    })
}

const SHAPE: &str = "#[derive(hermet::Locale)] is for an enum with one variant per language and nothing in the variants: enum Lang { #[locale(default)] En, Ja }";

/// A language tag, checked and in its canonical case, with the parts the direction is decided from.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Tag {
    /// The whole tag, in its canonical case (`pt-BR`, `zh-Hant`, `sr-Latn-RS`)
    pub text: String,
    /// The primary language subtag, lowercase (`pt`)
    pub language: String,
    /// The script subtag, in title case (`Hant`)
    pub script: Option<String>,
    /// The region subtag, uppercase or three digits (`BR`, `419`)
    pub region: Option<String>,
}

/// Reads a language tag in the form of BCP 47 (RFC 5646, `langtag`): a language, then optionally extended languages, a
/// script, a region, variants, extensions and a private use part, in that order. The case of each subtag is written as
/// BCP 47 recommends (language lowercase, script in title case, region uppercase, the rest lowercase).
///
/// Refused: anything but ASCII letters, digits and `-`; an empty subtag; a subtag out of its place; the reserved four
/// letter language; a variant or an extension written twice; a tag of private use only (`x-…`) or a grandfathered tag
/// (`i-klingon`), which name no language.
pub(crate) fn parse_tag(input: &str) -> Result<Tag, String> {
    const FORM: &str = "a language tag is a language (en, ja, fil), then optionally a script (Hant), a region (BR, 419) and variants, separated by -: en, pt-BR, zh-Hant, sr-Latn-RS";
    if input.is_empty()
        || !input
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(format!("\"{input}\" is not a language tag: {FORM}"));
    }
    let subtags: Vec<&str> = input.split('-').collect();
    if subtags.iter().any(|s| s.is_empty() || s.len() > 8) {
        return Err(format!("\"{input}\" is not a language tag: each part between - has 1 to 8 letters or digits ({FORM})"));
    }
    let alpha = |s: &str| s.bytes().all(|b| b.is_ascii_alphabetic());
    let digit = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let mut i = 0;
    let first = subtags[0];
    if !alpha(first) || !(matches!(first.len(), 2 | 3) || (5..=8).contains(&first.len())) {
        return Err(if first.len() == 4 && alpha(first) {
            format!("\"{input}\" does not start with a language: a language subtag of four letters is reserved ({FORM})")
        } else {
            format!("\"{input}\" does not start with a language: the first part is a language of 2 or 3 letters (or 5 to 8) ({FORM})")
        });
    }
    let language = first.to_ascii_lowercase();
    let mut out = vec![language.clone()];
    i += 1;
    // Extended languages: up to three of three letters, after a language of two or three
    let mut extlangs = 0;
    while first.len() <= 3
        && extlangs < 3
        && subtags.get(i).is_some_and(|s| s.len() == 3 && alpha(s))
    {
        out.push(subtags[i].to_ascii_lowercase());
        i += 1;
        extlangs += 1;
    }
    let mut script = None;
    if let Some(s) = subtags.get(i).filter(|s| s.len() == 4 && alpha(s)) {
        let title = s[..1].to_ascii_uppercase() + &s[1..].to_ascii_lowercase();
        out.push(title.clone());
        script = Some(title);
        i += 1;
    }
    let mut region = None;
    if let Some(s) = subtags
        .get(i)
        .filter(|s| (s.len() == 2 && alpha(s)) || (s.len() == 3 && digit(s)))
    {
        let upper = s.to_ascii_uppercase();
        out.push(upper.clone());
        region = Some(upper);
        i += 1;
    }
    let mut variants: Vec<String> = Vec::new();
    while let Some(s) = subtags.get(i).filter(|s| {
        (5..=8).contains(&s.len()) || (s.len() == 4 && s.as_bytes()[0].is_ascii_digit())
    }) {
        let lower = s.to_ascii_lowercase();
        if variants.contains(&lower) {
            return Err(format!("\"{input}\" has the variant {lower} twice"));
        }
        variants.push(lower.clone());
        out.push(lower);
        i += 1;
    }
    let mut singletons: Vec<char> = Vec::new();
    while let Some(s) = subtags.get(i).filter(|s| s.len() == 1) {
        let singleton = s.to_ascii_lowercase();
        let c = singleton.as_bytes()[0] as char;
        let parts = subtags[i + 1..]
            .iter()
            .take_while(|p| p.len() > 1 || c == 'x')
            .count();
        if c == 'x' {
            if parts == 0 {
                return Err(format!(
                    "\"{input}\" ends with x: a private use part has at least one subtag after x-"
                ));
            }
        } else {
            if singletons.contains(&c) {
                return Err(format!("\"{input}\" has the extension {c} twice"));
            }
            singletons.push(c);
            if parts == 0 || subtags[i + 1..i + 1 + parts].iter().any(|p| p.len() < 2) {
                return Err(format!("\"{input}\": the extension {c} has at least one part of 2 to 8 letters or digits after it"));
            }
        }
        out.push(singleton);
        out.extend(
            subtags[i + 1..i + 1 + parts]
                .iter()
                .map(|p| p.to_ascii_lowercase()),
        );
        i += 1 + parts;
        if c == 'x' {
            break;
        }
    }
    if let Some(rest) = subtags.get(i) {
        return Err(format!(
            "\"{input}\" is not a language tag: \"{rest}\" is out of its place ({FORM})"
        ));
    }
    Ok(Tag {
        text: out.join("-"),
        language,
        script,
        region,
    })
}

/// Whether a tag is written right to left, by the data of CLDR, and why (for the tests). See the module's comment for
/// the order.
pub(crate) fn right_to_left(tag: &Tag) -> (bool, &'static str) {
    if let Some(script) = &tag.script {
        return (
            RTL_SCRIPTS.binary_search(&script.as_str()).is_ok(),
            "script",
        );
    }
    if let Some(region) = &tag.region {
        if let Ok(i) = REGIONS
            .binary_search_by(|(l, r, _)| (*l, *r).cmp(&(tag.language.as_str(), region.as_str())))
        {
            return (REGIONS[i].2, "language and region");
        }
    }
    (
        RTL_LANGUAGES.binary_search(&tag.language.as_str()).is_ok(),
        "language",
    )
}

/// The text of a plain string literal (no escapes)
fn string(token: Option<&TokenTree>, what: &str, at: Span) -> Result<String, Problem> {
    let Some(TokenTree::Literal(lit)) = token else {
        return problem(
            format!("{what} is a string, as in \"pt-BR\""),
            token.map_or(at, |t| t.span()),
        );
    };
    let s = lit.to_string();
    if !(s.starts_with('"') && s.ends_with('"') && s.len() > 2) || s.contains('\\') {
        return problem(
            format!("{what} is a plain string that is not empty, as in \"pt-BR\" (no escapes)"),
            lit.span(),
        );
    }
    Ok(s[1..s.len() - 1].to_string())
}

/// The `#[locale( … )]` groups before an item, as `(name, value)` settings; other attributes (doc comments, `#[allow]`)
/// are passed over
fn settings(
    tokens: &mut std::iter::Peekable<proc_macro::token_stream::IntoIter>,
) -> Result<Vec<(String, Option<String>, Span)>, Problem> {
    let mut found = Vec::new();
    while matches!(tokens.peek(), Some(TokenTree::Punct(p)) if p.as_char() == '#') {
        tokens.next();
        let Some(TokenTree::Group(attribute)) = tokens.next() else {
            continue;
        };
        let mut inner = attribute.stream().into_iter();
        let args: Group = match (inner.next(), inner.next()) {
            (Some(TokenTree::Ident(name)), Some(TokenTree::Group(args)))
                if name.to_string() == "locale" && args.delimiter() == Delimiter::Parenthesis =>
            {
                args
            }
            (Some(TokenTree::Ident(name)), rest) if name.to_string() == "locale" => {
                return problem(
                    "#[locale( … )] takes its settings in parentheses: #[locale(tag = \"pt-BR\")]",
                    rest.map_or(name.span(), |t| t.span()),
                );
            }
            _ => continue,
        };
        let mut tokens = args.stream().into_iter().peekable();
        while let Some(token) = tokens.next() {
            let TokenTree::Ident(key) = &token else {
                return problem("a setting is expected here: default, tag = \"…\", dir = \"ltr\" or \"rtl\" (on a language), prefix = \"all\" (on the enum)", token.span());
            };
            let name = key.to_string();
            let value = if matches!(tokens.peek(), Some(TokenTree::Punct(p)) if p.as_char() == '=')
            {
                tokens.next();
                let value = tokens.next();
                Some(string(
                    value.as_ref(),
                    &format!("the value of {name}"),
                    key.span(),
                )?)
            } else {
                None
            };
            found.push((name, value, key.span()));
            match tokens.next() {
                None => break,
                Some(TokenTree::Punct(p)) if p.as_char() == ',' => {}
                Some(other) => {
                    return problem(
                        "settings are separated by commas: #[locale(tag = \"ku\", dir = \"rtl\")]",
                        other.span(),
                    )
                }
            }
        }
    }
    Ok(found)
}

/// `pub`, `pub(crate)`: passed over
fn visibility(tokens: &mut std::iter::Peekable<proc_macro::token_stream::IntoIter>) {
    if matches!(tokens.peek(), Some(TokenTree::Ident(i)) if i.to_string() == "pub") {
        tokens.next();
        if matches!(tokens.peek(), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis)
        {
            tokens.next();
        }
    }
}

struct Language {
    variant: String,
    tag: String,
    rtl: bool,
}

pub(crate) fn expand(input: TokenStream) -> Result<String, Problem> {
    let mut tokens = input.into_iter().peekable();
    let mut prefix_all = false;
    for (name, value, at) in settings(&mut tokens)? {
        match (name.as_str(), value.as_deref()) {
            ("prefix", Some("all")) if !prefix_all => prefix_all = true,
            ("prefix", Some("all")) => return problem("prefix is written twice", at),
            ("prefix", _) => return problem("prefix = \"all\" gives the default language a prefix too (/en/about); without it, the default language has none (/about)", at),
            ("default" | "tag" | "dir", _) => return problem(format!("{name} goes on a language (a variant of the enum), not on the enum"), at),
            _ => return problem(format!("{name} is not a setting of the enum: #[locale(prefix = \"all\")] is the only one"), at),
        }
    }
    visibility(&mut tokens);
    match tokens.next() {
        Some(TokenTree::Ident(kw)) if kw.to_string() == "enum" => {}
        other => return problem(SHAPE, other.map_or(Span::call_site(), |t| t.span())),
    }
    let Some(TokenTree::Ident(ty)) = tokens.next() else {
        return problem(SHAPE, Span::call_site());
    };
    let body = match tokens.next() {
        Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => g,
        Some(TokenTree::Punct(p)) if p.as_char() == '<' => {
            return problem(
                "the languages of a site take no type parameter and no lifetime",
                p.span(),
            )
        }
        other => return problem(SHAPE, other.map_or(ty.span(), |t| t.span())),
    };

    let mut languages: Vec<Language> = Vec::new();
    let mut default: Option<(String, Span)> = None;
    let mut tokens = body.stream().into_iter().peekable();
    while tokens.peek().is_some() {
        let found = settings(&mut tokens)?;
        let Some(TokenTree::Ident(variant)) = tokens.next() else {
            return problem(SHAPE, body.span());
        };
        let name = variant.to_string();
        match tokens.next() {
            None => {}
            Some(TokenTree::Punct(p)) if p.as_char() == ',' => {}
            Some(TokenTree::Group(g)) => {
                return problem(
                    format!("{name} holds a value: a language is a variant with nothing in it"),
                    g.span(),
                )
            }
            Some(TokenTree::Punct(p)) if p.as_char() == '=' => {
                return problem(
                    format!("{name} has a number: a language is a variant without one"),
                    p.span(),
                )
            }
            Some(other) => return problem(SHAPE, other.span()),
        }
        let (mut tag, mut dir, mut is_default) = (None, None, false);
        for (key, value, at) in found {
            match (key.as_str(), value) {
                ("default", None) if !is_default => is_default = true,
                ("tag", Some(v)) if tag.is_none() => tag = Some((v, at)),
                ("dir", Some(v)) if dir.is_none() => {
                    dir = Some(match v.as_str() {
                        "ltr" => false,
                        "rtl" => true,
                        _ => return problem(format!("dir is \"ltr\" (left to right) or \"rtl\" (right to left), not \"{v}\""), at),
                    })
                }
                ("default", None) | ("tag", Some(_)) | ("dir", Some(_)) => return problem(format!("{key} is written twice on {name}"), at),
                ("default", Some(_)) => return problem("default takes no value: #[locale(default)]", at),
                ("tag" | "dir", None) => return problem(format!("{key} takes a value: {key} = \"…\""), at),
                ("prefix", _) => return problem("prefix goes on the enum: #[locale(prefix = \"all\")] gives every language a prefix", at),
                _ => return problem(format!("{key} is not a setting of a language: default, tag = \"…\" and dir = \"ltr\" or \"rtl\""), at),
            }
        }
        // The tag: written, or the variant's name when it is a language subtag of two or three letters (En is en)
        let parsed = match tag {
            Some((text, at)) => match parse_tag(&text) {
                Ok(parsed) => parsed,
                Err(msg) => return problem(msg, at),
            },
            None => {
                let lower = name.to_ascii_lowercase();
                if !(matches!(lower.len(), 2 | 3) && lower.bytes().all(|b| b.is_ascii_lowercase()))
                {
                    return problem(
                        format!("the language tag of {name} is not its name: write it, as in #[locale(tag = \"pt-BR\")] (a name gives the tag only when it is a language of 2 or 3 letters: En is en, Fil is fil)"),
                        variant.span(),
                    );
                }
                parse_tag(&lower).map_err(|msg| Problem {
                    msg,
                    at: variant.span(),
                })?
            }
        };
        if let Some(other) = languages
            .iter()
            .find(|l| l.tag.eq_ignore_ascii_case(&parsed.text))
        {
            return problem(
                format!(
                    "{name} and {} have the same tag ({}): two languages cannot answer one URL",
                    other.variant, parsed.text
                ),
                variant.span(),
            );
        }
        let rtl = dir.unwrap_or_else(|| right_to_left(&parsed).0);
        if is_default {
            if let Some((first, _)) = &default {
                return problem(
                    format!(
                        "{first} and {name} are both the default: a site has one default language"
                    ),
                    variant.span(),
                );
            }
            default = Some((name.clone(), variant.span()));
        }
        languages.push(Language {
            variant: name,
            tag: parsed.text,
            rtl,
        });
    }
    if languages.is_empty() {
        return problem(
            "a site's languages have at least one: enum Lang { #[locale(default)] En }",
            body.span(),
        );
    }
    let Some((default, _)) = default else {
        return problem("one language is the default: write #[locale(default)] on it (its URLs have no prefix unless the enum says #[locale(prefix = \"all\")])", ty.span());
    };

    let all = languages
        .iter()
        .map(|l| format!("Self::{}", l.variant))
        .collect::<Vec<_>>()
        .join(", ");
    let arms = |f: &dyn Fn(&Language) -> String| {
        languages
            .iter()
            .map(|l| format!("Self::{} => {},", l.variant, f(l)))
            .collect::<String>()
    };
    let tags = arms(&|l| format!("{:?}", l.tag));
    let prefixes = arms(&|l| {
        if l.variant == default && !prefix_all {
            "::core::option::Option::None".to_string()
        } else {
            // In a const, so that the check of Prefix::new is done when the site is compiled
            format!("{{ const P: ::hermet::Prefix = ::hermet::Prefix::new({:?}); ::core::option::Option::Some(P) }}", l.tag.to_ascii_lowercase())
        }
    });
    let dirs = arms(&|l| {
        if l.rtl {
            "::hermet::Dir::Rtl".to_string()
        } else {
            "::hermet::Dir::Ltr".to_string()
        }
    });
    Ok(format!(
        "impl ::hermet::Locale for {ty} {{\n\
         const ALL: &'static [Self] = &[{all}];\n\
         const DEFAULT: Self = Self::{default};\n\
         fn tag(self) -> &'static str {{ match self {{ {tags} }} }}\n\
         fn prefix(self) -> ::core::option::Option<::hermet::Prefix> {{ match self {{ {prefixes} }} }}\n\
         fn dir(self) -> ::hermet::Dir {{ match self {{ {dirs} }} }}\n\
         }}\n\
         #[allow(dead_code)]\n\
         impl {ty} {{\n\
         /// Every language of the site, in the order of the enum. The languages of the site, not of one page.\n\
         pub const ALL: &'static [Self] = <Self as ::hermet::Locale>::ALL;\n\
         /// The default language.\n\
         pub const DEFAULT: Self = <Self as ::hermet::Locale>::DEFAULT;\n\
         /// The language tag, in its canonical case (`pt-BR`): `<html lang>`, `hreflang`.\n\
         pub fn tag(self) -> &'static str {{ <Self as ::hermet::Locale>::tag(self) }}\n\
         /// The first segment of this language's URLs (`pt-br`), or `None` for the default language without a prefix.\n\
         pub fn prefix(self) -> ::core::option::Option<::hermet::Prefix> {{ <Self as ::hermet::Locale>::prefix(self) }}\n\
         /// The direction of the language's text, for `dir` on `<html>`.\n\
         pub fn dir(self) -> ::hermet::Dir {{ <Self as ::hermet::Locale>::dir(self) }}\n\
         /// The language of a tag from outside (a row, a message), in any case; `None` for no language of the site.\n\
         pub fn from_tag(tag: &str) -> ::core::option::Option<Self> {{ <Self as ::hermet::Locale>::from_tag(tag) }}\n\
         /// A page's path without a language (`/articles/1`), checked.\n\
         pub fn path(path: &str) -> ::core::result::Result<::hermet::PagePath<Self>, ::hermet::PagePathRefused> {{ <Self as ::hermet::Locale>::path(path) }}\n\
         /// The URL of the page in this language (`/ja/articles/1`).\n\
         pub fn url(self, path: &::hermet::PagePath<Self>) -> ::hermet::Url {{ <Self as ::hermet::Locale>::url(self, path) }}\n\
         /// The URL of the page in every language of the site, in the order of [`Self::ALL`].\n\
         pub fn urls(path: &::hermet::PagePath<Self>) -> ::std::vec::Vec<::hermet::Url> {{ <Self as ::hermet::Locale>::urls(path) }}\n\
         /// The purges of the page in every language of the site, for `ctx.purge` (a translation added or removed).\n\
         pub fn purges(path: &::hermet::PagePath<Self>) -> ::std::vec::Vec<::hermet::Purge> {{ <Self as ::hermet::Locale>::purges(path) }}\n\
         }}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> (&'static str, &'static str) {
        let (rtl, why) = right_to_left(&parse_tag(tag).unwrap());
        (if rtl { "rtl" } else { "ltr" }, why)
    }

    /// The order of the decision (Issue #302): a written script first, then the language with its region, then the
    /// language; a language CLDR does not list is left to right
    #[test]
    fn the_direction_follows_the_script_then_the_language_and_region() {
        for (tag, expected, why) in [
            ("ar", "rtl", "language"),
            ("ar-Latn", "ltr", "script"),
            ("az-Arab", "rtl", "script"),
            ("az-Latn", "ltr", "script"),
            ("pa-IN", "ltr", "language"),
            ("pa-PK", "rtl", "language and region"),
            ("sd-IN", "ltr", "language and region"),
            ("ff-Adlm", "rtl", "script"),
            ("en", "ltr", "language"),
            ("ja", "ltr", "language"),
            ("he", "rtl", "language"),
            ("fa", "rtl", "language"),
            ("ckb", "rtl", "language"),
            // A language CLDR does not list (qaa to qtz are for private use)
            ("qaa", "ltr", "language"),
            // A region CLDR does not list for the language: the language alone
            ("ar-FR", "rtl", "language"),
            // A script CLDR does not know the direction of: left to right
            ("en-Brai", "ltr", "script"),
        ] {
            assert_eq!(dir(tag), (expected, why), "{tag}");
        }
    }

    /// The tables are searched by halves: they must be in Rust's order
    #[test]
    fn the_tables_are_sorted() {
        assert!(RTL_SCRIPTS.windows(2).all(|w| w[0] < w[1]));
        assert!(RTL_LANGUAGES.windows(2).all(|w| w[0] < w[1]));
        assert!(REGIONS
            .windows(2)
            .all(|w| (w[0].0, w[0].1) < (w[1].0, w[1].1)));
        assert_eq!(crate::cldr_direction::CLDR_VERSION, "49");
    }

    #[test]
    fn a_tag_is_written_in_its_canonical_case() {
        for (input, canonical) in [
            ("en", "en"),
            ("EN", "en"),
            ("pt-br", "pt-BR"),
            ("ZH-hant", "zh-Hant"),
            ("sr-latn-rs", "sr-Latn-RS"),
            ("es-419", "es-419"),
            ("de-CH-1901", "de-CH-1901"),
            ("sl-rozaj-BISKE", "sl-rozaj-biske"),
            ("zh-yue-HK", "zh-yue-HK"),
            ("en-US-u-CA-gregory", "en-US-u-ca-gregory"),
            ("en-x-Private", "en-x-private"),
            ("fil", "fil"),
        ] {
            assert_eq!(
                parse_tag(input).map(|t| t.text),
                Ok(canonical.to_string()),
                "{input}"
            );
        }
        let tag = parse_tag("sr-latn-rs").unwrap();
        assert_eq!(
            (
                tag.language.as_str(),
                tag.script.as_deref(),
                tag.region.as_deref()
            ),
            ("sr", Some("Latn"), Some("RS"))
        );
    }

    #[test]
    fn a_tag_of_a_wrong_form_is_refused() {
        for input in [
            "",
            "e",
            "abcd",
            "en_US",
            "en-",
            "-en",
            "en--US",
            "en-US-US",
            "en-Latn-Latn",
            "en-a",
            "en-u-a-b",
            "en-x",
            "x-private",
            "i-klingon",
            "en-US-u-ca-u-nu",
            "de-1901-1901",
            "1en",
            "ja jp",
            "en-123456789",
        ] {
            assert!(parse_tag(input).is_err(), "{input:?} was accepted");
        }
    }
}
