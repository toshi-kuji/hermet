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
    pub from: &'static str,
    pub to: &'static str,
}

impl Edit {
    /// The edit in words, without its line.
    pub fn text(&self) -> String {
        format!("{} -> {}", self.from, self.to)
    }
}

/// The edits that move `source` (one Rust file) to the new name, in the order of the file. Empty when it does not have the
/// old entry point: no `entrypoint = "Renderer"` outside a comment.
pub fn edits(source: &str) -> Vec<Edit> {
    let attribute = |at: usize| {
        let Some(before) = source[..at].trim_end().strip_suffix('=') else { return false };
        before.trim_end().strip_suffix("entrypoint").is_some_and(|rest| !rest.ends_with(is_name))
    };
    let found = |text: &'static str| source.match_indices(text).map(|(at, _)| at).filter(|at| !in_comment(source, *at)).collect::<Vec<_>>();
    let entries: Vec<usize> = found("\"Renderer\"").into_iter().filter(|at| attribute(*at)).collect();
    let Some(&first) = entries.first() else { return Vec::new() };
    let edit = |at: usize, from: &'static str, to: &'static str| Edit { line: source[..at].matches('\n').count() + 1, span: at..at + from.len(), from, to };
    let mut edits: Vec<Edit> = entries.iter().map(|at| edit(*at, "\"Renderer\"", "\"SharedRenderer\"")).collect();
    // The function under the attribute, when it has the name hermet new gave it: any other name is the site's own
    edits.extend(found("fn renderer(").into_iter().find(|at| *at > first).map(|at| edit(at, "fn renderer(", "fn shared_renderer(")));
    edits.extend(found("hermet::renderer(").into_iter().filter(|at| !source[..*at].ends_with(is_name)).map(|at| edit(at, "hermet::renderer(", "hermet::shared_renderer(")));
    edits.sort_by_key(|e| e.span.start);
    edits
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether the byte `at` is in a comment: after `//` on its line, or between `/*` and `*/`.
fn in_comment(source: &str, at: usize) -> bool {
    let before = &source[..at];
    let line = &before[before.rfind('\n').map_or(0, |n| n + 1)..];
    line.contains("//") || before.rfind("/*").is_some_and(|open| !before[open..].contains("*/"))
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
        let text = fs::read_to_string(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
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
    let list = edits.iter().map(|e| format!("line {}: {}", e.line, e.text())).collect::<Vec<_>>().join("; ");
    let message = format!(
        "the entry point of the Shared Renderer is named SharedRenderer, and this file still has its old name, Renderer. Change {list}. (hermet update makes these edits in a file that is as hermet new wrote it)"
    );
    Some(crate::diag::Diagnostic::new("rust.renderer_entrypoint", file, message).line(line).fix(list))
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
                (4, "fn renderer( -> fn shared_renderer(".to_string()),
                (5, "hermet::renderer( -> hermet::shared_renderer(".to_string())
            ]
        );
        for edit in edits(OLD) {
            assert_eq!(&OLD[edit.span.clone()], edit.from);
        }
        // Written another way, over lines and with a function name of the site's own
        let own = "#[event(\n    fetch,\n    entrypoint=\"Renderer\"\n)]\nasync fn html(req: Request) {\n    hermet::renderer(app(), req)\n}\n";
        assert_eq!(shown(own).iter().map(|(line, _)| *line).collect::<Vec<_>>(), [3, 6]);
    }

    #[test]
    fn a_file_without_the_old_entry_point_has_no_edits() {
        for source in [
            OLD.replace("\"Renderer\"", "\"SharedRenderer\"").as_str(),
            "// #[event(fetch, entrypoint = \"Renderer\")]\n",
            "/* #[event(fetch, entrypoint = \"Renderer\")]\nfn renderer() {} */\n",
            "const NAME: &str = \"Renderer\";\nfn renderer() {}\n",
            "#[event(fetch, my_entrypoint = \"Renderer\")]\n",
            "",
        ] {
            assert_eq!(edits(source), [], "{source}");
        }
    }

    #[test]
    fn the_problem_names_the_file_the_line_and_every_edit() {
        let problem = problem("src/lib.rs".to_string(), OLD).unwrap();
        let text = problem.text();
        assert!(text.starts_with("src/lib.rs:3: ") && problem.code == "rust.renderer_entrypoint", "{text}");
        for edit in ["line 3: \"Renderer\" -> \"SharedRenderer\"", "line 4: fn renderer( -> fn shared_renderer(", "line 5: hermet::renderer( -> hermet::shared_renderer("] {
            assert!(text.contains(edit), "{text}");
        }
    }
}
