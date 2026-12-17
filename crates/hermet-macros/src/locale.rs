//! EXPERIMENT (#302): `#[derive(hermet::Locale)]` on the enum of a site's languages. Read token by token, as the rest
//! of this crate.

use crate::form::Problem;
use proc_macro::{Delimiter, Span, TokenStream, TokenTree};

fn problem<T>(msg: impl Into<String>, at: Span) -> Result<T, Problem> {
    Err(Problem { msg: msg.into(), at })
}

const SHAPE: &str = "#[derive(hermet::Locale)] is for an enum with one variant per language and no fields: enum Lang { #[locale(default)] En, Ja, #[locale(tag = \"pt-BR\")] PtBr }";

/// The `#[locale( … )]` groups before an item, the other attributes passed over
fn locale_attributes(tokens: &mut std::iter::Peekable<proc_macro::token_stream::IntoIter>) -> Vec<proc_macro::Group> {
    let mut found = Vec::new();
    while matches!(tokens.peek(), Some(TokenTree::Punct(p)) if p.as_char() == '#') {
        tokens.next();
        let Some(TokenTree::Group(attribute)) = tokens.next() else { continue };
        let mut inner = attribute.stream().into_iter();
        if let (Some(TokenTree::Ident(name)), Some(TokenTree::Group(args))) = (inner.next(), inner.next()) {
            if name.to_string() == "locale" && args.delimiter() == Delimiter::Parenthesis {
                found.push(args);
            }
        }
    }
    found
}

/// `key = "value"` or `key` entries of one `#[locale( … )]`
fn entries(group: &proc_macro::Group) -> Result<Vec<(String, Option<String>, Span)>, Problem> {
    let mut out = Vec::new();
    let mut tokens = group.stream().into_iter().peekable();
    while let Some(token) = tokens.next() {
        let TokenTree::Ident(key) = &token else { return problem("#[locale( … )] takes `default`, `tag = \"pt-BR\"`, and on the enum `prefix = \"all\"`", token.span()) };
        let mut value = None;
        if matches!(tokens.peek(), Some(TokenTree::Punct(p)) if p.as_char() == '=') {
            tokens.next();
            let Some(TokenTree::Literal(lit)) = tokens.next() else { return problem("a string is written after `=`, as in tag = \"pt-BR\"", key.span()) };
            let text = lit.to_string();
            if !(text.starts_with('"') && text.ends_with('"') && text.len() > 2) || text.contains('\\') {
                return problem("a plain string that is not empty, as in \"pt-BR\"", lit.span());
            }
            value = Some(text[1..text.len() - 1].to_string());
        }
        out.push((key.to_string(), value, key.span()));
        if matches!(tokens.peek(), Some(TokenTree::Punct(p)) if p.as_char() == ',') {
            tokens.next();
        }
    }
    Ok(out)
}

/// A BCP 47 tag of the forms a site's language has (language, then a script and a region, each optional), in its
/// canonical case: `pt-BR`, `zh-Hant`, `zh-Hant-TW`.
fn canonical(tag: &str) -> Option<String> {
    let mut parts = tag.split('-');
    let language = parts.next()?;
    if !(2..=3).contains(&language.len()) || !language.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let mut out = language.to_ascii_lowercase();
    let (mut script, mut region) = (false, false);
    for part in parts {
        let letters = part.bytes().all(|b| b.is_ascii_alphabetic());
        if part.len() == 4 && letters && !script && !region {
            script = true;
            out.push('-');
            out.push_str(&part[..1].to_ascii_uppercase());
            out.push_str(&part[1..].to_ascii_lowercase());
        } else if ((part.len() == 2 && letters) || (part.len() == 3 && part.bytes().all(|b| b.is_ascii_digit()))) && !region {
            region = true;
            out.push('-');
            out.push_str(&part.to_ascii_uppercase());
        } else {
            return None;
        }
    }
    Some(out)
}

pub(crate) fn expand(input: TokenStream) -> Result<String, Problem> {
    let mut tokens = input.into_iter().peekable();
    let mut prefix_on_default = false;
    for group in locale_attributes(&mut tokens) {
        for (key, value, at) in entries(&group)? {
            match (key.as_str(), value.as_deref()) {
                ("prefix", Some("all")) => prefix_on_default = true,
                ("prefix", Some("others")) => prefix_on_default = false,
                _ => return problem("on the enum, #[locale(prefix = \"all\")] gives every language a prefix; without it the default language has none", at),
            }
        }
    }
    if matches!(tokens.peek(), Some(TokenTree::Ident(i)) if i.to_string() == "pub") {
        tokens.next();
        if matches!(tokens.peek(), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis) {
            tokens.next();
        }
    }
    match tokens.next() {
        Some(TokenTree::Ident(kw)) if kw.to_string() == "enum" => {}
        other => return problem(SHAPE, other.map_or(Span::call_site(), |t| t.span())),
    }
    let Some(TokenTree::Ident(ty)) = tokens.next() else { return problem(SHAPE, Span::call_site()) };
    let body = match tokens.next() {
        Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => g,
        other => return problem(SHAPE, other.map_or(ty.span(), |t| t.span())),
    };

    // (variant, tag)
    let mut languages: Vec<(String, String)> = Vec::new();
    let mut default: Option<String> = None;
    let mut tokens = body.stream().into_iter().peekable();
    while tokens.peek().is_some() {
        let groups = locale_attributes(&mut tokens);
        let Some(TokenTree::Ident(variant)) = tokens.next() else { return problem(SHAPE, body.span()) };
        match tokens.next() {
            None => {}
            Some(TokenTree::Punct(p)) if p.as_char() == ',' => {}
            Some(other) => return problem(SHAPE, other.span()),
        }
        let name = variant.to_string();
        let mut written: Option<(String, Span)> = None;
        for group in &groups {
            for (key, value, at) in entries(group)? {
                match (key.as_str(), value) {
                    ("default", None) if default.is_none() => default = Some(name.clone()),
                    ("default", None) => return problem("two languages are marked #[locale(default)]: a site has one default language", at),
                    ("tag", Some(tag)) => written = Some((tag, at)),
                    _ => return problem("on a language, #[locale( … )] takes `default` and `tag = \"pt-BR\"`", at),
                }
            }
        }
        let tag = match written {
            Some((tag, at)) => match canonical(&tag) {
                Some(right) if right == tag => tag,
                Some(right) => return problem(format!("the tag is written `{right}` (the language in lowercase, a script as `Hant`, a region as `BR`)"), at),
                None => return problem(format!("`{tag}` is not a language tag Hermet reads: a language (`ja`), then a script (`zh-Hant`) and a region (`pt-BR`), each optional"), at),
            },
            // From the name: `En` is "en". A name of more than one word says its tag
            None => {
                let one_word = name.len() <= 3 && name.len() >= 2 && name.bytes().skip(1).all(|b| b.is_ascii_lowercase());
                if !one_word {
                    return problem(format!("the tag of `{name}` is written, as it has more than one part: #[locale(tag = \"pt-BR\")]"), variant.span());
                }
                name.to_ascii_lowercase()
            }
        };
        if let Some((other, _)) = languages.iter().find(|(_, t)| t.eq_ignore_ascii_case(&tag)) {
            return problem(format!("`{other}` and `{name}` have the same tag (`{tag}`): one tag is one language, and one prefix in a URL"), variant.span());
        }
        languages.push((name, tag));
    }
    if languages.is_empty() {
        return problem(SHAPE, body.span());
    }
    let default = match default {
        Some(name) => name,
        None if languages.len() == 1 => languages[0].0.clone(),
        None => return problem("one language is marked as the site's default: #[locale(default)] En", ty.span()),
    };

    let all: String = languages.iter().map(|(v, _)| format!("{ty}::{v},")).collect();
    let tags: String = languages.iter().map(|(v, t)| format!("{ty}::{v} => {t:?},")).collect();
    let lower: String = languages.iter().map(|(v, t)| format!("{ty}::{v} => {:?},", t.to_ascii_lowercase())).collect();
    Ok(format!(
        r#"
impl ::hermet::SiteLocale for {ty} {{
    const __ID: &'static str = concat!(module_path!(), "::{ty}");
    fn __at(index: u8) -> Self {{ <Self as ::hermet::Locale>::ALL[index as usize] }}
}}
impl ::hermet::Locale for {ty} {{
    const ALL: &'static [Self] = &[{all}];
    const DEFAULT: Self = {ty}::{default};
    const PREFIX_ON_DEFAULT: bool = {prefix_on_default};
    fn tag(self) -> &'static str {{ match self {{ {tags} }} }}
    fn __lowercase_tag(self) -> &'static str {{ match self {{ {lower} }} }}
}}
impl {ty} {{
    /// Every language of the site, in the order of the enum. Not the languages one page exists in.
    pub const ALL: &'static [{ty}] = <{ty} as ::hermet::Locale>::ALL;
    /// The site's default language.
    pub const DEFAULT: {ty} = <{ty} as ::hermet::Locale>::DEFAULT;
    /// The BCP 47 tag (`pt-BR`): `<html lang>`, `hreflang`.
    pub fn tag(self) -> &'static str {{ ::hermet::Locale::tag(self) }}
    /// The first segment of this language's URLs (`pt-br`), or `None` for the default language without a prefix.
    pub fn prefix(self) -> ::core::option::Option<&'static str> {{ ::hermet::Locale::prefix(self) }}
    /// The direction the language is written in, for `dir` on `<html>`.
    pub fn dir(self) -> ::hermet::Dir {{ ::hermet::Locale::dir(self) }}
    /// The language of a tag from outside (a row, a queue's message).
    pub fn from_tag(tag: &str) -> ::core::option::Option<{ty}> {{ <{ty} as ::hermet::Locale>::from_tag(tag) }}
    /// A page's path without a language, checked: `{ty}::path("/articles/1")?`.
    pub fn path(path: &str) -> ::core::result::Result<::hermet::PagePath<{ty}>, ::hermet::PagePathRefused> {{ <{ty} as ::hermet::Locale>::path(path) }}
    /// The URL of a page in this language.
    pub fn url(self, path: &::hermet::PagePath<{ty}>) -> ::hermet::Url {{ ::hermet::Locale::url(self, path) }}
    /// The URL of a page in every language of the site, whether the page exists there or not.
    pub fn urls(path: &::hermet::PagePath<{ty}>) -> ::std::vec::Vec<({ty}, ::hermet::Url)> {{ <{ty} as ::hermet::Locale>::urls(path) }}
    /// The purges of a page in every language of the site: `deps.purge(&{ty}::purges(&path)).await?`.
    pub fn purges(path: &::hermet::PagePath<{ty}>) -> ::std::vec::Vec<::hermet::Purge> {{ <{ty} as ::hermet::Locale>::purges(path) }}
}}
"#
    ))
}
