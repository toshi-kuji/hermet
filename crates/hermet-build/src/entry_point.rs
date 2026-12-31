//! The entry point of the Shared Renderer in a site's code, under its old name (Issue #318).
//!
//! Until Hermet 0.13.0 the entry point was `Renderer`, and the function it called was `hermet::renderer`. Since then it is
//! `SharedRenderer`, and `hermet::shared_renderer`. There is no alias: the Gate and Hermet's configuration name the new
//! one, so a site that still has the old one stops here, with the lines to change, and not with an error of `workerd` that
//! names no file. `hermet update` makes the same edits in a file that `hermet new` wrote and nobody changed.

use std::{
    fs,
    ops::Range,
    path::{Path, PathBuf},
};

/// One edit of the move to the new name: `from` at `span` becomes `to`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// The line in the file, from 1
    pub line: usize,
    /// The bytes of `from` in the file
    pub span: Range<usize>,
    pub from: String,
    pub to: &'static str,
}

impl Edit {
    /// The edit in words, without its line.
    pub fn text(&self) -> String {
        format!("{} -> {}", self.from, self.to)
    }
}

/// The edits that move `source` (one Rust file) to the new name, in the order of the file. Empty when it does not have the
/// old entry point: an attribute `#[event(fetch, entrypoint = "Renderer")]`. Comments and the text of string literals are
/// not code, and an `entrypoint = "Renderer"` outside such an attribute is the site's own.
pub fn edits(source: &str) -> Vec<Edit> {
    let tokens = tokens(source);
    let is = |at: usize, text: &str| {
        tokens
            .get(at)
            .is_some_and(|span| &source[span.clone()] == text)
    };
    let word = |at: usize| {
        tokens
            .get(at)
            .is_some_and(|span| source[span.clone()].starts_with(is_name))
    };
    let edit = |first: usize, last: usize, to: &'static str| {
        let span = tokens[first].start..tokens[last].end;
        Edit {
            line: source[..span.start].matches('\n').count() + 1,
            from: source[span.clone()].to_string(),
            span,
            to,
        }
    };
    // The token after the bracket that closes the one at `open`
    let after = |open: usize| {
        let mut depth = 0usize;
        for at in open..tokens.len() {
            match &source[tokens[at].clone()] {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                _ => {}
            }
            if depth == 0 {
                return at + 1;
            }
        }
        tokens.len()
    };

    let mut edits = Vec::new();
    for start in (0..tokens.len()).filter(|at| is(*at, "#") && is(at + 1, "[")) {
        let end = after(start + 1);
        // event(…) anywhere in the attribute: as worker::event, or in a cfg_attr
        let Some(event) = (start + 2..end).find(|at| is(*at, "event") && is(at + 1, "(")) else {
            continue;
        };
        let arguments = event + 2..after(event + 1).saturating_sub(1);
        let Some(name) = arguments
            .clone()
            .find(|at| is(*at, "entrypoint") && is(at + 1, "=") && is(at + 2, "\"Renderer\""))
        else {
            continue;
        };
        if !arguments.clone().any(|at| is(at, "fetch")) {
            continue;
        }
        edits.push(edit(name + 2, name + 2, "\"SharedRenderer\""));
        // The function the attribute is on, after its other attributes and `pub`, `async` and the like. Renamed when it has
        // the name hermet new gave it: any other name is the site's own
        let mut at = end;
        while is(at, "#") && is(at + 1, "[") {
            at = after(at + 1);
        }
        while !is(at, "fn") && (word(at) || is(at, "(")) {
            at = if is(at, "(") { after(at) } else { at + 1 };
        }
        if is(at, "fn") && is(at + 1, "renderer") {
            edits.push(edit(at, at + 1, "fn shared_renderer"));
        }
    }
    if edits.is_empty() {
        return edits;
    }
    // hermet::renderer, wherever the file names it; the `hermet` of another path (crate::hermet) is the site's own module
    for at in (0..tokens.len()).filter(|at| {
        is(*at, "hermet") && is(at + 1, ":") && is(at + 2, ":") && is(at + 3, "renderer")
    }) {
        let in_a_path = at >= 3 && is(at - 1, ":") && is(at - 2, ":") && word(at - 3);
        if !in_a_path {
            edits.push(edit(at, at + 3, "hermet::shared_renderer"));
        }
    }
    edits.sort_by_key(|e| e.span.start);
    edits
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The tokens of Rust code as far as [`edits`] needs them: names and numbers, string and character literals (one token
/// each), and every other character by itself. Comments and white space are left out.
fn tokens(source: &str) -> Vec<Range<usize>> {
    // Where the quoted text that opens at `open` ends, after its closing quote
    let quoted = |open: usize, quote: u8| {
        let bytes = source.as_bytes();
        let mut at = open + 1;
        while at < bytes.len() && bytes[at] != quote {
            at += if bytes[at] == b'\\' { 2 } else { 1 };
        }
        (at + 1).min(source.len())
    };
    let mut tokens = Vec::new();
    let mut at = 0;
    while let Some(c) = source[at..].chars().next() {
        let rest = &source[at..];
        let end = if c.is_whitespace() {
            at += c.len_utf8();
            continue;
        } else if rest.starts_with("//") {
            at += rest.find('\n').unwrap_or(rest.len());
            continue;
        } else if rest.starts_with("/*") {
            // Block comments can be nested
            let (mut depth, mut inside) = (1usize, at + 2);
            while depth > 0 && inside < source.len() {
                let text = &source.as_bytes()[inside..];
                let step = if text.starts_with(b"/*") {
                    depth += 1;
                    2
                } else if text.starts_with(b"*/") {
                    depth -= 1;
                    2
                } else {
                    1
                };
                inside += step;
            }
            at = inside;
            continue;
        } else if is_name(c) {
            let name = at + rest.find(|c| !is_name(c)).unwrap_or(rest.len());
            let hashes = source[name..].bytes().take_while(|b| *b == b'#').count();
            if matches!(&source[at..name], "r" | "br" | "cr")
                && source[name + hashes..].starts_with('"')
            {
                // A raw string ends at a quote with as many # as it began with
                let text = name + hashes + 1;
                let close = format!("\"{}", "#".repeat(hashes));
                source[text..]
                    .find(&close)
                    .map_or(source.len(), |found| text + found + close.len())
            } else {
                name
            }
        } else if c == '"' {
            quoted(at, b'"')
        } else if c == '\'' {
            // 'a' and '\n' are characters; 'a without the closing quote is a lifetime
            let mut next = rest[1..].chars();
            match (next.next(), next.next()) {
                (Some('\\'), _) | (Some(_), Some('\'')) => quoted(at, b'\''),
                _ => at + 1,
            }
        } else {
            at + c.len_utf8()
        };
        tokens.push(at..end);
        at = end;
    }
    tokens
}

/// The Rust files under `src/` of the package in `root` that have the old entry point, in the order of their paths, with
/// their text and the edits ([`edits`]). A package without the folder has none.
pub fn old_files(root: &Path) -> Result<Vec<(PathBuf, String, Vec<Edit>)>, String> {
    let src = root.join("src");
    let mut files = Vec::new();
    if src.is_dir() {
        crate::collect_ext(&src, "rs", &mut files)?;
    }
    files.sort();
    let mut old = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file)
            .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
        let found = edits(&text);
        if !found.is_empty() {
            old.push((file, text, found));
        }
    }
    Ok(old)
}

/// The problem of a file that has the old entry point: the first line to change, and every edit. `None` without it.
pub(crate) fn problem(file: String, source: &str) -> Option<crate::diag::Diagnostic> {
    let edits = edits(source);
    let line = edits.first()?.line;
    let list = edits
        .iter()
        .map(|e| format!("line {}: {}", e.line, e.text()))
        .collect::<Vec<_>>()
        .join("; ");
    let message = format!(
        "the entry point of the Shared Renderer is named SharedRenderer, and this file still has its old name, Renderer. Change {list}. (hermet update makes these edits in a file that is as hermet new wrote it)"
    );
    Some(
        crate::diag::Diagnostic::new("rust.renderer_entrypoint", file, message)
            .line(line)
            .fix(list),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "use worker::*;\n\n#[event(fetch, entrypoint = \"Renderer\")]\nasync fn renderer(req: Request) -> Result<Response> {\n    hermet::renderer(manifest::app(), req).await\n}\n";

    fn shown(source: &str) -> Vec<(usize, String)> {
        edits(source).iter().map(|e| (e.line, e.text())).collect()
    }

    #[test]
    fn the_edits_of_the_old_entry_point() {
        assert_eq!(
            shown(OLD),
            [
                (3, "\"Renderer\" -> \"SharedRenderer\"".to_string()),
                (4, "fn renderer -> fn shared_renderer".to_string()),
                (5, "hermet::renderer -> hermet::shared_renderer".to_string())
            ]
        );
        for edit in edits(OLD) {
            assert_eq!(&OLD[edit.span.clone()], edit.from);
        }
        // Written another way: over lines, with a path, in a cfg_attr, under another attribute, with a comment in it
        let other = "#[cfg_attr(target_arch = \"wasm32\", worker::event(\n    fetch, // the cache is in front of it\n    entrypoint=\"Renderer\"\n))]\n#[allow(unused)]\npub(crate) async fn renderer<'a>(req: Request) {\n    ::hermet::renderer(app(), req)\n}\n";
        assert_eq!(
            shown(other)
                .iter()
                .map(|(line, _)| *line)
                .collect::<Vec<_>>(),
            [3, 6, 7]
        );
    }

    #[test]
    fn only_the_function_under_the_attribute_is_renamed() {
        // The site's own name for it, and a function of the old name somewhere else: neither is the entry point's to rename
        let own = "fn renderer() {}\n#[event(fetch, entrypoint = \"Renderer\")]\nasync fn html(req: Request) {\n    hermet::renderer(app(), req)\n}\nfn renderer() {}\n";
        assert_eq!(
            shown(own).iter().map(|(line, _)| *line).collect::<Vec<_>>(),
            [2, 4]
        );
        // Text that looks like the call is left alone, and so is a module of the site's own
        let near = format!("{OLD}// hermet::renderer(\nconst TEXT: &str = \"hermet::renderer(\";\nfn f() {{ crate::hermet::renderer() }}\n");
        assert_eq!(shown(&near), shown(OLD));
    }

    #[test]
    fn a_file_without_the_old_entry_point_has_no_edits() {
        let attribute = "#[event(fetch, entrypoint = \"Renderer\")]\nasync fn renderer() { hermet::renderer() }";
        for source in [
            OLD.replace("\"Renderer\"", "\"SharedRenderer\""),
            "fn test() { let entrypoint = \"Renderer\"; }".to_string(),
            "fn renderer() { let entrypoint = \"Renderer\"; hermet::renderer() }".to_string(),
            "const NAME: &str = \"Renderer\";\nfn renderer() {}".to_string(),
            "#[event(fetch, my_entrypoint = \"Renderer\")]\nfn renderer() {}".to_string(),
            "#[route(entrypoint = \"Renderer\")]\nfn renderer() {}".to_string(),
            "#[event(queue, entrypoint = \"Renderer\")]\nfn renderer() {}".to_string(),
            format!("// {}", attribute.replace('\n', "\n// ")),
            format!("/* /* nested */ {attribute} */"),
            format!("const SAMPLE: &str = r#\"{attribute}\"#;"),
            format!("const SAMPLE: &str = \"{}\";", attribute.replace('"', "\\\"")),
            // A quote in a character, and a lifetime, do not open a string or close one
            format!("const Q: char = '\"'; const E: char = '\\''; fn f<'a>(x: &'a str) {{}} const SAMPLE: &str = r##\"{attribute}\"##;"),
            String::new(),
            // Files that end in the middle of something
            "/* #[event(fetch, entrypoint = \"Renderer\")]".to_string(),
            "#[event(".to_string(),
            "\"\\".to_string(),
            "r#\"é".to_string(),
        ] {
            assert_eq!(edits(&source), [], "{source}");
        }
    }

    #[test]
    fn the_problem_names_the_file_the_line_and_every_edit() {
        let problem = problem("src/lib.rs".to_string(), OLD).unwrap();
        let text = problem.text();
        assert!(
            text.starts_with("src/lib.rs:3: ") && problem.code == "rust.renderer_entrypoint",
            "{text}"
        );
        for edit in [
            "line 3: \"Renderer\" -> \"SharedRenderer\"",
            "line 4: fn renderer -> fn shared_renderer",
            "line 5: hermet::renderer -> hermet::shared_renderer",
        ] {
            assert!(text.contains(edit), "{text}");
        }
    }
}
