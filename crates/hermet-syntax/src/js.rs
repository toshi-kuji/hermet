//! Finds the static `import` and `export … from` declarations in JavaScript (Issue #53).
//!
//! Hermet's Content-Security-Policy allows scripts by hash only. A file loaded with `import()` passes it in every browser
//! when the import map gives the file's `integrity`. A file loaded by a static `import` does not pass it in Safari, whatever
//! the import map says (checked in Chromium, Firefox, WebKit and Safari; the table is in Issue #53). So a static import is
//! refused when the site is built, and not left to fail in one browser.
//!
//! This is not a JavaScript parser. It reads only as much as it takes to tell code from what is not code (comments, strings,
//! template literals with the code inside `${…}`, regular expression literals) and to know where it is: inside brackets
//! or at the top level of the file, and at the start of a statement or not. A `/` is read as the start of a regular
//! expression where an expression or a statement may start, and as a division after a value.
//!
//! **What is reported.** A declaration is reported only when all of it is there (`import "x"`, `import … from "x"`,
//! `export * from "x"`, `export { … } from "x"`), at the top level of the file, where a statement starts: after
//! nothing, `;`, a block, or a value that a line break ends. That is where JavaScript allows one.
//!
//! **It can still be wrong, both ways.** Telling a regular expression from a division takes a parser in the end (after
//! a `}`, after a line break). Where this reads a regular expression as a division, the text inside is read as code, and
//! text there that is written like a declaration would be reported. So the build does not run this check on a site that
//! cannot be affected by what it looks for (see where it is called), and where a parser is built in, a test compares
//! the two. What is not reported is not served any differently: the browser's policy decides, as it did before.

use std::borrow::Cow;

/// A static `import` or `export … from` declaration: the line it is on (from 1) and how it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaticImport {
    pub line: usize,
    /// `import` or `export … from`
    pub form: &'static str,
}

/// What came before the current position, as far as reading a `/`, a `{` and the start of a statement need it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prev {
    /// Nothing yet, `;`, `{`, the `}` of a block, the `)` of `if (…)`, `=>`, or a word such as `else`: a statement may
    /// start here (and so may an expression, and a `{` opens a block)
    Start,
    /// An operator, an opening bracket, or a word such as `return`: an expression may start here (a `{` opens an object)
    Operator,
    /// A name, a number, a string, or a closing bracket: a value has just ended
    Value,
    /// `.` (or `?.`): the next word is a property name, never a keyword
    Dot,
}

/// What a `{` that is still open is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Brace {
    /// A block, or the body of a function or class declaration: after its `}`, a statement may start
    Block,
    /// An object, or the body of a function or class expression: its `}` ends a value
    Value,
    /// The `${` of a template literal: after its `}`, the template's text goes on
    Template,
}

/// Words after which an expression starts (so a `/` there starts a regular expression). `await` is always a keyword in
/// a module, which is what a Client Island's JS and a file of `src/modules/` are. (`of` is one only in `for (… of …)`.)
const BEFORE_EXPRESSION: [&str; 14] = [
    "return",
    "typeof",
    "instanceof",
    "in",
    "new",
    "delete",
    "void",
    "throw",
    "case",
    "yield",
    "await",
    "default",
    "extends",
    "of",
];

/// Words after which a statement starts: `else /re/.test(s)`, `do {`. After `break`, `continue` and `debugger` nothing
/// of the statement can follow but a label, so a `/` there starts a regular expression (`break` + line break + `/re/`).
const BEFORE_STATEMENT: [&str; 7] = [
    "else", "do", "try", "finally", "break", "continue", "debugger",
];

/// Words whose `(…)` is followed by a statement, not by an operator: `if (ready) /re/.test(s)`.
const BEFORE_CONDITION: [&str; 4] = ["if", "while", "for", "with"];

/// Part of a name or a number. A character outside ASCII is part of a name unless it is whitespace ([`blank_len`]).
fn is_word(b: &[u8], i: usize) -> bool {
    b.get(i).is_some_and(|&c| {
        c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || (c >= 0x80 && blank_len(b, i) == 0)
    })
}

/// The length in bytes of the whitespace character at `i`, or 0 when there is none. JavaScript's whitespace and line
/// terminators: the ASCII ones, and U+00A0, U+1680, U+2000 to U+200A, U+2028, U+2029, U+202F, U+205F, U+3000 and U+FEFF.
fn blank_len(b: &[u8], i: usize) -> usize {
    match b[i..] {
        [b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C, ..] => 1,
        [0xC2, 0xA0, ..] => 2,
        [0xE1, 0x9A, 0x80, ..]
        | [0xE2, 0x80, 0x80..=0x8A | 0xA8 | 0xA9 | 0xAF, ..]
        | [0xE2, 0x81, 0x9F, ..]
        | [0xE3, 0x80, 0x80, ..]
        | [0xEF, 0xBB, 0xBF, ..] => 3,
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

/// The position after the closed string that starts at `i`, or `None` when there is none.
fn closed_string(b: &[u8], i: usize) -> Option<usize> {
    if !matches!(b.get(i), Some(b'"' | b'\'')) {
        return None;
    }
    match skip_string(b, i) {
        (end, true) => Some(end),
        _ => None,
    }
}

/// The position after `from "x"` when it starts at `i` (after whitespace and comments): what ends every declaration
/// that names another file.
fn from_string(b: &[u8], i: usize) -> Option<usize> {
    let i = skip_blank(b, i);
    if !b[i..].starts_with(b"from") || is_word(b, i + 4) {
        return None;
    }
    closed_string(b, skip_blank(b, i + 4))
}

/// The position after the rest of an `import` declaration that starts at `i` (after the word `import`): `"x"`, or what
/// is imported (names, `* as ns`, `{ … }`, separated by commas) and then `from "x"`. `None` when it is something else.
fn import_rest(b: &[u8], i: usize) -> Option<usize> {
    let mut j = skip_blank(b, i);
    if matches!(b.get(j), Some(b'"' | b'\'')) {
        return closed_string(b, j);
    }
    let mut any = false;
    loop {
        if let Some(end) = from_string(b, j).filter(|_| any) {
            return Some(end);
        }
        j = match b.get(j) {
            Some(b'{') => skip_names(b, j)?,
            Some(b'*' | b',') => j + 1,
            _ => skip_word(b, j)?,
        };
        any = true;
        j = skip_blank(b, j);
    }
}

/// The position after the rest of an `export … from` declaration that starts at `i` (after the word `export`):
/// `* from "x"`, `* as ns from "x"` (the name may be a string), or `{ … } from "x"`. `None` when it is something else.
fn export_rest(b: &[u8], i: usize) -> Option<usize> {
    let j = skip_blank(b, i);
    match b.get(j) {
        Some(b'{') => from_string(b, skip_names(b, j)?),
        Some(b'*') => {
            let j = skip_blank(b, j + 1);
            if let Some(end) = from_string(b, j) {
                return Some(end);
            }
            if skip_word(b, j) != Some(j + 2) || !b[j..].starts_with(b"as") {
                return None;
            }
            let named = skip_blank(b, j + 2);
            from_string(b, closed_string(b, named).or_else(|| skip_word(b, named))?)
        }
        _ => None,
    }
}

/// The static `import` and `export … from` declarations in `src`, in order.
pub fn static_imports(src: &str) -> Vec<StaticImport> {
    scan(src, &mut |_, _| {})
}

/// The name Client Island JS and the site's modules call the function that adds the base path by: `hermet.siteUrl("/api/cart")`.
const HERMET: &str = "hermet";

/// `src` with `hermet.siteUrl` defined at its top, for a site at `base` (empty at the root of its host), when its code uses
/// it (Issue #625). Any other file comes back as it is: a comment or a string that names the function is not a use.
///
/// The definition is a `const` of this file alone. Nothing is added to `window`, and a file needs no import. It is on the
/// file's first line, so the line numbers of the rest stay.
///
/// `Err` when the code also has something of its own called `hermet`: the definition would hide it, or it would hide the
/// definition, and either would only be seen in a browser.
pub fn with_site_url<'a>(src: &'a str, base: &str) -> Result<Cow<'a, str>, String> {
    if !src.contains(HERMET) || !src.contains("siteUrl") {
        return Ok(Cow::Borrowed(src));
    }
    let b = src.as_bytes();
    let (mut used, mut other) = (false, None);
    scan(src, &mut |start, end| {
        if &src[start..end] != HERMET {
            return;
        }
        let next = skip_blank(b, end);
        let property = (b.get(next) == Some(&b'.')).then(|| skip_blank(b, next + 1));
        if property.is_some_and(|at| skip_word(b, at).is_some_and(|to| &src[at..to] == "siteUrl")) {
            used = true;
        } else if b.get(next) != Some(&b':') {
            other = other.or(Some(start));
        }
    });
    if !used {
        return Ok(Cow::Borrowed(src));
    }
    if let Some(at) = other {
        return Err(format!("line {}: hermet is the name Hermet gives this file for hermet.siteUrl(…), and the code uses it for something else too. Rename the other one, and write each call as hermet.siteUrl(…)", src[..at].matches('\n').count() + 1));
    }
    // The check: one / at the start, as Url::local has it. A browser takes a tab or a line break out of a URL, so
    // "/<tab>/example.com" would name another host
    let definition = format!("const hermet=Object.freeze({{siteUrl(u){{if(!/^\\/(?![\\/\\\\])[^\\t\\n\\r]*$/.test(u))throw new TypeError(\"hermet.siteUrl takes a path of the site, which starts with one /: \"+u);return {base:?}+u}}}});");
    // A first line `#!…` stays the first
    let at = if src.starts_with("#!") {
        src.find('\n').map_or(src.len(), |n| n + 1)
    } else {
        0
    };
    Ok(Cow::Owned(format!(
        "{}{definition}{}",
        &src[..at],
        &src[at..]
    )))
}

/// The calls of `fetch` with a path of the site written out (`fetch("/api/cart")`), as (line, the start of the path). On a site
/// with a base path such a request leaves the site.
pub fn raw_fetches(src: &str) -> Vec<(usize, String)> {
    let b = src.as_bytes();
    let mut found = Vec::new();
    if !src.contains("fetch") {
        return found;
    }
    scan(src, &mut |start, end| {
        if &src[start..end] != "fetch" {
            return;
        }
        // The name can be the last thing in the file (`export default fetch`)
        let open = skip_blank(b, end);
        if b.get(open) != Some(&b'(') {
            return;
        }
        let quote = skip_blank(b, open + 1);
        if !matches!(b.get(quote), Some(b'"' | b'\'' | b'`')) {
            return;
        }
        let url = &src[quote + 1..];
        if crate::base_path::is_site_path(url) {
            let to = url.find(['"', '\'', '`', '\n', '$']).unwrap_or(url.len());
            found.push((
                src[..start].matches('\n').count() + 1,
                url[..to].to_string(),
            ));
        }
    });
    found
}

/// Reads `src`, and returns its static declarations. `name` is called with the place of every word of the code that is not a
/// property's name after a `.`: names and keywords, and nothing in a comment, a string, a template's text or a regular
/// expression.
fn scan(src: &str, name: &mut dyn FnMut(usize, usize)) -> Vec<StaticImport> {
    let b = src.as_bytes();
    let line = |at: usize| src[..at.min(src.len())].matches('\n').count() + 1;
    let mut found = Vec::new();
    let mut prev = Prev::Start;
    // Where the token before the current position ended: a line break between there and here ends a statement
    let mut prev_end = 0;
    // The word before the current position, when a word was the last thing read, with what came before that word and
    // whether the word started a statement
    let mut last_word = ("", Prev::Start, false);
    // One entry per `(` that is open: whether it is the `(` of `if (…)`, `while (…)`, `for (…)` or `with (…)`
    let mut parens: Vec<bool> = Vec::new();
    // One entry per `{` (or `${`) that is open, and the number of `[` that are open
    let mut braces: Vec<Brace> = Vec::new();
    let mut brackets = 0usize;
    // After `function` or `class` where an expression is expected: the number of open `(` there. The next `{` at that
    // depth is the body, and its `}` ends a value (`x = function () {} / 2`)
    let mut value_body: Option<usize> = None;
    // Inside `let …` or `var …`: how many brackets were open at the word. A name there with nothing after it but a
    // line break ends the statement (`let a` + line break + `/re/`): `bare` says the last thing read is such a name
    let mut declaring: Option<(usize, usize, usize)> = None;
    let mut bare = false;
    // A first line `#!…` is a comment
    let mut i = if b.starts_with(b"#!") {
        (0..b.len()).find(|&j| line_end(b, j)).unwrap_or(b.len())
    } else {
        0
    };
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
        let (word_before, before_word, word_started) =
            std::mem::replace(&mut last_word, ("", Prev::Start, false));
        let start = i;
        let new_line = (prev_end..start).any(|j| line_end(b, j));
        let depth = (parens.len(), braces.len(), brackets);
        let was_bare = std::mem::take(&mut bare);
        // A line break after a value ends a statement, unless what follows goes on with it (an operator does)
        if new_line && prev == Prev::Value {
            // `let a` + line break: only `,` and `=` go on with the list
            if was_bare && !matches!(b[i], b',' | b'=') {
                declaring = None;
                prev = Prev::Start;
            } else if is_word(b, i) && !matches!(word_before, "let" | "var") {
                declaring = None;
            }
        }
        match b[i] {
            b'"' | b'\'' => {
                i = skip_string(b, i).0;
                prev = Prev::Value;
            }
            b'`' => {
                let (next, code) = template_text(i + 1);
                i = next;
                if code {
                    braces.push(Brace::Template);
                    prev = Prev::Operator;
                } else {
                    prev = Prev::Value;
                }
            }
            b'{' => {
                let body = value_body == Some(parens.len());
                if body {
                    value_body = None;
                }
                braces.push(if body || prev == Prev::Operator {
                    Brace::Value
                } else {
                    Brace::Block
                });
                i += 1;
                prev = Prev::Start;
            }
            b'}' => {
                i += 1;
                prev = match braces.pop() {
                    // The `}` that ends a `${…}`: the template's text goes on
                    Some(Brace::Template) => {
                        let (next, code) = template_text(i);
                        i = next;
                        if code {
                            braces.push(Brace::Template);
                            Prev::Operator
                        } else {
                            Prev::Value
                        }
                    }
                    Some(Brace::Value) => Prev::Value,
                    Some(Brace::Block) | None => Prev::Start,
                };
            }
            b';' => {
                i += 1;
                declaring = None;
                prev = Prev::Start;
            }
            // The next name of `let a, b`
            b',' => {
                i += 1;
                prev = Prev::Operator;
                bare = declaring == Some(depth);
            }
            b'/' => match matches!(prev, Prev::Start | Prev::Operator)
                .then(|| skip_regex(b, i))
                .flatten()
            {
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
                prev = if parens.pop() == Some(true) {
                    Prev::Start
                } else {
                    Prev::Value
                };
            }
            b'[' => {
                brackets += 1;
                i += 1;
                prev = Prev::Operator;
            }
            b']' => {
                brackets = brackets.saturating_sub(1);
                i += 1;
                prev = Prev::Value;
            }
            // `a++ / 2`: after a value on the same line, `++` leaves a value. Anywhere else it comes before one
            b'+' | b'-' if b.get(i + 1) == Some(&b[i]) => {
                i += 2;
                if new_line || prev != Prev::Value {
                    prev = Prev::Operator;
                }
            }
            // The body of an arrow function: a block, or an expression
            b'=' if b.get(i + 1) == Some(&b'>') => {
                i += 2;
                prev = Prev::Start;
            }
            // `label:` where a statement starts, in a block or at the top level: a statement follows. Any other `:`
            // (an object's property, `a ? b : c`, `case x:`) comes before an expression
            b':' => {
                i += 1;
                let label =
                    word_started && !matches!(braces.last(), Some(Brace::Value | Brace::Template));
                prev = if label { Prev::Start } else { Prev::Operator };
            }
            // The `#` of a private name: `this.#if(a) / 2` is a call, `#x in o` starts with a name
            b'#' => i += 1,
            b'.' => {
                i += 1;
                // `...` spreads an expression; `.` and `?.` name a property
                prev = if b[i..].starts_with(b"..") {
                    Prev::Operator
                } else {
                    Prev::Dot
                };
                while i < b.len() && b[i] == b'.' {
                    i += 1;
                }
            }
            _ if is_word(b, i) => {
                while is_word(b, i) {
                    i += 1;
                }
                let word = &src[start..i];
                let keyword = prev != Prev::Dot;
                if keyword {
                    name(start, i);
                }
                // Where a statement starts: after nothing, `;` or a block, or after a value that a line break ends. A
                // declaration is there, at the top level of the file
                let statement = prev == Prev::Start || (prev == Prev::Value && new_line);
                let top = braces.is_empty() && parens.is_empty() && brackets == 0;
                let declaration = match word {
                    "import" if statement && top => import_rest(b, i).map(|end| ("import", end)),
                    "export" if statement && top => {
                        export_rest(b, i).map(|end| ("export … from", end))
                    }
                    _ => None,
                };
                if let Some((form, end)) = declaration {
                    // Nothing goes on after the declaration's string: a statement starts
                    found.push(StaticImport {
                        line: line(start),
                        form,
                    });
                    i = end;
                    prev = Prev::Start;
                    prev_end = i;
                    continue;
                }
                // `function` or `class` where an expression is expected (`async function` too): its body ends a value.
                // After `export default` it is a declaration
                if keyword && matches!(word, "function" | "class") {
                    let expected = if word_before == "async" && !new_line {
                        before_word
                    } else {
                        prev
                    };
                    if expected == Prev::Operator && word_before != "default" {
                        value_body = Some(parens.len());
                    }
                }
                let entered = prev;
                // A name right after `let`, `var` or the `,` of their list
                bare = keyword
                    && (was_bare
                        || (matches!(word_before, "let" | "var") && declaring == Some(depth)));
                if keyword
                    && matches!(word, "let" | "var")
                    && (statement || word_before == "export")
                {
                    declaring = Some(depth);
                }
                prev = match word {
                    _ if !keyword => Prev::Value,
                    // A label: `break outer` + line break + `/re/`
                    _ if matches!(word_before, "break" | "continue") && !new_line => Prev::Start,
                    "of" if parens.last() != Some(&true) => Prev::Value,
                    _ if BEFORE_STATEMENT.contains(&word) => Prev::Start,
                    _ if BEFORE_EXPRESSION.contains(&word) => Prev::Operator,
                    _ => Prev::Value,
                };
                // The word stays the word before a `(` or a `:` only where it is a keyword or a name (`o.if (x)` is a
                // call). `for await (…)` is the `(` of a `for`
                last_word = match word {
                    _ if !keyword => ("", Prev::Start, false),
                    "await" if word_before == "for" => ("for", entered, false),
                    // `export default async function` is a declaration, as `export default function` is
                    "async" if word_before == "default" => (word, Prev::Start, false),
                    _ => (word, entered, statement),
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
    use super::{raw_fetches, static_imports, with_site_url};

    #[test]
    fn a_file_that_calls_site_url_gets_its_definition_and_no_other_does() {
        const START: &str = "const hermet=Object.freeze({siteUrl(u){";
        for (src, used) in [
            ("fetch(hermet.siteUrl(\"/api/cart\"))", true),
            (
                "const u = hermet\n  .siteUrl('/a'), v = `${hermet.siteUrl(\"/b\")}`",
                true,
            ),
            ("urls.map(hermet.siteUrl)", true),
            // Not a use: text, a comment, a regular expression, another object's property
            ("// hermet.siteUrl(\"/a\")\nlet a = 1", false),
            (
                "const s = \"hermet.siteUrl('/a')\" + `hermet.siteUrl`",
                false,
            ),
            ("const r = /hermet.siteUrl/", false),
            ("other.hermet.siteUrl('/a')", false),
            ("const hermet = 1; f('siteUrl')", false),
            ("hermet.siteUrls('/a')", false),
        ] {
            let with = with_site_url(src, "/blog").unwrap();
            if used {
                assert!(with.starts_with(START) && with.ends_with(src), "{with}");
                assert!(with.contains("return \"/blog\"+u"), "{with}");
                // The lines keep their numbers
                assert_eq!(with.matches('\n').count(), src.matches('\n').count());
            } else {
                assert!(
                    matches!(with, std::borrow::Cow::Borrowed(same) if same == src),
                    "{src}"
                );
            }
        }
        let with = with_site_url("#!x\nhermet.siteUrl('/')", "").unwrap();
        assert!(with.starts_with(&format!("#!x\n{START}")) && with.contains("return \"\"+u"));
        // A name of the file's own is not hidden, and does not hide the function
        for (src, line) in [
            ("hermet.siteUrl('/a');\nconst hermet = {}", 2),
            ("function f(hermet) { return hermet.siteUrl('/a') }", 1),
            ("hermet.track(); hermet.siteUrl('/a')", 1),
        ] {
            let why = with_site_url(src, "").unwrap_err();
            assert!(
                why.starts_with(&format!("line {line}: hermet is the name")),
                "{why}"
            );
        }
        assert!(with_site_url("hermet.siteUrl('/a'); const o = { hermet: 1 }", "").is_ok());
    }

    #[test]
    fn a_fetch_of_a_path_written_out_is_found() {
        assert_eq!(
            raw_fetches(
                "await fetch(\"/api/cart\", {})\nfetch(`/notes/${id}`)\nwindow.x = fetch( '/' )"
            ),
            [
                (1, "/api/cart".into()),
                (2, "/notes/".into()),
                (3, "/".into())
            ]
        );
        for no in [
            "fetch(hermet.siteUrl(\"/a\"))",
            "fetch(\"https://example.com/\")",
            "fetch(\"//example.com/\")",
            "fetch(url)",
            "// fetch(\"/a\")",
            "store.fetch(\"/a\")",
        ] {
            assert!(raw_fetches(no).is_empty(), "{no}");
        }
    }

    /// A file can end at any place, and its last word can be the one that is looked for
    #[test]
    fn a_file_that_ends_anywhere_is_read() {
        for no in [
            "const send = fetch",
            "export default fetch",
            "export default fetch\n",
            "fetch(",
            "fetch /* a",
        ] {
            assert!(raw_fetches(no).is_empty(), "{no}");
        }
        let all = "import a from \"/a\";\nfetch /* b */ ( `/c${ hermet . siteUrl (\"/d\") }` ); // e\nx = /f/g; y = hermet\n.siteUrl";
        for (end, _) in all.char_indices() {
            raw_fetches(&all[..end]);
            let _ = with_site_url(&all[..end], "/blog");
            static_imports(&all[..end]);
        }
        assert_eq!(
            with_site_url("export default hermet.siteUrl", "/blog").map(|js| js.contains("/blog")),
            Ok(true)
        );
    }

    fn forms(src: &str) -> Vec<(usize, &'static str)> {
        static_imports(src)
            .into_iter()
            .map(|s| (s.line, s.form))
            .collect()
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
        assert_eq!(
            forms("const a = 1;\n\nimport x from \"x\";\nexport * from \"y\";"),
            [(3, "import"), (4, "export … from")]
        );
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
            assert_eq!(
                static_imports(src).last().map(|s| s.form),
                Some("import"),
                "{src}"
            );
        }
        // A string goes on after a `\\` and a line break, CR LF included
        assert_eq!(
            forms("const s = \"a\\\r\n import x from 'x' \";\r\nimport \"y\";"),
            [(3, "import")]
        );
        assert_eq!(
            forms("const s = \"a\\\n import x from 'x' \";\nimport \"y\";"),
            [(3, "import")]
        );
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
        // A regular expression that starts a statement, after a line break ended the statement before it, after a
        // block or a label; and a `/` that divides the value a `}` ends
        for src in [
            "while (ready) {\n  break\n  /;import \"chart\"/.test(label);\n}",
            "outer: while (ready) {\n  continue outer\n  /;import \"chart\"/.test(label);\n}",
            "debugger\n/;import \"x\"/.test(s);",
            "a: { }\n/;import \"x\"/.test(s);",
            "a: { }/;import \"x\"/.test(s);",
            "do x++; while (x < 3)\n/;import \"x\"/.test(s);",
            "x = {} / 1; /;import \"x\"/.test(s);",
            "x = { a: { b: 1 } } / 1; /;import \"x\"/.test(s);",
            "x = function () {} / 1; /;import \"x\"/.test(s);",
            "x = async function ({ a } = {}) { return { a } } / 1; /;import \"x\"/.test(s);",
            "x = class extends Base {} / 1; /;import \"x\"/.test(s);",
            "x = new class { m() {} } / 1; /;import \"x\"/.test(s);",
            "y\n++/;import \"x\"/.lastIndex;",
            "const of = 4; of / 2; /;import \"x\"/.test(s);",
            "x = this.#if(a) / 2; /;import \"x\"/.test(s);",
            "x = y => /;import \"x\"/;",
            "x = y => { return 1 }\n/;import \"x\"/.test(s);",
            "class A extends /;import \"x\"/.constructor {}",
            "if (a) b(); else /;import \"x\"/.test(s);",
            // A name of `let` or `var` with nothing after it but a line break ends its statement
            "let z\n/;import \"x\"/.test(s);",
            "let z, w\n/;import \"x\"/.test(s);",
            "var q\n, w\n/;import \"x\"/.test(s);",
            "export let z\n/;import \"x\"/.test(s);",
            "let\nget\n/;import \"x\"/.test(s);",
            "export const k = 1\nlet z, w\n/;import \"x\"/.test(s);",
            "x.y\nlabel: {}\n/;import \"x\"/.test(s);",
            "export default async function h() {} /;import \"x\"/.test(s);",
            "export default\nasync function h() {} /;import \"x\"/.test(s);",
        ] {
            assert_eq!(forms(src), [], "{src}");
        }
        // After a declaration nothing goes on: a `/` on the next line starts a regular expression
        assert_eq!(
            forms("import \"x\"\n/;import \"x\"/.test(s);"),
            [(1, "import")]
        );
        assert_eq!(
            forms("import y from \"x\"\n/;import \"x\"/.test(s);"),
            [(1, "import")]
        );
        assert_eq!(forms("export * from \"x\"\n/;import \"x\"/.test(s);\nexport { a } from \"y\"\n/;import \"x\"/.test(s);"), [(1, "export … from"), (3, "export … from")]);
        // A declaration is at the top level of the file: nothing inside brackets is one, however it is written
        for src in [
            "function f() {\n  g();\n  import \"x\";\n}",
            "if (a) {\n  import x from \"x\";\n}",
            "f(\n  import \"x\"\n);",
            "x = [\n  import \"x\"\n];",
            "x = `${\n  import \"x\"\n}`;",
        ] {
            assert_eq!(forms(src), [], "{src}");
        }
        // After each of these, a declaration at the top level is still found
        for src in [
            "do x++; while (x < 3)\nimport \"x\";",
            "export default class {}\nimport \"x\";",
            "export default function () {}\nimport \"x\";",
            "export default { a: { b: 1 } }\nimport \"x\";",
            "const x = { a() { return [1, { b: `${c}` }] } }\nimport \"x\";",
            "const f = function () {};import \"x\";",
            "const f = () => { g() }\nimport \"x\";",
            "a: { b() }\nimport \"x\";",
            "class A { static x = /}/; m() { return /{/ } }\nimport \"x\";",
            "for await (const s of all) { f(s) }\nimport \"x\";",
            "export default async function g() {} import \"x\";",
            "x\nlabel: {} import \"x\";",
            "let a = 1, b\nimport \"x\";",
            "import a from \"a\" with { type: \"json\" }\nimport \"x\";",
        ] {
            assert_eq!(
                static_imports(src).last().map(|s| s.form),
                Some("import"),
                "{src}"
            );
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
        assert_eq!(
            forms("const a = b / c;\nimport x from \"x\"; const d = e / f;"),
            [(2, "import")]
        );
        assert_eq!(
            forms("const a = (b) / 2; const s = x[0] / 2;\nimport \"x\""),
            [(2, "import")]
        );
        // After a template literal and after `${…}`, code goes on
        assert_eq!(forms("const s = `a${b}c`;\nimport \"x\""), [(2, "import")]);
        assert_eq!(
            forms("const s = `${ {a: 1}.a }`;\nexport * from \"x\""),
            [(2, "export … from")]
        );
    }
}
