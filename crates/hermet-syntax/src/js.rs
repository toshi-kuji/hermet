//! Finds the static `import` and `export … from` declarations in JavaScript (Issue #53).
//!
//! Hermet's Content-Security-Policy allows scripts by hash only. A file loaded with `import()` passes it in every browser
//! when the import map gives the file's `integrity`. A file loaded by a static `import` does not pass it in Safari, whatever
//! the import map says (checked in Chromium, Firefox, WebKit and Safari; the table is in Issue #53). So a static import is
//! refused when the site is built, and not left to fail in one browser.
//!
//! This is not a JavaScript parser. It reads only as much as it takes to tell code from what is not code: comments, strings,
//! template literals (with the code inside `${…}`) and regular expression literals. A `/` is read as the start of a regular
//! expression where an expression may start (after an operator, an opening bracket, a block, the `)` of `if (…)`, or a word
//! such as `return`) and as a division elsewhere.
//!
//! **Which way it may be wrong.** The check runs on every site, so it must not stop code that is right. A declaration is
//! reported only when all of it is there, where a statement starts: `import "x"`, `import … from "x"`, `export * from "x"`
//! or `export { … } from "x"`, after nothing, `;`, `}`, or a value that a line break ends. Text read as code by mistake
//! (a regular expression taken for a division) does not have that shape. What is not reported is not served any
//! differently: the browser's policy stops the imported file, as it did before this check was there.

/// A static `import` or `export … from` declaration: the line it is on (from 1) and how it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaticImport {
    pub line: usize,
    /// `import` or `export … from`
    pub form: &'static str,
}

/// What came before the current position, as far as reading a `/` and the start of a statement need it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prev {
    /// Nothing yet, `;` or `}`: a statement may start here (and so may an expression)
    Start,
    /// An operator, an opening bracket, the `)` of `if (…)`, or a word such as `return`: an expression may start here
    Operator,
    /// A name, a number, a string, or a closing bracket: a value has just ended
    Value,
    /// `.` (or `?.`): the next word is a property name, never a keyword
    Dot,
}

/// Words after which an expression starts (so a `/` there starts a regular expression). `await` is always a keyword in
/// a module, which is what a Client Island's JS and a file of `src/modules/` are.
const BEFORE_EXPRESSION: [&str; 15] = ["return", "typeof", "instanceof", "in", "of", "new", "delete", "void", "throw", "case", "do", "else", "yield", "await", "default"];

/// Words whose `(…)` is followed by a statement, not by an operator: `if (ready) /re/.test(s)`.
const BEFORE_CONDITION: [&str; 4] = ["if", "while", "for", "with"];

/// Part of a name or a number. A character outside ASCII is part of a name unless it is whitespace ([`blank_len`]).
fn is_word(b: &[u8], i: usize) -> bool {
    b.get(i).is_some_and(|&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || (c >= 0x80 && blank_len(b, i) == 0))
}

/// The length in bytes of the whitespace character at `i`, or 0 when there is none. JavaScript's whitespace and line
/// terminators: the ASCII ones, and U+00A0, U+1680, U+2000 to U+200A, U+2028, U+2029, U+202F, U+205F, U+3000 and U+FEFF.
fn blank_len(b: &[u8], i: usize) -> usize {
    match b[i..] {
        [b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C, ..] => 1,
        [0xC2, 0xA0, ..] => 2,
        [0xE1, 0x9A, 0x80, ..] | [0xE2, 0x80, 0x80..=0x8A | 0xA8 | 0xA9 | 0xAF, ..] | [0xE2, 0x81, 0x9F, ..] | [0xE3, 0x80, 0x80, ..] | [0xEF, 0xBB, 0xBF, ..] => 3,
        _ => 0,
    }
}

/// Whether a line ends at `i`: LF, CR, U+2028 or U+2029.
fn line_end(b: &[u8], i: usize) -> bool {
    matches!(b[i..], [b'\n' | b'\r', ..] | [0xE2, 0x80, 0xA8 | 0xA9, ..])
}

/// The position after whitespace and comments, from `i`.
fn skip_blank(b: &[u8], mut i: usize) -> usize {
    loop {
        while i < b.len() && blank_len(b, i) > 0 {
            i += blank_len(b, i);
        }
        if b[i..].starts_with(b"//") {
            while i < b.len() && !line_end(b, i) {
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

/// The position after a string that starts at `i` (its opening quote), and whether the string is closed. An unclosed
/// string ends at the end of its line. A `\` takes the next character with it (a CR LF after it is one line break).
fn skip_string(b: &[u8], i: usize) -> (usize, bool) {
    let quote = b[i];
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'\\' if b[j + 1..].starts_with(b"\r\n") => j += 3,
            b'\\' => j += 2,
            b'\n' | b'\r' => return (j, false),
            c if c == quote => return (j + 1, true),
            _ => j += 1,
        }
    }
    (b.len(), false)
}

/// The position after a regular expression literal that starts at `i` (its opening `/`), or `None` when the line ends
/// first (it was a division after all).
fn skip_regex(b: &[u8], i: usize) -> Option<usize> {
    let mut j = i + 1;
    let mut in_class = false;
    while j < b.len() {
        match b[j] {
            _ if line_end(b, j) => return None,
            b'\\' => j += 2,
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
                while is_word(b, j) {
                    j += 1;
                }
                return Some(j);
            }
            _ => j += 1,
        }
    }
    None
}

/// The position after the name (or keyword) at `i`, or `None` when there is none.
fn skip_word(b: &[u8], i: usize) -> Option<usize> {
    let mut j = i;
    while is_word(b, j) {
        j += 1;
    }
    (j > i && !b[i].is_ascii_digit()).then_some(j)
}

/// The position after the `{ … }` of an import or an export that starts at `i` (its `{`): names, `as`, commas, strings
/// (`{ "a-b" as c }`) and comments, with no brackets inside. `None` when it is something else (a block, an object).
fn skip_names(b: &[u8], i: usize) -> Option<usize> {
    let mut j = skip_blank(b, i + 1);
    while j < b.len() {
        j = match b[j] {
            b'}' => return Some(j + 1),
            b',' => j + 1,
            b'"' | b'\'' => match skip_string(b, j) {
                (end, true) => end,
                _ => return None,
            },
            _ => skip_word(b, j)?,
        };
        j = skip_blank(b, j);
    }
    None
}

/// Whether `from "x"` starts at `i` (after whitespace and comments): what ends every declaration that names another file.
fn from_string(b: &[u8], i: usize) -> bool {
    let i = skip_blank(b, i);
    if !b[i..].starts_with(b"from") || is_word(b, i + 4) {
        return false;
    }
    let at = skip_blank(b, i + 4);
    matches!(b.get(at), Some(b'"' | b'\'')) && skip_string(b, at).1
}

/// Whether the rest of an `import` declaration starts at `i` (after the word `import`): `"x"`, or what is imported
/// (names, `* as ns`, `{ … }`, separated by commas) and then `from "x"`.
fn import_rest(b: &[u8], i: usize) -> bool {
    let mut j = skip_blank(b, i);
    if matches!(b.get(j), Some(b'"' | b'\'')) {
        return skip_string(b, j).1;
    }
    let mut any = false;
    loop {
        if any && from_string(b, j) {
            return true;
        }
        j = match b.get(j) {
            Some(b'{') => match skip_names(b, j) {
                Some(end) => end,
                None => return false,
            },
            Some(b'*' | b',') => j + 1,
            _ => match skip_word(b, j) {
                Some(end) => end,
                None => return false,
            },
        };
        any = true;
        j = skip_blank(b, j);
    }
}

/// Whether the rest of an `export … from` declaration starts at `i` (after the word `export`): `* from "x"`,
/// `* as ns from "x"` (the name may be a string), or `{ … } from "x"`.
fn export_rest(b: &[u8], i: usize) -> bool {
    let j = skip_blank(b, i);
    match b.get(j) {
        Some(b'{') => skip_names(b, j).is_some_and(|end| from_string(b, end)),
        Some(b'*') => {
            let j = skip_blank(b, j + 1);
            if from_string(b, j) {
                return true;
            }
            if skip_word(b, j) != Some(j + 2) || !b[j..].starts_with(b"as") {
                return false;
            }
            let named = skip_blank(b, j + 2);
            let after = match b.get(named) {
                Some(b'"' | b'\'') => match skip_string(b, named) {
                    (end, true) => Some(end),
                    _ => None,
                },
                _ => skip_word(b, named),
            };
            after.is_some_and(|end| from_string(b, end))
        }
        _ => false,
    }
}

/// The static `import` and `export … from` declarations in `src`, in order.
pub fn static_imports(src: &str) -> Vec<StaticImport> {
    let b = src.as_bytes();
    let line = |at: usize| src[..at.min(src.len())].matches('\n').count() + 1;
    let mut found = Vec::new();
    let mut prev = Prev::Start;
    // Where the token before the current position ended: a line break between there and here ends a statement
    let mut prev_end = 0;
    // The word before the current position, when a word was the last thing read
    let mut last_word = "";
    // One entry per `(` that is open: whether it is the `(` of `if (…)`, `while (…)`, `for (…)` or `with (…)`
    let mut parens: Vec<bool> = Vec::new();
    // One entry per template literal being read: the depth of `{` inside its current `${…}`
    let mut templates: Vec<usize> = Vec::new();
    // A first line `#!…` is a comment
    let mut i = if b.starts_with(b"#!") { (0..b.len()).find(|&j| line_end(b, j)).unwrap_or(b.len()) } else { 0 };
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
        let blank = skip_blank(b, i);
        if blank > i {
            i = blank;
            continue;
        }
        let word_before = std::mem::take(&mut last_word);
        let start = i;
        match b[i] {
            b'"' | b'\'' => {
                i = skip_string(b, i).0;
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
                // The end of a block far more often than the end of an object that something is divided by
                prev = Prev::Start;
                match templates.last_mut() {
                    // The `}` that ends a `${…}`: the template's text goes on
                    Some(0) => {
                        let (next, code) = template_text(i);
                        i = next;
                        if code {
                            prev = Prev::Operator;
                        } else {
                            templates.pop();
                            prev = Prev::Value;
                        }
                    }
                    Some(depth) => *depth -= 1,
                    None => {}
                }
            }
            b';' => {
                i += 1;
                prev = Prev::Start;
            }
            b'/' => match matches!(prev, Prev::Start | Prev::Operator).then(|| skip_regex(b, i)).flatten() {
                Some(end) => {
                    i = end;
                    prev = Prev::Value;
                }
                None => {
                    i += 1;
                    prev = Prev::Operator;
                }
            },
            b'(' => {
                parens.push(prev != Prev::Dot && BEFORE_CONDITION.contains(&word_before));
                i += 1;
                prev = Prev::Operator;
            }
            b')' => {
                i += 1;
                prev = if parens.pop() == Some(true) { Prev::Operator } else { Prev::Value };
            }
            b']' => {
                i += 1;
                prev = Prev::Value;
            }
            // `a++ / 2`: after a value, `++` leaves a value; before one, it is still before one
            b'+' | b'-' if b.get(i + 1) == Some(&b[i]) => i += 2,
            b'.' => {
                i += 1;
                // `...` spreads an expression; `.` and `?.` name a property
                prev = if b[i..].starts_with(b"..") { Prev::Operator } else { Prev::Dot };
                while i < b.len() && b[i] == b'.' {
                    i += 1;
                }
            }
            _ if is_word(b, i) => {
                while is_word(b, i) {
                    i += 1;
                }
                let word = &src[start..i];
                // A declaration starts a statement: after nothing, `;` or `}`, or after a value that a line break ends
                let statement = prev == Prev::Start || (prev == Prev::Value && (prev_end..start).any(|j| line_end(b, j)));
                if statement && word == "import" && import_rest(b, i) {
                    found.push(StaticImport { line: line(start), form: "import" });
                } else if statement && word == "export" && export_rest(b, i) {
                    found.push(StaticImport { line: line(start), form: "export … from" });
                }
                // The word stays the word before a `(` only where it is a keyword (`o.if (x)` is a call)
                let keyword = prev != Prev::Dot;
                prev = if keyword && BEFORE_EXPRESSION.contains(&word) { Prev::Operator } else { Prev::Value };
                // `for await (…)` is the `(` of a `for`
                last_word = match word {
                    _ if !keyword => "",
                    "await" if word_before == "for" => "for",
                    _ => word,
                };
            }
            _ => {
                i += 1;
                prev = Prev::Operator;
            }
        }
        prev_end = i;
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
    fn declarations_are_found_however_they_are_written() {
        for (src, form) in [
            // The names of an export may hold a comment or a string with a `}` in it
            ("export { /* } */ a } from \"x\";", "export … from"),
            ("export { \"}\" as a } from \"x\";", "export … from"),
            ("export { a as \"a-b\", c } from 'x';", "export … from"),
            ("export * as \"a b\" from \"x\";", "export … from"),
            ("export {} from \"x\";", "export … from"),
            ("export\n{ a }\nfrom\n\"x\"", "export … from"),
            ("import { \"a-b\" as c } from \"x\";", "import"),
            ("import from from \"from\";", "import"),
            ("import defer * as ns from \"x\";", "import"),
            ("import x\n  from\n  \"x\";", "import"),
            ("import {} from \"x\";", "import"),
            // Whitespace that is not ASCII: a no-break space, a zero-width no-break space, an ideographic space
            ("import\u{a0}x from \"x\";", "import"),
            ("import\u{feff}\"x\";", "import"),
            ("import\u{3000}{ a }\u{a0}from\u{2003}\"x\";", "import"),
            ("export\u{a0}*\u{feff}from\u{a0}\"x\";", "export … from"),
            ("\u{feff}import x from \"x\";", "import"),
            ("#!/usr/bin/env node\nimport x from \"x\";", "import"),
        ] {
            let line = if src.starts_with("#!") { 2 } else { 1 };
            assert_eq!(forms(src), [(line, form)], "{src}");
        }
        // Where a statement starts: after `;`, after a block, and after a value that a line break ends
        for src in [
            "const a = 1;import x from \"x\"",
            "function f() {}import x from \"x\"",
            "if (a) { b() }\nimport x from \"x\"",
            "const a = 1\nimport x from \"x\"",
            "import \"a\"\nimport x from \"x\"",
            "f()\nimport x from \"x\"",
            "a[0]\nimport x from \"x\"",
            "a++\nimport x from \"x\"",
            "const s = `a`\nimport x from \"x\"",
            "const r = /a/g\nimport x from \"x\"",
            "a /* one\n two */ import x from \"x\"",
            "a\u{2028}import x from \"x\"",
            "a\r\nimport x from \"x\"",
        ] {
            assert_eq!(static_imports(src).last().map(|s| s.form), Some("import"), "{src}");
        }
        // A string goes on after a `\\` and a line break, CR LF included
        assert_eq!(forms("const s = \"a\\\r\n import x from 'x' \";\r\nimport \"y\";"), [(3, "import")]);
        assert_eq!(forms("const s = \"a\\\n import x from 'x' \";\nimport \"y\";"), [(3, "import")]);
    }

    #[test]
    fn a_regular_expression_is_not_taken_for_code() {
        for src in [
            // After the `)` of a condition and after `await`, a `/` starts a regular expression
            "if (ready) /import chart/.test(label);",
            "const result = await /import chart/.test(label);",
            "if (ready) /import \"x\"/.test(label);",
            "while (more) /; import x from \"x\"/.test(next());",
            "for (const s of all) /;import \"x\"/.test(s) && n++;",
            "for await (const s of all) /;import \"x\"/.test(s);",
            "if (a) {}\n/;import \"x\"/.test(s);",
            "function f() {}/;import \"x\"/.test(s) && g();",
            "a++ / 2 + b / 3; const s = \"import 'x'\";",
            "export default /;import \"x\"/;",
            "const from = o.if (a) / 2; const s = 'import \"x\"';",
        ] {
            assert_eq!(forms(src), [], "{src}");
        }
        // Where a `/` is read as a division (here in text that is not JavaScript), what follows it is read as code. It
        // is not reported: it is not a whole declaration at the start of a statement
        for src in [
            "x = a\n/import chart/.test(label);",
            "label: /import chart from/.test(s);",
            "f(a) /import x from \"x\"/ 2;",
            "f(a) / import / 2;",
            "const o = { import: 1 }; o.import\n\"x\";",
        ] {
            assert_eq!(forms(src), [], "{src}");
        }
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
            // Not all of a declaration
            "export * from x;",
            "export * as ns;",
            "export { a } from;",
            "export { a, [b]: c } from \"x\";",
            "export * as 1 from \"x\";",
            "x = export\n* from \"x\";",
            "a",
            "export * a",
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
