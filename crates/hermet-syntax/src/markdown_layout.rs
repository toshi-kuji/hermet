//! The layout of the standard page of a folder of Markdown: `layout.html` at the folder's root, and Hermet's own
//! standard layout (Issue #347). The render program of static generation reads the file with the parser the site's
//! templates are read with, so where a value may stand and how it is escaped are the same rules.

use crate::css::{check_layout_style, light_styles, scope_file};
use crate::{
    check_comments, check_head_placement, check_scripts, data_islands, extract_scripts_mapped,
    find_tag, is_document, mask_html, parse_template_with_offsets, rfind_tag, Extracted, Part,
    SyntaxError,
};

/// A value of the page that is text: escaped where it is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value {
    Title,
    Description,
}

/// A layout, split into what is written as it is and where a value of the page goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Lit(String),
    /// `{title}` or `{description}` in the text of an element (text escaping)
    Text(Value),
    /// `{title}` or `{description}` in a quoted attribute value or in `<title>` (attribute escaping)
    Attr(Value),
    /// `{body}`: the converted Markdown
    Body,
    /// `{nav}`: the folder's list of pages
    Nav,
    /// `{pagination}`: the links to the pages before and after
    Pagination,
    /// The start of a path of the site in an attribute that takes a URL: where the base path goes ([`Part::BasePath`])
    BasePath,
    /// `{hermet:head}`
    Head,
    /// `{hermet:lang}` in `<html lang>`: the language tag of the page, on a site with languages
    Lang,
    /// `{hermet:dir}` in `<html dir>`: the direction of the page's language (`ltr`, `rtl`), on a site with languages
    Dir,
}

/// The values a layout has, for the messages.
pub const VALUES: &str = "{title}, {description}, {body}, {nav}, {pagination} and {hermet:head}";

/// A layout as it is read: where its values go, the CSS of its `<style>`, and its `<script>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// The file without its `<script>`, split at its values
    pub pieces: Vec<Piece>,
    /// The static `lang` attribute of the first `<html>` start tag, if written and non-empty (`None` when absent,
    /// empty, or a placeholder such as `{hermet:lang}`)
    pub lang: Option<String>,
    /// The CSS of the file's `<style>` elements, with the file's own classes renamed as they are in `pieces`. Empty for
    /// a layout without a `<style>`
    pub css: String,
    /// The file's own classes, as written, and the names of its `@keyframes`: for the check of the names against the
    /// site's ([`crate::css::name_problems`])
    pub classes: std::collections::BTreeSet<String>,
    pub keyframes: std::collections::BTreeSet<String>,
    /// The file's `<script>` elements as they were taken out of it ([`extract_scripts_mapped`]), for the reader of a
    /// Client Island's `<script>` (`client::Scripts::read_beside`, where a site is built): this function reads how
    /// the element is written, and not its JS or its attributes
    pub scripts: Extracted,
    /// The line of each `<script>` in the file, in the order of `scripts.scripts`
    pub script_lines: Vec<usize>,
}

/// Reads a layout. `rel` names the file among the files of the site (`content/blog/layout.html`): the names its own
/// classes get are made from it. Every problem found comes with its line (0 for a problem of the file as a whole).
///
/// - The file is read as a template of a site is: its comments, its tags and where a `{value}` may stand.
/// - It is a whole document: `<head>…</head>` and then `<body>`.
/// - A `<style>` is the CSS of the layout, read as the `<style>` of a template of a site is ([`scope_file`]): a class
///   it names is the file's own, renamed in the CSS and in the file's `class` attributes, and it must be in one of
///   them. Like the folder's `style.css`, it has no `url(…)` and no `@import` ([`check_layout_style`]). A `<style>`
///   inside a declarative Shadow DOM is not read: its hash would have to join the policy of the pages.
/// - A `<script>` is the JavaScript of the folder's pages (Issue #350), written as the `<script>` of a file under
///   `src/components/` is ([`check_scripts`]: an end tag, not inside `<template>`). It is taken out of the file and
///   returned as it is; what it may say is checked where the site is built, with the rules of a Client Island's.
/// - It has no placeholder of a Server Island (`data-island`).
/// - Its values are the ones of [`VALUES`]. `{body}` and `{hermet:head}` are there once each. `{body}`, `{nav}` and
///   `{pagination}` are HTML: they stand in the content of an element, not in an attribute and not in `<title>`.
///   No value is the URL of an attribute.
/// - A value stands where the page has it. A page ends at its last `</body>` (what follows is not written), so a value
///   after it would be left out of every page, and the build would still pass. `{body}`, `{nav}` and `{pagination}`
///   stand inside `<body>`.
pub fn parse(rel: &str, src: &str) -> Result<Layout, Vec<SyntaxError>> {
    parse_for(rel, src, false)
}

/// [`parse`], for a folder of Markdown on a site with languages: the layout can also write `{hermet:lang}` and
/// `{hermet:dir}` in `<html lang>` and `<html dir>`, the language of each page.
pub fn parse_in_languages(rel: &str, src: &str) -> Result<Layout, Vec<SyntaxError>> {
    parse_for(rel, src, true)
}

fn parse_for(rel: &str, src: &str, languages: bool) -> Result<Layout, Vec<SyntaxError>> {
    check_comments(src).map_err(|e| vec![e])?;
    check_scripts(src).map_err(|mut e| {
        e.msg = e.msg.replace("the component's file", "layout.html");
        vec![e]
    })?;
    // The <script> out of the file, as the build takes it out of a file under src/components/. The rest is read as
    // before, and a line found in it is said as the line of the file
    let scripts = extract_scripts_mapped(src);
    let script_lines = script_lines(src, scripts.scripts.len());
    let (pieces, lang, css, classes, keyframes) = parse_html(
        rel,
        &scripts.html,
        &|line| scripts.original_line(line),
        languages,
    )?;
    Ok(Layout {
        pieces,
        lang,
        css,
        classes,
        keyframes,
        scripts,
        script_lines,
    })
}

/// The line of each of the first `count` `<script>` start tags of `src`, outside comments, `<style>` and attribute values.
fn script_lines(src: &str, count: usize) -> Vec<usize> {
    let lower = mask_html(src, true, false).to_ascii_lowercase();
    let mut lines = Vec::with_capacity(count);
    let mut from = 0;
    while lines.len() < count {
        let Some(at) = find_tag(&lower, "<script", from) else {
            break;
        };
        lines.push(src[..at].matches('\n').count() + 1);
        from = at + 1;
    }
    lines
}

type Read = (
    Vec<Piece>,
    Option<String>,
    String,
    std::collections::BTreeSet<String>,
    std::collections::BTreeSet<String>,
);

/// The static `lang` attribute of the first `<html>` start tag outside comments, `<script>`, `<style>` and
/// `<template>`, trimmed of whitespace. `None` when absent, empty, or containing a placeholder (such as `{hermet:lang}`).
fn html_lang(parts: &[Part]) -> Option<String> {
    const MARK: char = '\u{E001}';
    let mut text = String::new();
    for part in parts {
        match part {
            Part::Lit(s) => text.push_str(s),
            Part::PageLang
            | Part::PageDir
            | Part::Text(_)
            | Part::Attr(_)
            | Part::Url(_)
            | Part::SrcsetUrl(_)
            | Part::Srcset(_) => text.push(MARK),
            Part::Head | Part::LangField | Part::BasePath => {}
        }
    }
    let masked = mask_html(&text, false, true);
    let lower = masked.to_ascii_lowercase();
    let at = find_tag(&lower, "<html", 0)?;
    let tag = crate::html::start_tag(&lower, at)?;
    let (from, to) = tag.attr("lang")?.value?;
    let value = masked[from..to].trim();
    if value.is_empty() || value.contains(MARK) {
        return None;
    }
    Some(value.to_string())
}

/// [`parse`] for a file without `<script>`: the pieces, the CSS, the file's own classes and its `@keyframes`.
/// `file_line` gives the line in the file as it was written for a line of `src` (not 0, the file as a whole): every
/// line said, in a problem or in its message, is one of the file.
fn parse_html(
    rel: &str,
    src: &str,
    file_line: &dyn Fn(usize) -> usize,
    languages: bool,
) -> Result<Read, Vec<SyntaxError>> {
    let in_file = |mut e: SyntaxError| {
        e.line = file_line(e.line);
        e
    };
    let mut problems = Vec::new();
    // What the folder's style.css cannot have, a <style> here cannot have either, with the line in this file
    for (css, first) in light_styles(src).map_err(|e| vec![in_file(e)])? {
        if let Err(why) = check_layout_style(&css) {
            let (line, why) = why
                .strip_prefix("line ")
                .and_then(|rest| rest.split_once(": "))
                .and_then(|(n, why)| Some((n.parse::<usize>().ok()?, why)))
                .map_or((first, why.as_str()), |(n, why)| (first + n - 1, why));
            problems.push(SyntaxError {
                line: file_line(line),
                msg: why.to_string(),
            });
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    // The CSS out of the HTML, and the file's own classes renamed in both. A removed <style> leaves its line breaks, so
    // the lines below are the lines of the file
    let scoped = scope_file(rel, src).map_err(|mut e| {
        // The classes of {nav}, {pagination} and the content are not in this file: a rule for one of them is the
        // likely way to get here
        if e.msg.starts_with("the CSS class .") {
            e.msg.push_str(". The classes of {nav}, {pagination} and the content (md-nav, md-pagination, footnotes) are not of this file: write their rules in the folder's style.css");
        }
        vec![in_file(e)]
    })?;
    if !scoped.inline_styles.is_empty() {
        let at = src.to_ascii_lowercase().find("shadowrootmode").unwrap_or(0);
        return Err(vec![SyntaxError { line: file_line(src[..at].matches('\n').count() + 1), msg: "a <style> inside a declarative Shadow DOM (<template shadowrootmode>) is not read in layout.html: the policy of the pages would not allow it".to_string() }]);
    }
    let (css, classes, keyframes) = (scoped.css, scoped.classes, scoped.keyframes);
    let src = scoped.html.as_str();
    let line = |at: usize| file_line(src[..at.min(src.len())].matches('\n').count() + 1);
    let lower = mask_html(src, true, false).to_ascii_lowercase();
    let (parts, offsets) = parse_template_with_offsets(src).map_err(|e| vec![in_file(e)])?;
    let lang = html_lang(&parts);
    if let Some(name) = data_islands(src).first() {
        let at = name.as_ptr() as usize - src.as_ptr() as usize;
        problems.push(SyntaxError { line: line(at), msg: format!("data-island=\"{name}\" is a Server Island's placeholder, and a page generated at build time has none") });
    }

    let in_title = |at: usize| {
        let before = &lower[..at];
        match (before.rfind("<title"), before.rfind("</title")) {
            (Some(open), Some(close)) => open > close,
            (Some(_), None) => true,
            _ => false,
        }
    };
    // Where <body> starts (after </head>) and where the page ends: a rendered page is cut at its last </body>
    // (postprocess_rendered_html), found the same way here
    let body_open = find_tag(&lower, "<head", 0)
        .and_then(|open| find_tag(&lower, "</head", open))
        .and_then(|close| find_tag(&lower, "<body", close));
    let body_close = rfind_tag(&lower, "</body");
    let mut pieces = Vec::new();
    let (mut bodies, mut heads): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    let mut offsets = offsets.into_iter();
    for part in parts {
        let at = if matches!(part, Part::Lit(_)) {
            0
        } else {
            offsets.next().unwrap_or(0)
        };
        let mut problem = |msg: String| {
            problems.push(SyntaxError {
                line: line(at),
                msg,
            })
        };
        // {hermet:head} has its own check of its place, below
        if let Part::Text(name)
        | Part::Attr(name)
        | Part::Url(name)
        | Part::SrcsetUrl(name)
        | Part::Srcset(name) = &part
        {
            let known = matches!(
                name.as_str(),
                "title" | "description" | "body" | "nav" | "pagination"
            );
            let misplaced = if known && body_close.is_some_and(|close| at > close) {
                Some(format!("{{{name}}} is after </body>, and a page ends at </body>: the value would be in no page. Write it before </body>"))
            } else if matches!(part, Part::Text(_))
                && matches!(name.as_str(), "body" | "nav" | "pagination")
                && body_open.is_some_and(|open| at < open)
            {
                Some(format!("{{{name}}} is before <body>: it is HTML of the page's content. Write it between <body> and </body>"))
            } else {
                None
            };
            if let Some(msg) = misplaced {
                // A {body} in the wrong place is written: the message is about its place, and not that it is missing
                if name == "body" {
                    bodies.push(line(at));
                }
                problem(msg);
                continue;
            }
        }
        match part {
            Part::Lit(text) => pieces.push(Piece::Lit(text)),
            Part::BasePath => pieces.push(Piece::BasePath),
            Part::Head => {
                heads.push(line(at));
                pieces.push(Piece::Head);
            }
            // On a site with languages, each page of the folder is in the language of its folder (en/, ja/)
            Part::PageLang if languages => pieces.push(Piece::Lang),
            Part::PageDir if languages => pieces.push(Piece::Dir),
            Part::PageLang | Part::PageDir => problem("{hermet:lang} and {hermet:dir} are values of layout.html on a site with languages (App::locales) only: write the language of the folder's pages (lang=\"en\")".to_string()),
            Part::LangField => problem("{hermet:lang-field} is not a value of layout.html: write a form in the language of its page in a template of the site, which a page function of the site's own puts the page in".to_string()),
            Part::Text(name) => match name.as_str() {
                "title" => pieces.push(Piece::Text(Value::Title)),
                "description" => pieces.push(Piece::Text(Value::Description)),
                "body" => {
                    bodies.push(line(at));
                    pieces.push(Piece::Body);
                }
                "nav" => pieces.push(Piece::Nav),
                "pagination" => pieces.push(Piece::Pagination),
                _ => problem(format!("{{{name}}} is not a value of layout.html. Its values are {VALUES}")),
            },
            Part::Attr(name) => match name.as_str() {
                "title" => pieces.push(Piece::Attr(Value::Title)),
                "description" => pieces.push(Piece::Attr(Value::Description)),
                // The parser reads the content of <title> as it reads an attribute value: text, escaped the same way
                "body" | "nav" | "pagination" if in_title(at) => problem(format!("{{{name}}} is HTML, and <title> holds text: write it in the content of an element in <body>")),
                "body" | "nav" | "pagination" => problem(format!("{{{name}}} is HTML, and cannot be the value of an attribute: write it in the content of an element")),
                _ => problem(format!("{{{name}}} is not a value of layout.html. Its values are {VALUES}")),
            },
            Part::Url(name) | Part::SrcsetUrl(name) | Part::Srcset(name) => match name.as_str() {
                "title" | "description" | "body" | "nav" | "pagination" => problem(format!("{{{name}}} cannot be the URL of an attribute: no value of layout.html is a URL")),
                _ => problem(format!("{{{name}}} is not a value of layout.html. Its values are {VALUES}")),
            },
        }
    }
    for (name, found, why) in [
        ("{body}", &bodies, "the converted Markdown goes there"),
        ("{hermet:head}", &heads, "the CSS of the pages goes there"),
    ] {
        match found.as_slice() {
            [] => problems.push(SyntaxError {
                line: 0,
                msg: format!("{name} is missing: write it once ({why})"),
            }),
            [_] => {}
            [first, more @ ..] => problems.extend(more.iter().map(|l| SyntaxError {
                line: *l,
                msg: format!("{name} is already at line {first}: write it once"),
            })),
        }
    }
    if !is_document(src) {
        problems.push(SyntaxError {
            line: 0,
            msg: "layout.html is a whole document: <head>…</head> and then <body>".to_string(),
        });
    } else if heads.len() == 1 {
        // Where {hermet:head} stands, checked as it is in every rendered page, with a text in its place: a site without
        // CSS has an empty head, and the check of the pages would then pass whatever the place
        const MARK: &str = "<meta name=\"hermet-head\">";
        let probe: String = pieces
            .iter()
            .map(|piece| match piece {
                Piece::Lit(text) => text.as_str(),
                Piece::Head => MARK,
                _ => "",
            })
            .collect();
        if let Err(why) = check_head_placement(&probe, MARK) {
            problems.push(SyntaxError {
                line: heads[0],
                msg: why,
            });
        }
    }
    if problems.is_empty() {
        Ok((pieces, lang, css, classes, keyframes))
    } else {
        problems.sort_by_key(|p| p.line);
        Err(problems)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = "<!doctype html>\n<html lang=\"en\">\n<head>\n<title>{title} | Site</title>\n<meta name=\"description\" content=\"{description}\">\n{hermet:head}\n</head>\n<body>\n{nav}\n<main>{body}</main>\n{pagination}\n</body>\n</html>\n";

    const REL: &str = "content/layout.html";

    fn problems(src: &str) -> Vec<(usize, String)> {
        parse(REL, src)
            .unwrap_err()
            .into_iter()
            .map(|e| (e.line, e.msg))
            .collect()
    }

    #[test]
    fn the_language_of_the_page_is_a_value_on_a_site_with_languages_only() {
        let src = OK.replacen(
            "<html lang=\"en\">",
            "<html lang=\"{hermet:lang}\" dir=\"{hermet:dir}\">",
            1,
        );
        let parsed = parse_in_languages(REL, &src).unwrap();
        assert_eq!(parsed.lang, None);
        let pieces = parsed.pieces;
        assert_eq!(
            pieces
                .iter()
                .filter(|p| matches!(p, Piece::Lang | Piece::Dir))
                .count(),
            2
        );
        assert!(
            matches!(pieces[1], Piece::Lang) && matches!(pieces[3], Piece::Dir),
            "{pieces:?}"
        );
        let refused = parse(REL, &src).unwrap_err();
        assert_eq!(refused.len(), 2);
        assert!(refused.iter().all(|e| e.line == 2 && e.msg.starts_with("{hermet:lang} and {hermet:dir} are values of layout.html on a site with languages (App::locales) only")), "{refused:?}");
        // Only in <html lang> and <html dir>, as in a template of the site
        assert!(parse_in_languages(
            REL,
            &OK.replacen("<main>", "<main lang=\"{hermet:lang}\">", 1)
        )
        .is_err());
    }

    #[test]
    fn html_lang_attribute_is_extracted() {
        assert_eq!(parse(REL, OK).unwrap().lang.as_deref(), Some("en"));
        assert_eq!(
            parse(
                REL,
                &OK.replacen("<html lang=\"en\">", "<html lang=\"ja\">", 1)
            )
            .unwrap()
            .lang
            .as_deref(),
            Some("ja")
        );
        assert_eq!(
            parse(
                REL,
                &OK.replacen("<html lang=\"en\">", "<HTML LANG=\" en-GB \">", 1)
            )
            .unwrap()
            .lang
            .as_deref(),
            Some("en-GB")
        );
        assert_eq!(
            parse(
                REL,
                &OK.replacen(
                    "<html lang=\"en\">",
                    "<!-- <html lang=\"fr\"> --><html lang=\"ja\">",
                    1
                )
            )
            .unwrap()
            .lang
            .as_deref(),
            Some("ja")
        );
        assert_eq!(
            parse(REL, &OK.replacen("<html lang=\"en\">", "<html>", 1))
                .unwrap()
                .lang,
            None
        );
        assert_eq!(
            parse(
                REL,
                &OK.replacen("<html lang=\"en\">", "<html lang=\"\">", 1)
            )
            .unwrap()
            .lang,
            None
        );
        assert_eq!(
            parse(
                REL,
                &OK.replacen("<html lang=\"en\">", "<html lang=\"   \">", 1)
            )
            .unwrap()
            .lang,
            None
        );
    }

    #[test]
    fn a_layout_is_split_at_its_values() {
        let Layout { pieces, css, .. } = parse(REL, OK).unwrap();
        assert!(css.is_empty());
        let values: Vec<&Piece> = pieces
            .iter()
            .filter(|p| !matches!(p, Piece::Lit(_)))
            .collect();
        assert_eq!(
            values,
            [
                &Piece::Attr(Value::Title),
                &Piece::Attr(Value::Description),
                &Piece::Head,
                &Piece::Nav,
                &Piece::Body,
                &Piece::Pagination
            ]
        );
        // {nav} and {pagination} are optional, and a value can be written again; a comment is not read
        let small = "<html><head><title>{title}</title>{hermet:head}</head><body><!-- {other} --><h1>{title}</h1>{body}</body></html>";
        assert_eq!(
            parse(REL, small)
                .unwrap()
                .pieces
                .iter()
                .filter(|p| matches!(p, Piece::Text(Value::Title) | Piece::Attr(Value::Title)))
                .count(),
            2
        );
    }

    /// A <style> is the layout's CSS, read as the <style> of a template of a site is: out of the HTML, with the file's
    /// own classes renamed in the CSS and in the class attributes.
    #[test]
    fn the_style_of_a_layout_is_scoped_as_a_template_s_is() {
        let styled = OK.replacen(
            "<main>{body}</main>",
            "<main class=\"article wide\">{body}</main>",
            1,
        )
            + "\n<style>\n.article { max-width: 48rem }\n.article h1 { color: blue }\n</style>\n";
        let Layout { pieces, css, classes, keyframes, .. } = parse(REL, &styled.replacen(".article h1 { color: blue }", ".article h1 { color: blue; animation: fade 1s }\n@keyframes fade { from { opacity: 0 } }", 1)).unwrap();
        // The names the check against the site's CSS needs: the class as written, and the @keyframes (not renamed)
        assert_eq!(
            (
                classes.iter().map(String::as_str).collect::<Vec<_>>(),
                keyframes.iter().map(String::as_str).collect::<Vec<_>>()
            ),
            (vec!["article"], vec!["fade"])
        );
        assert!(css.contains("@keyframes fade"), "{css}");
        let name = crate::css::local_class_name(REL, "article");
        assert!(name.starts_with("article_") && name.len() == "article_".len() + 6);
        assert!(
            css.contains(&format!(".{name}"))
                && css.contains(&format!(".{name} h1"))
                && !css.contains(".article "),
            "{css}"
        );
        let html: String = pieces
            .iter()
            .filter_map(|p| {
                if let Piece::Lit(text) = p {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .collect();
        // The class the CSS names is renamed, the other is as written, and no <style> is left in the HTML
        assert!(
            html.contains(&format!("<main class=\"{name} wide\">")) && !html.contains("<style"),
            "{html}"
        );
        // The same file under another name gets other names: two folders can each have a .article
        assert_ne!(parse("content/blog/layout.html", &styled).unwrap().css, css);
        // A <style> in <head> is read the same way, and the lines of what follows it are the lines of the file
        let in_head = styled.replacen(
            "{hermet:head}\n",
            "{hermet:head}\n<style>\n.wide { margin: 0 }\n</style>\n",
            1,
        );
        assert!(parse(REL, &in_head).unwrap().css.contains(".wide_"));
        assert_eq!(
            problems(&in_head.replacen("{pagination}", "{sidebar}", 1))[0].0,
            14
        );

        // A class no class attribute of the file has: the message of the site's templates, and where such a rule goes
        let other = problems(&(OK.to_string() + "<style>\n.md-nav a { color: red }\n</style>\n"));
        assert!(
            other.len() == 1
                && other[0].1.starts_with(
                    "the CSS class .md-nav does not appear in any class attribute in this file"
                )
                && other[0]
                    .1
                    .ends_with("write their rules in the folder's style.css"),
            "{other:?}"
        );
        // What style.css cannot have, with the line in the file
        let url = problems(
            &(OK.to_string()
                + "<style>\nbody { margin: 0 }\nbody { background: url(/a.png) }\n</style>\n"),
        );
        assert_eq!(url, [(16, "url(…) is not allowed in the <style> of layout.html. Name a font or an image in src/global.css, which reads it from assets/".to_string())]);
        let import = problems(&(OK.to_string() + "<style>@import \"a.css\";</style>\n"));
        assert_eq!(import, [(14, "@import is not allowed (it is invalid inside @layer and would be silently ignored)".to_string())]);
        // CSS the parser of the site's CSS does not read, and a <style> of a declarative Shadow DOM
        assert!(!problems(&(OK.to_string() + "<style>\n.a { color: red\n</style>\n")).is_empty());
        let shadow = problems(&OK.replacen("{nav}", "<x-a><template shadowrootmode=\"open\"><style>p { margin: 0 }</style><slot></slot></template></x-a>", 1));
        assert!(
            shadow.len() == 1
                && shadow[0].0 == 9
                && shadow[0]
                    .1
                    .starts_with("a <style> inside a declarative Shadow DOM"),
            "{shadow:?}"
        );
    }

    #[test]
    fn what_a_layout_cannot_hold_comes_with_its_line() {
        let with = |from: &str, to: &str| OK.replacen(from, to, 1);
        let unknown = problems(&with("{nav}", "{sidebar}"));
        assert_eq!(unknown.len(), 1);
        assert_eq!(unknown[0].0, 9);
        assert!(
            unknown[0]
                .1
                .starts_with("{sidebar} is not a value of layout.html. Its values are {title}"),
            "{unknown:?}"
        );
        assert_eq!(
            problems(&with("{body}", "")),
            [(
                0,
                "{body} is missing: write it once (the converted Markdown goes there)".to_string()
            )]
        );
        assert_eq!(
            problems(&with("{hermet:head}\n", "")),
            [(
                0,
                "{hermet:head} is missing: write it once (the CSS of the pages goes there)"
                    .to_string()
            )]
        );
        assert_eq!(
            problems(&with("{pagination}", "{body}")),
            [(
                11,
                "{body} is already at line 10: write it once".to_string()
            )]
        );
        assert_eq!(
            problems(&with("{nav}", "{hermet:head}")),
            [(
                9,
                "{hermet:head} is already at line 6: write it once".to_string()
            )]
        );
        // HTML in an attribute or in <title>, and a value as a URL
        assert!(
            problems(&with("content=\"{description}\"", "content=\"{body}\""))[0]
                .1
                .starts_with("{body} is HTML, and cannot be the value of an attribute")
        );
        assert_eq!(problems(&with("{title} | Site", "{nav}"))[0], (4, "{nav} is HTML, and <title> holds text: write it in the content of an element in <body>".to_string()));
        assert_eq!(
            problems(&with("{nav}", "<a href=\"{title}\">x</a>"))[0],
            (
                9,
                "{title} cannot be the URL of an attribute: no value of layout.html is a URL"
                    .to_string()
            )
        );
        // A Server Island's placeholder
        assert!(
            problems(&with("{nav}", "<div data-island=\"cart\"></div>"))[0]
                .1
                .starts_with("data-island=\"cart\" is a Server Island's placeholder")
        );
        // A fragment, and {hermet:head} outside <head>
        assert_eq!(
            problems("<main>{body}</main>{hermet:head}"),
            [(
                0,
                "layout.html is a whole document: <head>…</head> and then <body>".to_string()
            )]
        );
        let outside = problems(&with(
            "{hermet:head}\n</head>\n<body>",
            "</head>\n<body>{hermet:head}",
        ));
        assert_eq!(
            outside,
            [(
                7,
                "{hermet:head} is outside <head>. Write it inside <head>".to_string()
            )]
        );
        // A value after </body> would be in no page: a page ends there. And the HTML values stand inside <body>
        for (line, value) in [
            ("<main>{body}</main>\n", "{body}"),
            ("{nav}\n", "{nav}"),
            ("{pagination}\n", "{pagination}"),
        ] {
            let after =
                OK.replacen(line, "", 1)
                    .replacen("</body>\n", &format!("</body>\n{value}\n"), 1);
            assert_eq!(problems(&after), [(12, format!("{value} is after </body>, and a page ends at </body>: the value would be in no page. Write it before </body>"))], "{value}");
        }
        assert_eq!(problems(&with("</html>", "<p>{title}</p></html>")), [(13, "{title} is after </body>, and a page ends at </body>: the value would be in no page. Write it before </body>".to_string())]);
        assert_eq!(problems(&with("{hermet:head}\n", "{hermet:head}\n{nav}\n").replacen("<body>\n{nav}\n", "<body>\n", 1)), [(7, "{nav} is before <body>: it is HTML of the page's content. Write it between <body> and </body>".to_string())]);
        // </body> in a comment or in an attribute value is not the page's end, and the last </body> is
        assert!(parse(
            REL,
            &with("<body>", "<body><!-- </body> --><p title=\"</body>\">x</p>")
        )
        .is_ok());
        // What the parser of the site's templates refuses is refused here, with its message
        assert!(problems(&with("{nav}", "<p class={title}>x</p>")).len() == 1);
    }

    /// A `<script>` is the JS of the folder's pages (Issue #350): it is not in what the pages are written from, and it
    /// is returned as it was written, with its attributes and its line.
    #[test]
    fn a_script_is_taken_out_and_returned_as_it_is() {
        let js = "\ncustomElements.define(\"x-toc\", class extends HTMLElement {});\n";
        let src = OK.replacen(
            "{pagination}\n",
            &format!("{{pagination}}\n<script for=\"x-toc\" load=\"visible\">{js}</script>\n"),
            1,
        );
        let layout = parse(REL, &src).unwrap();
        assert_eq!(layout.scripts.scripts, [js]);
        assert_eq!(
            layout.scripts.attrs,
            [vec![
                ("for".to_string(), Some("x-toc".to_string())),
                ("load".to_string(), Some("visible".to_string()))
            ]]
        );
        assert_eq!(layout.script_lines, [12]);
        // The pages are written from the file without it: the pieces are the ones of the file that never had it, but
        // for the line break that followed it
        let lit = |layout: &Layout| {
            layout
                .pieces
                .iter()
                .filter_map(|piece| {
                    if let Piece::Lit(text) = piece {
                        Some(text.as_str())
                    } else {
                        None
                    }
                })
                .collect::<String>()
        };
        assert!(
            !lit(&layout).contains("<script") && !lit(&layout).contains("x-toc"),
            "{}",
            lit(&layout)
        );
        assert_eq!(
            lit(&layout),
            lit(&parse(REL, OK).unwrap()).replacen("\n</body>", "\n\n</body>", 1)
        );
        // A file without one: nothing
        let none = parse(REL, OK).unwrap();
        assert!(none.scripts.scripts.is_empty() && none.script_lines.is_empty());
        // Every <script> is returned: that a file has one only is a rule of the reader of the JS, as it is for a Client Island
        let two = parse(REL, &src.replacen("{nav}", "<script>one()</script>", 1)).unwrap();
        assert_eq!(
            (two.scripts.scripts.len(), two.script_lines.as_slice()),
            (2, &[9, 12][..])
        );
        // "<script" in an attribute value is not one, and in a comment it is refused as it is in every template
        let text = parse(REL, &OK.replacen("{nav}", "<p title=\"<script>\">x</p>", 1)).unwrap();
        assert!(text.scripts.scripts.is_empty() && text.script_lines.is_empty());
        assert!(
            problems(&OK.replacen("{nav}", "<!-- <script>a()</script> -->", 1))[0]
                .1
                .starts_with("<script> is not allowed inside an HTML comment")
        );

        // A problem after the <script> comes with its line in the file, not in the file without the <script>
        let before = OK.replacen("<body>\n", &format!("<body>\n<script>{js}</script>\n"), 1);
        assert_eq!(
            problems(&before.replacen("{pagination}", "{sidebar}", 1))[0].0,
            14
        );
        assert_eq!(
            problems(&before.replacen("{pagination}", "{body}", 1)),
            [(
                14,
                "{body} is already at line 13: write it once".to_string()
            )]
        );
        // How a <script> is written, as in a file under src/components/
        let inside =
            problems(&OK.replacen("{nav}", "<template><script>a()</script></template>", 1));
        assert_eq!(inside, [(9, "<script> is not allowed inside <template> (it would escape extraction and the build checks). Write it at the top level of layout.html".to_string())]);
        assert!(problems(&OK.replacen("{nav}", "<script>a()", 1))[0]
            .1
            .starts_with("<script> has no end tag"));
        assert!(
            problems(&OK.replacen("{nav}", "<script src=\"/a.js\"/>", 1))[0]
                .1
                .starts_with("<script/> is not allowed")
        );
    }
}
