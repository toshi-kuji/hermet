//! Experiment (2026-11-21): bundle the site's Client Island JS into one external JS file (feature `experimental-island-bundle`).
//!
//! By default each Client Island is served as its own `<script type="module">`. Bundling reduces the JS the browser fetches
//! from the network on a first view that needs JS from one file per Client Island to one. The comparison on 2026-11-21 (plan 9.2, V9) decided not to make it the default
//! (no consistent improvement in FCP or in the time until Client Islands are usable, while enabling it adds about 20 seconds to the first build and about 82 crates of dependencies).
//! It is currently an experimental feature used in production by the shop; official support will be decided once another site has a concrete need.
//!
//! Each Client Island is wrapped in `(async () => { try { … } catch (e) { reportError(e); } })();`. Verified properties (2026-11-21, Chromium):
//! - Each Client Island has its own variable scope and does not collide with other Client Islands
//! - While one Client Island is in an `await`, later Client Islands can start initializing
//! - A runtime exception stops only that Client Island and becomes an `error` event through `reportError`
//! - `this` is `undefined` and `arguments` is still a ReferenceError (arrow functions, so the same as in the outer module)
//!
//! Execution order is not guaranteed to match separate modules. Work an earlier Client Island schedules with `queueMicrotask()`
//! runs before later Client Islands when they are separate modules, but in one bundle the later Client Islands' synchronous initialization runs first.
//!
//! A single syntax error breaks the whole bundle. So both the original Client Islands and the bundle are checked as ES Modules
//! (syntax, including early errors such as `let a; let a;`). Code whose meaning changes when wrapped is rejected at build time:
//! - `import` and `export` declarations: not allowed inside a function (even today, `import` is blocked by CSP, and `export` has no consumer)
//! - `import.meta`: its value changes from the Client Island file's URL to the bundle's URL
//! - A leading `#!` line: a syntax error once moved inside a function

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::SourceType;

/// Name of the bundle asset (`/assets/islands.<hash>.js`).
pub const BUNDLE_STEM: &str = "islands";

/// Parses `src` as an ES Module and returns any syntax error, including early errors. `None` if there is no problem.
fn module_problem(src: &str) -> Option<String> {
    module_check(src).err()
}

struct ModuleFacts {
    has_module_syntax: bool,
    has_import_meta: bool,
    has_hashbang: bool,
}

fn module_check(src: &str) -> Result<ModuleFacts, String> {
    let alloc = Allocator::default();
    let parsed = Parser::new(&alloc, src, SourceType::mjs()).parse();
    if let Some(e) = parsed.diagnostics.first() {
        return Err(e.to_string());
    }
    let semantic = SemanticBuilder::new()
        .with_check_syntax_error(true)
        .build(&parsed.program);
    if let Some(e) = semantic.diagnostics.first() {
        return Err(e.to_string());
    }
    Ok(ModuleFacts {
        has_module_syntax: parsed.module_record.has_module_syntax,
        has_import_meta: !parsed.module_record.import_metas.is_empty(),
        has_hashbang: parsed.program.hashbang.is_some(),
    })
}

/// Checks an original Client Island. Only code that parses as an ES Module and keeps its meaning when wrapped passes.
pub fn check_island(script: &str) -> Result<(), String> {
    let facts = module_check(script)
        .map_err(|e| format!("cannot parse the Client Island <script> as an ES module: {e}"))?;
    if facts.has_module_syntax {
        return Err("import and export declarations are not allowed when Client Island JS is bundled (experimental-island-bundle)".into());
    }
    if facts.has_import_meta {
        return Err("import.meta is not allowed when Client Island JS is bundled (experimental-island-bundle); its value would become the bundle URL".into());
    }
    if facts.has_hashbang {
        return Err("a leading #! line is not allowed when Client Island JS is bundled (experimental-island-bundle)".into());
    }
    Ok(())
}

/// Wraps one Client Island as a section of the bundle. Adds a newline after the body so it closes even if the last line is a comment.
fn wrap(name: &str, body: &str) -> String {
    format!("// island: {name}\n(async () => {{ try {{\n{body}\n}} catch (e) {{ reportError(e); }} }})();\n")
}

/// Bundles the Client Islands (name and JS) into one, in order. The bundle is also checked as an ES Module; if it does not parse, returns which Client Island broke it.
pub fn bundle(islands: &[(String, String)]) -> Result<String, String> {
    let out: String = islands
        .iter()
        .map(|(name, body)| wrap(name, body))
        .collect();
    if let Some(e) = module_problem(&out) {
        // Which Client Island: check each wrapped section on its own
        let culprit = islands
            .iter()
            .find(|(name, body)| module_problem(&wrap(name, body)).is_some())
            .map(|(name, _)| name.as_str());
        return Err(match culprit {
            Some(name) => format!("after bundling the Client Island JS, the section for {name} does not parse as an ES module: {e}"),
            None => format!("after bundling, the Client Island JS does not parse as an ES module: {e}"),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn isl(name: &str, body: &str) -> (String, String) {
        (name.to_string(), body.to_string())
    }

    #[test]
    fn bundles_and_keeps_each_island_in_its_own_scope() {
        let out = bundle(&[
            isl(
                "a",
                "const shared = 1; await new Promise((r) => setTimeout(r, 1));",
            ),
            isl("b", "const shared = 2; // last line is a comment"),
        ])
        .unwrap();
        assert_eq!(out.matches("(async () => { try {").count(), 2, "{out}");
        assert!(out.starts_with("// island: a\n"), "{out}");
        assert!(out.contains("// island: b\n"), "{out}");
        assert!(module_problem(&out).is_none());
    }

    #[test]
    fn original_islands_must_be_modules_that_survive_wrapping() {
        assert!(
            check_island("customElements.define('x-a', class extends HTMLElement {});").is_ok()
        );
        assert!(check_island("await fetch('/api/x');").is_ok());
        for bad in [
            "log.push('x';",                     // syntax error
            "let a; let a;",                     // early error (duplicate declaration)
            "with (a) {}",                       // modules are strict
            "break;",                            // break outside a loop
            "return;", // top-level return (would pass once moved inside a function)
            "import './x.js';", // import declaration
            "export const x = 1;", // export declaration
            "const u = import.meta.url;", // value changes
            "#!/usr/bin/env node\nconst a = 1;", // syntax error once moved inside a function
        ] {
            assert!(check_island(bad).is_err(), "{bad}");
        }
    }

    /// The build finds static imports with a scanner (`hermet_syntax::js`), which every site runs without the parser. Here,
    /// where the parser is, the two are compared: on code that is a module, the scanner reports a declaration exactly
    /// when the parser reads one that names another file.
    #[test]
    fn the_static_import_scanner_agrees_with_the_parser() {
        for src in [
            "import x from \"x\";",
            "import \"x\"",
            "import x, { y as z } from 'x'; import * as ns from \"y\";",
            "import\u{a0}x from \"x\";",
            "import\u{feff}{ a }\u{3000}from\u{2003}\"x\";",
            "import { \"a-b\" as c } from \"x\";",
            "import defer * as ns from \"x\";",
            "export * from \"x\";",
            "export * as ns from \"x\";",
            "export * as \"a b\" from \"x\";",
            "export { /* } */ a } from \"x\";",
            "export { \"}\" as a } from \"x\";",
            "export {} from \"x\"",
            "const a = 1\nimport x from \"x\"",
            "a++\nimport x from \"x\"",
            "function f() {}import x from \"x\"",
            "const s = \"a\\\r\n b\";\r\nimport \"y\";",
            "const a = 1; export { a }; export default a; export const b = 2;",
            "const a = 1; export { a }\nconst from = \"x\";",
            "let ready, label; if (ready) /import chart/.test(label);",
            "let label; const result = await /import chart/.test(label);",
            "let ready, label; if (ready) /import \"x\"/.test(label);",
            "let more, next; while (more) /; import x from \"x\"/.test(next());",
            "let all, n; for (const s of all) /;import \"x\"/.test(s) && n++;",
            "let all; for await (const s of all) /;import \"x\"/.test(s);",
            "let a, s, g; if (a) {}\n/;import \"x\"/.test(s);\nfunction f() {}/;import \"x\"/.test(s) && g();",
            "let a, b; a++ / 2 + b / 3; const s = \"import 'x'\";",
            "export default /;import \"x\"/;",
            "let ready, label; while (ready) {\n  break\n  /;import \"chart\"/.test(label);\n}",
            "let ready, label; outer: while (ready) {\n  continue outer\n  /;import \"chart\"/.test(label);\n}",
            "let s; debugger\n/;import \"x\"/.test(s);",
            "let s; a: { }\n/;import \"x\"/.test(s);",
            "let s; a: { }/;import \"x\"/.test(s);",
            "let s, x = 0; do x++; while (x < 3)\n/;import \"x\"/.test(s);",
            "let s, x; x = {} / 1; /;import \"x\"/.test(s);",
            "let s, x; x = { a: { b: 1 } } / 1; /;import \"x\"/.test(s);",
            "let s, x; x = function () {} / 1; /;import \"x\"/.test(s);",
            "let s, x; x = async function ({ a } = {}) { return { a } } / 1; /;import \"x\"/.test(s);",
            "let s, x; class Base {} x = class extends Base {} / 1; /;import \"x\"/.test(s);",
            "let s, x; x = new class { m() {} } / 1; /;import \"x\"/.test(s);",
            "let y\n++/;import \"x\"/.lastIndex;",
            "let s; const of = 4; of / 2; /;import \"x\"/.test(s);",
            "class C { #if(a) { return a } m(a, s) { const x = this.#if(a) / 2; /;import \"x\"/.test(s); return x } }",
            "let x; x = y => /;import \"x\"/;",
            "let x, s; x = y => { return 1 }\n/;import \"x\"/.test(s);",
            "class A extends /;import \"x\"/.constructor {}",
            "let a, s; function b() {} if (a) b(); else /;import \"x\"/.test(s);",
            "let s; let z\n/;import \"x\"/.test(s);",
            "let s; let z, w\n/;import \"x\"/.test(s);",
            "let s; var q\n, w\n/;import \"x\"/.test(s);",
            "let s; export let z\n/;import \"x\"/.test(s);",
            "let s; let\nget\n/;import \"x\"/.test(s);",
            "let s; export const k = 1\nlet z, w\n/;import \"x\"/.test(s);",
            "let s, x = {}; x.y\nlabel: {}\n/;import \"x\"/.test(s);",
            "let s; export default async function h() {} /;import \"x\"/.test(s);",
            "let s; export default\nasync function h() {} /;import \"x\"/.test(s);",
            "let s; import \"x\"\n/;import \"x\"/.test(s);",
            "let s; export * from \"x\"\n/;import \"x\"/.test(s);",
            "export default async function g() {} import \"x\";",
            "let x; x\nlabel: {} import \"x\";",
            "let a = 1, b\nimport \"x\";",
            "let x = 0; do x++; while (x < 3)\nimport \"x\";",
            "export default class {}\nimport \"x\";",
            "export default function () {}\nimport \"x\";",
            "let c; export default { a: { b: 1 } }\nimport \"x\";",
            "let c; const x = { a() { return [1, { b: `${c}` }] } }\nimport \"x\";",
            "const f = function () {};import \"x\";",
            "function g() {} const f = () => { g() }\nimport \"x\";",
            "function b() {} a: { b() }\nimport \"x\";",
            "class A { static x = /}/; m() { return /{/ } }\nimport \"x\";",
            "let all; function f() {} for await (const s of all) { f(s) }\nimport \"x\";",
            "const m = await import(\"chart\"); const u = import.meta.url; import(\"x\").then((m) => m.default);",
            "const o = { import: 1, export: 2 }; o.import; o?.import(1); o.export * 2; class A { import() {} export() {} }",
            "const s = `a ${ f({ b: `inner ${1} import x from \"x\"` }) } import y from \"y\"`; function f() {}",
            "const r = /[/\"]import \"x\"/.test(`import \"x\"`); // import \"x\"\n/* import \"x\" */",
        ] {
            let alloc = Allocator::default();
            let parsed = Parser::new(&alloc, src, SourceType::mjs()).parse();
            assert!(parsed.diagnostics.is_empty(), "the example is not a module: {src}: {:?}", parsed.diagnostics);
            let names_a_file = !parsed.module_record.requested_modules.is_empty();
            assert_eq!(!hermet_syntax::js::static_imports(src).is_empty(), names_a_file, "{src}");
        }
    }

    #[test]
    fn the_bundle_itself_is_checked() {
        // Forms that fail the original Client Island check are also stopped by the bundle check alone (verified on the final output)
        let err = bundle(&[
            isl("ok", "const a = 1;"),
            isl("shebang", "#!/usr/bin/env node\nconst b = 1;"),
        ])
        .unwrap_err();
        assert!(err.contains("shebang"), "{err}");
        let err =
            bundle(&[isl("ok", "const a = 1;"), isl("exp", "export const b = 1;")]).unwrap_err();
        assert!(err.contains("exp"), "{err}");
    }
}
