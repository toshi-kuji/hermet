//! The layout of the standard page of a folder of Markdown: `layout.html` at the folder's root, and Hermet's own
//! standard layout (Issue #347). The render program of static generation reads the file with the parser the site's
//! templates are read with, so where a value may stand and how it is escaped are the same rules.

use crate::{check_comments, check_head_placement, data_islands, find_tag, is_document, mask_html, parse_template_with_offsets, Part, SyntaxError};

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
    /// `{hermet:head}`
    Head,
}

/// The values a layout has, for the messages.
pub const VALUES: &str = "{title}, {description}, {body}, {nav}, {pagination} and {hermet:head}";

/// Reads a layout. Every problem found comes with its line (0 for a problem of the file as a whole).
///
/// - The file is read as a template of a site is: its comments, its tags and where a `{value}` may stand.
/// - It is a whole document: `<head>…</head>` and then `<body>`.
/// - It has no `<script>` and no `<style>`, and no placeholder of a Server Island (`data-island`).
/// - Its values are the ones of [`VALUES`]. `{body}` and `{hermet:head}` are there once each. `{body}`, `{nav}` and
///   `{pagination}` are HTML: they stand in the content of an element, not in an attribute and not in `<title>`.
///   No value is the URL of an attribute.
pub fn parse(src: &str) -> Result<Vec<Piece>, Vec<SyntaxError>> {
    let line = |at: usize| src[..at.min(src.len())].matches('\n').count() + 1;
    check_comments(src).map_err(|e| vec![e])?;
    let mut problems = Vec::new();
    let lower = mask_html(src, true, false).to_ascii_lowercase();
    for (name, instead) in [
        ("script", "a layout has no JavaScript: a site that needs it passes a page function of its own to App::markdown"),
        ("style", "put the CSS in style.css, next to layout.html"),
    ] {
        if let Some(at) = find_tag(&lower, &format!("<{name}"), 0) {
            problems.push(SyntaxError { line: line(at), msg: format!("<{name}> is not allowed in layout.html ({instead})") });
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let (parts, offsets) = parse_template_with_offsets(src).map_err(|e| vec![e])?;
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
    let mut pieces = Vec::new();
    let (mut bodies, mut heads): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    let mut offsets = offsets.into_iter();
    for part in parts {
        let at = if matches!(part, Part::Lit(_)) { 0 } else { offsets.next().unwrap_or(0) };
        let mut problem = |msg: String| problems.push(SyntaxError { line: line(at), msg });
        match part {
            Part::Lit(text) => pieces.push(Piece::Lit(text)),
            Part::Head => {
                heads.push(line(at));
                pieces.push(Piece::Head);
            }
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
            Part::Url(name) => match name.as_str() {
                "title" | "description" | "body" | "nav" | "pagination" => problem(format!("{{{name}}} cannot be the URL of an attribute: no value of layout.html is a URL")),
                _ => problem(format!("{{{name}}} is not a value of layout.html. Its values are {VALUES}")),
            },
        }
    }
    for (name, found, why) in [("{body}", &bodies, "the converted Markdown goes there"), ("{hermet:head}", &heads, "the CSS of the pages goes there")] {
        match found.as_slice() {
            [] => problems.push(SyntaxError { line: 0, msg: format!("{name} is missing: write it once ({why})") }),
            [_] => {}
            [first, more @ ..] => problems.extend(more.iter().map(|l| SyntaxError { line: *l, msg: format!("{name} is already at line {first}: write it once") })),
        }
    }
    if !is_document(src) {
        problems.push(SyntaxError { line: 0, msg: "layout.html is a whole document: <head>…</head> and then <body>".to_string() });
    } else if heads.len() == 1 {
        // Where {hermet:head} stands, checked as it is in every rendered page, with a text in its place: a site without
        // CSS has an empty head, and the check of the pages would then pass whatever the place
        const MARK: &str = "<meta name=\"hermet-head\">";
        let probe: String = pieces.iter().map(|piece| match piece {
            Piece::Lit(text) => text.as_str(),
            Piece::Head => MARK,
            _ => "",
        }).collect();
        if let Err(why) = check_head_placement(&probe, MARK) {
            problems.push(SyntaxError { line: heads[0], msg: why });
        }
    }
    if problems.is_empty() {
        Ok(pieces)
    } else {
        problems.sort_by_key(|p| p.line);
        Err(problems)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = "<!doctype html>\n<html lang=\"en\">\n<head>\n<title>{title} | Site</title>\n<meta name=\"description\" content=\"{description}\">\n{hermet:head}\n</head>\n<body>\n{nav}\n<main>{body}</main>\n{pagination}\n</body>\n</html>\n";

    fn problems(src: &str) -> Vec<(usize, String)> {
        parse(src).unwrap_err().into_iter().map(|e| (e.line, e.msg)).collect()
    }

    #[test]
    fn a_layout_is_split_at_its_values() {
        let pieces = parse(OK).unwrap();
        let values: Vec<&Piece> = pieces.iter().filter(|p| !matches!(p, Piece::Lit(_))).collect();
        assert_eq!(values, [&Piece::Attr(Value::Title), &Piece::Attr(Value::Description), &Piece::Head, &Piece::Nav, &Piece::Body, &Piece::Pagination]);
        // {nav} and {pagination} are optional, and a value can be written again; a comment is not read
        let small = "<html><head><title>{title}</title>{hermet:head}</head><body><!-- {other} --><h1>{title}</h1>{body}</body></html>";
        assert_eq!(parse(small).unwrap().iter().filter(|p| matches!(p, Piece::Text(Value::Title) | Piece::Attr(Value::Title))).count(), 2);
    }

    #[test]
    fn what_a_layout_cannot_hold_comes_with_its_line() {
        let with = |from: &str, to: &str| OK.replacen(from, to, 1);
        let unknown = problems(&with("{nav}", "{sidebar}"));
        assert_eq!(unknown.len(), 1);
        assert_eq!(unknown[0].0, 9);
        assert!(unknown[0].1.starts_with("{sidebar} is not a value of layout.html. Its values are {title}"), "{unknown:?}");
        assert_eq!(problems(&with("{body}", "")), [(0, "{body} is missing: write it once (the converted Markdown goes there)".to_string())]);
        assert_eq!(problems(&with("{hermet:head}\n", "")), [(0, "{hermet:head} is missing: write it once (the CSS of the pages goes there)".to_string())]);
        assert_eq!(problems(&with("{pagination}", "{body}")), [(11, "{body} is already at line 10: write it once".to_string())]);
        assert_eq!(problems(&with("{nav}", "{hermet:head}")), [(9, "{hermet:head} is already at line 6: write it once".to_string())]);
        // HTML in an attribute or in <title>, and a value as a URL
        assert!(problems(&with("content=\"{description}\"", "content=\"{body}\""))[0].1.starts_with("{body} is HTML, and cannot be the value of an attribute"));
        assert_eq!(problems(&with("{title} | Site", "{nav}"))[0], (4, "{nav} is HTML, and <title> holds text: write it in the content of an element in <body>".to_string()));
        assert_eq!(problems(&with("{nav}", "<a href=\"{title}\">x</a>"))[0], (9, "{title} cannot be the URL of an attribute: no value of layout.html is a URL".to_string()));
        // <script>, <style> and a Server Island's placeholder
        let script = problems(&with("{nav}", "<script>let a = 1;</script>"));
        assert!(script[0].0 == 9 && script[0].1.starts_with("<script> is not allowed in layout.html"), "{script:?}");
        let style = problems(&with("{hermet:head}", "{hermet:head}<style>p { margin: 0 }</style>"));
        assert!(style[0].0 == 6 && style[0].1.starts_with("<style> is not allowed in layout.html (put the CSS in style.css"), "{style:?}");
        assert!(problems(&with("{nav}", "<div data-island=\"cart\"></div>"))[0].1.starts_with("data-island=\"cart\" is a Server Island's placeholder"));
        // A fragment, and {hermet:head} outside <head>
        assert_eq!(problems("<main>{body}</main>{hermet:head}"), [(0, "layout.html is a whole document: <head>…</head> and then <body>".to_string())]);
        let outside = problems(&with("{hermet:head}\n</head>\n<body>", "</head>\n<body>{hermet:head}"));
        assert_eq!(outside, [(7, "{hermet:head} is outside <head>. Write it inside <head>".to_string())]);
        // What the parser of the site's templates refuses is refused here, with its message
        assert!(problems(&with("{nav}", "<p class={title}>x</p>")).len() == 1);
    }
}
