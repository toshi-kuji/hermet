//! Finds the static `import` and `export … from` declarations in JavaScript (Issue #53).
//!
//! Hermet's Content-Security-Policy allows scripts by hash only. A file loaded with `import()` passes it in every browser
//! when the import map gives the file's `integrity`. A file loaded by a static `import` does not pass it in Safari, whatever
//! the import map says (checked in Chromium, Firefox, WebKit and Safari; the table is in Issue #53). So a static import is
//! refused when the site is built, and not left to fail in one browser.
//!
//! This is not a JavaScript parser. It reads only as much as it takes to tell code from what is not code: comments, strings,
//! template literals (with the code inside `${…}`) and regular expression literals. A `/` is read as the start of a regular
//! expression where an expression may start (after an operator, an opening bracket, or a word such as `return`) and as a
//! division elsewhere, which is how hand-written and minified code is written in practice.

/// A static `import` or `export … from` declaration: the line it is on (from 1) and how it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaticImport {
    pub line: usize,
    /// `import` or `export … from`
    pub form: &'static str,
}

/// What came before the current position, as far as reading a `/` needs it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prev {
    /// Nothing yet, an operator, or an opening bracket: an expression may start here
    Operator,
    /// A name, a number, a string, or a closing bracket: a value has just ended
    Value,
    /// `.` (or `?.`): the next word is a property name, never a keyword
    Dot,
}

/// Words after which an expression starts (so a `/` there starts a regular expression).
const BEFORE_EXPRESSION: [&str; 13] = ["return", "typeof", "instanceof", "in", "of", "new", "delete", "void", "throw", "case", "do", "else", "yield"];

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80
}

/// The position after whitespace and comments, from `i`.
fn skip_blank(b: &[u8], mut i: usize) -> usize {
    loop {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if b[i..].starts_with(b"//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if b[i..].starts_with(b"/*") {
            i = find(b, i + 2, b"*/").map_or(b.len(), |e| e + 2);
        } else {
            return i;
        }
    }
}

fn find(b: &[u8], from: usize, pat: &[u8]) -> Option<usize> {
    (from..b.len().saturating_sub(pat.len() - 1)).find(|&i| b[i..].starts_with(pat))
}

/// The position after a string that starts at `i` (its opening quote). An unclosed string ends at the end of its line.
fn skip_string(b: &[u8], i: usize) -> usize {
    let quote = b[i];
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            b'\n' => return j,
            c if c == quote => return j + 1,
            _ => j += 1,
        }
    }
    b.len()
}

/// The position after a regular expression literal that starts at `i` (its opening `/`), or `None` when the line ends
/// first (it was a division after all).
fn skip_regex(b: &[u8], i: usize) -> Option<usize> {
    let mut j = i + 1;
    let mut in_class = false;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            b'\n' => return None,
            b'[' => {
                in_class = true;
                j += 1;
            }
            b']' => {
                in_class = false;
                j += 1;
            }
            b'/' if !in_class => {
                j += 1;
                // The flags
                while j < b.len() && is_word(b[j]) {
                    j += 1;
                }
                return Some(j);
            }
            _ => j += 1,
        }
    }
    None
}

/// The static `import` and `export … from` declarations in `src`, in order.
pub fn static_imports(src: &str) -> Vec<StaticImport> {
    let b = src.as_bytes();
    let line = |at: usize| src[..at.min(src.len())].matches('\n').count() + 1;
    let mut found = Vec::new();
    let mut prev = Prev::Operator;
    // One entry per template literal being read: the depth of `{` inside its current `${…}`
    let mut templates: Vec<usize> = Vec::new();
    let mut i = 0;
    // Reads the text of a template literal from `i` (after the opening backquote, or after the `}` that ends a `${…}`).
    // Returns the position after it: after the closing backquote (`false`), or after a `${` (`true`: code follows)
    let template_text = |mut i: usize| -> (usize, bool) {
        while i < b.len() {
            match b[i] {
                b'\\' => i += 2,
                b'`' => return (i + 1, false),
                b'$' if b.get(i + 1) == Some(&b'{') => return (i + 2, true),
                _ => i += 1,
            }
        }
        (b.len(), false)
    };
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b[i..].starts_with(b"//") || b[i..].starts_with(b"/*") {
            i = skip_blank(b, i);
            continue;
        }
        match c {
            b'"' | b'\'' => {
                i = skip_string(b, i);
                prev = Prev::Value;
            }
            b'`' => {
                let (next, code) = template_text(i + 1);
                i = next;
                if code {
                    templates.push(0);
                    prev = Prev::Operator;
                } else {
                    prev = Prev::Value;
                }
            }
            b'{' => {
                if let Some(depth) = templates.last_mut() {
                    *depth += 1;
                }
                i += 1;
                prev = Prev::Operator;
            }
            b'}' => {
                i += 1;
                prev = Prev::Value;
                match templates.last_mut() {
                    // The `}` that ends a `${…}`: the template's text goes on
                    Some(0) => {
                        let (next, code) = template_text(i);
                        i = next;
                        if code {
                            prev = Prev::Operator;
                        } else {
                            templates.pop();
                        }
                    }
                    Some(depth) => *depth -= 1,
                    None => {}
                }
            }
            b'/' => match (prev == Prev::Operator).then(|| skip_regex(b, i)).flatten() {
                Some(end) => {
                    i = end;
                    prev = Prev::Value;
                }
                None => {
                    i += 1;
                    prev = Prev::Operator;
                }
            },
            b')' | b']' => {
                i += 1;
                prev = Prev::Value;
            }
            b'.' => {
                i += 1;
                // `...` spreads an expression; `.` and `?.` name a property
                prev = if b[i..].starts_with(b"..") { Prev::Operator } else { Prev::Dot };
                while i < b.len() && b[i] == b'.' {
                    i += 1;
                }
            }
            c if is_word(c) => {
                let start = i;
                while i < b.len() && is_word(b[i]) {
                    i += 1;
                }
                let word = &src[start..i];
                let after = skip_blank(b, i);
                let next = b.get(after).copied();
                if prev != Prev::Dot {
                    match word {
                        // import("x") and import.meta are expressions; `import:` is a property name. A declaration goes on
                        // with a string, `{`, `*`, or a name
                        "import" if next.is_some_and(|n| matches!(n, b'"' | b'\'' | b'{' | b'*') || (is_word(n) && !n.is_ascii_digit())) => {
                            found.push(StaticImport { line: line(start), form: "import" });
                        }
                        "export" if next == Some(b'*') => found.push(StaticImport { line: line(start), form: "export … from" }),
                        // export { a, b } from "x": the names, then `from`
                        "export" if next == Some(b'{') => {
                            if let Some(close) = find(b, after, b"}") {
                                let from = skip_blank(b, close + 1);
                                if b[from..].starts_with(b"from") && !b.get(from + 4).is_some_and(|c| is_word(*c)) {
                                    found.push(StaticImport { line: line(start), form: "export … from" });
                                }
                            }
                        }
                        _ => {}
                    }
                }
                prev = if prev != Prev::Dot && BEFORE_EXPRESSION.contains(&word) { Prev::Operator } else { Prev::Value };
            }
            _ => {
                i += 1;
                prev = Prev::Operator;
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::static_imports;

    fn forms(src: &str) -> Vec<(usize, &'static str)> {
        static_imports(src).into_iter().map(|s| (s.line, s.form)).collect()
    }

    #[test]
    fn declarations_are_found() {
        for (src, form) in [
            ("import x from \"x\";", "import"),
            ("import { a, b } from 'x';", "import"),
            ("import * as ns from \"x\";", "import"),
            ("import \"x\";", "import"),
            ("import'x'", "import"),
            ("import x, { y } from \"x\";", "import"),
            ("import /* why */ x from \"x\";", "import"),
            ("export * from \"x\";", "export … from"),
            ("export * as ns from \"x\";", "export … from"),
            ("export { a, b as c } from \"x\";", "export … from"),
            ("export{a}from\"x\"", "export … from"),
        ] {
            assert_eq!(forms(src), [(1, form)], "{src}");
        }
        assert_eq!(forms("const a = 1;\n\nimport x from \"x\";\nexport * from \"y\";"), [(3, "import"), (4, "export … from")]);
    }

    #[test]
    fn expressions_and_names_are_not_declarations() {
        for src in [
            "const m = await import(\"chart\");",
            "import(\"chart\").then((m) => m.default);",
            "import ( \"chart\" )",
            "const u = import.meta.url;",
            "export const a = 1; export default class {}; export function f() {}",
            "const a = 1; export { a };",
            "export { a }; const from = 1;",
            "const o = { import: 1, export: 2 }; o.import; o?.import(1); o.export * 2;",
            "class A { import() {} export() {} }",
            "important(1); const imports = []; exports.x = 1; reimport \"x\";",
        ] {
            assert_eq!(forms(src), [], "{src}");
        }
    }

    #[test]
    fn text_that_is_not_code_is_skipped() {
        for src in [
            "// import x from \"x\";",
            "/* import x from \"x\";\n export * from \"y\" */",
            "const s = \"import x from 'x'\";",
            "const s = 'export * from \"x\"';",
            "const s = `import x from \"x\"`;",
            "const s = `a ${ f({ b: `inner ${1} import x from \"x\"` }) } import y from \"y\"`;",
            "const r = /import x from \"x\"/g;",
            "const r = /[/\"]import \"x\"/.test(s);",
            "f(/'/, 1); import('x')",
            "const s = \"a\\\"; import x from 'x'\";",
            "return /import 'x'/;",
        ] {
            assert_eq!(forms(src), [], "{src}");
        }
        // A division is not the start of a regular expression: what follows it is still code
        assert_eq!(forms("const a = b / c;\nimport x from \"x\"; const d = e / f;"), [(2, "import")]);
        assert_eq!(forms("const a = (b) / 2; const s = x[0] / 2;\nimport \"x\""), [(2, "import")]);
        // After a template literal and after `${…}`, code goes on
        assert_eq!(forms("const s = `a${b}c`;\nimport \"x\""), [(2, "import")]);
        assert_eq!(forms("const s = `${ {a: 1}.a }`;\nexport * from \"x\""), [(2, "export … from")]);
    }
}
