//! `hermet::template!(View, "pages/product.html")` (plan 10.1), and `hermet::html!("pages/about.html")`, a page made of
//! an HTML file alone.
//!
//! Reads the HTML file at compile time and turns the literal parts into `&'static str` and each `{field}` into
//! a field reference on the view type. A misspelled field or an insertion of the wrong type becomes a compile error,
//! because the Rust compiler checks the generated code.
//!
//! No syn or quote. The input is just "type name, string", so the standard proc_macro is enough.

use hermet_syntax::{
    check_comments, data_islands, extract_scripts_mapped, is_document, parse_template_with_offsets,
    placeholder_nesting, scope_file, template_language, Part,
};
use proc_macro::{Delimiter, Group, Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};

mod cldr_direction;
mod form;
mod locale;

/// `#[derive(hermet::FormInput)]`: a form's input as a struct, with rules on its fields (`#[field(required, max = 100)]`).
/// What can be written is on `hermet::FormInput`.
#[proc_macro_derive(FormInput, attributes(field, form))]
pub fn form_input(input: TokenStream) -> TokenStream {
    match form::expand(input) {
        Ok(code) => code.parse().expect("the generated impl is Rust"),
        Err(problem) => error_at(&problem.msg, problem.at),
    }
}

/// `#[derive(hermet::Locale)]`: the languages of a site, one variant per language (Issue #302). The tag, the prefix and the
/// direction of each are decided here, at compile time, and the impl holds only the result. What can be written is on
/// `hermet::Locale`.
#[proc_macro_derive(Locale, attributes(locale))]
pub fn locale(input: TokenStream) -> TokenStream {
    match locale::expand(input) {
        Ok(code) => code.parse().expect("the generated impl is Rust"),
        Err(problem) => error_at(&problem.msg, problem.at),
    }
}

/// `#[hermet::build_time]` on a page's `load`: the function runs only at build time, in the render program.
///
/// ```ignore
/// #[hermet::build_time]
/// pub async fn load(ctx: context::BundledPage) -> Result<Option<Note>> {
///     let body = hermet::built_html(convert(ctx.params().require("slug")?)).map_err(worker::Error::RustError)?;
///     Ok(Some(Note { body }))
/// }
/// ```
///
/// The body is compiled natively only, so it can call what the Worker's Wasm does not have (`hermet::built_html`,
/// written with its path as above: a `use` of it at the top of the file would not compile for the Worker). In the
/// Worker's build the function is still there, with the same name and type, so the manifest that names it compiles; if
/// it were called there it would return an error that says the `load` is for build time only.
///
/// The page is still declared as generated in the manifest (`.prerender()`, `.prerender_each(paths)`). `Page::at`
/// sees the mark: a page rendered on request with such a `load` stops the manifest at startup, also through
/// `.layout(f)`.
///
/// For an `async fn` without type parameters that says what it returns.
#[proc_macro_attribute]
pub fn build_time(attr: TokenStream, item: TokenStream) -> TokenStream {
    const USAGE: &str = "#[hermet::build_time] goes on a page's load: `async fn load(…) -> hermet::Result<…> { … }`, without type parameters";
    if let Some(first) = attr.into_iter().next() {
        return error_at("#[hermet::build_time] takes no argument", first.span());
    }
    let tokens: Vec<TokenTree> = item.into_iter().collect();
    let is = |t: &TokenTree, word: &str| matches!(t, TokenTree::Ident(i) if i.to_string() == word);
    let Some(at) = tokens.iter().position(|t| is(t, "async")) else {
        return error_at(
            USAGE,
            tokens.first().map_or_else(Span::call_site, |t| t.span()),
        );
    };
    // async fn <name> ( … ) -> <type> { … }
    let (name, args, body) = match (
        tokens.get(at + 1),
        tokens.get(at + 2),
        tokens.get(at + 3),
        tokens.last(),
    ) {
        (
            Some(f),
            Some(TokenTree::Ident(name)),
            Some(TokenTree::Group(args)),
            Some(TokenTree::Group(body)),
        ) if is(f, "fn")
            && args.delimiter() == Delimiter::Parenthesis
            && body.delimiter() == Delimiter::Brace
            && tokens.len() > at + 4 =>
        {
            (name, args, body)
        }
        _ => return error_at(USAGE, tokens[at].span()),
    };
    let returns = &tokens[at + 4..tokens.len() - 1];
    let arrow = matches!((returns.first(), returns.get(1)), (Some(TokenTree::Punct(a)), Some(TokenTree::Punct(b))) if a.as_char() == '-' && b.as_char() == '>');
    if !arrow || returns.len() < 3 || returns.iter().any(|t| is(t, "where")) {
        return error_at(USAGE, name.span());
    }
    let ty: TokenStream = returns[2..].iter().cloned().collect();

    let mut out: TokenStream = tokens[..at].iter().cloned().collect();
    // The function's own tokens keep their spans, so a mistake in the body is reported where it was written
    let head: TokenStream = format!("fn {name}").parse().expect("a function name");
    out.extend(head);
    out.extend([TokenTree::Group(args.clone())]);
    out.extend(
        "-> ::hermet::BuildTimeLoad<impl ::core::future::Future<Output = "
            .parse::<TokenStream>()
            .unwrap(),
    );
    out.extend(ty.clone());
    out.extend(">>".parse::<TokenStream>().unwrap());

    let mut inner = TokenStream::new();
    let call = |block: TokenStream| {
        let mut c: TokenStream = "::hermet::__build_time_load::<".parse().unwrap();
        c.extend(ty.clone());
        c.extend(", _>".parse::<TokenStream>().unwrap());
        let mut arg: TokenStream = "async move".parse().unwrap();
        arg.extend([TokenTree::Group(Group::new(Delimiter::Brace, block))]);
        c.extend([TokenTree::Group(Group::new(Delimiter::Parenthesis, arg))]);
        c
    };
    inner.extend(
        "#[cfg(not(target_arch = \"wasm32\"))]"
            .parse::<TokenStream>()
            .unwrap(),
    );
    inner.extend([TokenTree::Group(Group::new(
        Delimiter::Brace,
        call(body.stream()),
    ))]);
    // The Worker's build: the arguments are taken and not used
    inner.extend(
        "#[cfg(target_arch = \"wasm32\")]"
            .parse::<TokenStream>()
            .unwrap(),
    );
    let stand_in: TokenStream = format!(
        "::core::result::Result::Err(::hermet::__build_time_only({:?}))",
        name.to_string()
    )
    .parse()
    .unwrap();
    inner.extend([TokenTree::Group(Group::new(
        Delimiter::Brace,
        call(stand_in),
    ))]);
    let mut whole: TokenStream =
        "#[cfg_attr(target_arch = \"wasm32\", allow(unused_variables, unused_mut))]"
            .parse()
            .unwrap();
    whole.extend(out);
    whole.extend([TokenTree::Group(Group::new(Delimiter::Brace, inner))]);
    whole
}

#[proc_macro]
pub fn template(input: TokenStream) -> TokenStream {
    let error = |p: Problem| match p.at {
        Some(span) => error_at(&p.msg, span),
        None => format!("compile_error!({:?});", p.msg).parse().unwrap(),
    };
    match expand(input) {
        // A mistake in islands { … } still gives the template's impls, so the compiler reports only that mistake
        Ok((code, problem, islands_impl)) => {
            let mut out: TokenStream = code
                .parse()
                .expect("cannot parse the code generated by hermet::template!");
            out.extend(islands_impl);
            out.extend(problem.map(error));
            out
        }
        Err(p) => error(p),
    }
}

/// `hermet::html!("pages/about.html")`: a page made of an HTML file alone, as the second argument of `Page::at`.
///
/// ```ignore
/// // about.html has only the content: it goes in the site's layout
/// .page(Page::at("/about", hermet::html!("pages/about.html")).layout(layout).prerender())
/// // terms.html is a whole document (<!doctype html> … </html>): no layout
/// .page(Page::at("/terms", hermet::html!("pages/terms.html")).prerender())
/// ```
///
/// The file is read, checked and bound as `hermet::template!` does it, to a type without fields that only this call
/// sees, and the macro gives `Page::at` a `load` that returns it. So the page is one given as a `load`: `.layout(f)`,
/// `.cache(…)`, `.until_deploy()`, `.prerender()` and `.prerender_each(paths)` follow as for any other, a fragment
/// without `.layout(f)` does not compile, and a page generated at build time is not in the Worker.
///
/// The file takes no value and wires no Server Island: a `{field}` or a `data-island` placeholder stops the build and
/// says to write a type and a `load`. Its text, its `<style>`, the elements of Client Islands and `{hermet:head}` are the
/// file's own, and stay.
#[proc_macro]
pub fn html(input: TokenStream) -> TokenStream {
    const USAGE: &str = "usage: hermet::html!(\"pages/about.html\"), as the second argument of Page::at: the path of one HTML file, relative to src/";
    let mut tokens = input.into_iter();
    let rel = match (tokens.next(), tokens.next(), tokens.next()) {
        // One string, and at most a comma after it
        (Some(TokenTree::Literal(lit)), comma, None)
            if comma.as_ref().map_or(
                true,
                |t| matches!(t, TokenTree::Punct(p) if p.as_char() == ','),
            ) =>
        {
            let s = lit.to_string();
            (s.starts_with('"') && s.ends_with('"') && s.len() >= 2 && !s.contains('\\'))
                .then(|| s[1..s.len() - 1].to_string())
        }
        _ => None,
    };
    let ty = alone_type(rel.as_deref());
    let load = format!("async fn {ALONE_LOAD}() -> ::hermet::Result<{ty}> {{ ::core::result::Result::Ok({ty}) }} {ALONE_LOAD}");
    let expanded = match rel {
        Some(rel) => expand_file(&ty, &rel, None, None, true),
        None => Err(USAGE.into()),
    };
    let items = match expanded {
        Ok((code, problem, islands_impl)) => {
            let mut items: TokenStream =
                format!("#[allow(non_camel_case_types)] struct {ty}; {code}")
                    .parse()
                    .expect("cannot parse the code generated by hermet::html!");
            items.extend(islands_impl);
            items.extend(problem.map(|p| error_at(&p.msg, p.at.unwrap_or_else(Span::call_site))));
            items
        }
        // The one error, and a page that asks for nothing more: whatever follows Page::at(…) still compiles, so the
        // compiler reports the file's problem alone
        Err(p) => {
            let mut items = error_at(&p.msg, p.at.unwrap_or_else(Span::call_site));
            items.extend(
                format!(
                    "#[allow(non_camel_case_types)] struct {ty}; impl ::hermet::Template for {ty} {{ fn __hermet_render(&self, _out: &mut ::std::string::String) {{}} }} impl ::hermet::DocumentTemplate for {ty} {{}} impl ::hermet::Islands for {ty} {{}}"
                )
                .parse::<TokenStream>()
                .unwrap(),
            );
            items
        }
    };
    let mut block = items;
    block.extend(load.parse::<TokenStream>().unwrap());
    TokenTree::Group(Group::new(Delimiter::Brace, block)).into()
}

/// A compile error, at `at` when it is known (an entry of the `islands { … }` block), else at the macro call.
struct Problem {
    msg: String,
    at: Option<Span>,
}

impl From<String> for Problem {
    fn from(msg: String) -> Self {
        Problem { msg, at: None }
    }
}
impl From<&str> for Problem {
    fn from(msg: &str) -> Self {
        Problem {
            msg: msg.to_string(),
            at: None,
        }
    }
}

/// `compile_error!("…");` with every token at `span`, so the compiler points at that entry.
fn error_at(msg: &str, span: Span) -> TokenStream {
    let mut lit = Literal::string(msg);
    lit.set_span(span);
    let mut bang = Punct::new('!', Spacing::Alone);
    bang.set_span(span);
    let mut group = Group::new(Delimiter::Parenthesis, TokenTree::Literal(lit).into());
    group.set_span(span);
    let mut semi = Punct::new(';', Spacing::Alone);
    semi.set_span(span);
    [
        TokenTree::Ident(Ident::new("compile_error", span)),
        TokenTree::Punct(bang),
        TokenTree::Group(group),
        TokenTree::Punct(semi),
    ]
    .into_iter()
    .collect()
}

/// One entry of `islands { "cart": cart::render, … }`: the placeholder's name, where it is written, and the render function's path.
struct Wired {
    name: String,
    at: Span,
    /// The path as the site wrote it (its tokens keep their spans)
    render: TokenStream,
    /// `with query("sort", "page")`: the names of the page's query this Island receives (plan 7.2)
    query: Option<Vec<String>>,
}

/// Reads what follows `with` in an entry: `query("sort", "page")`. At least one name, each a plain non-empty string, none twice.
fn with_query(
    with: &TokenTree,
    tokens: &mut std::iter::Peekable<proc_macro::token_stream::IntoIter>,
) -> Result<Vec<String>, Problem> {
    const USAGE: &str = "after the render function, write with query(\"sort\", \"page\"): the names of the page's query this Island receives, as its fourth argument (hermet::Query)";
    match tokens.next() {
        Some(TokenTree::Ident(kw)) if kw.to_string() == "query" => {}
        other => {
            return Err(Problem {
                msg: USAGE.into(),
                at: Some(other.map_or(with.span(), |t| t.span())),
            })
        }
    }
    let group = match tokens.next() {
        Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis => g,
        other => {
            return Err(Problem {
                msg: USAGE.into(),
                at: Some(other.map_or(with.span(), |t| t.span())),
            })
        }
    };
    let mut names: Vec<String> = Vec::new();
    let mut inner = group.stream().into_iter();
    while let Some(token) = inner.next() {
        let TokenTree::Literal(lit) = &token else {
            return Err(Problem {
                msg: USAGE.into(),
                at: Some(token.span()),
            });
        };
        let s = lit.to_string();
        if !(s.starts_with('"') && s.ends_with('"') && s.len() >= 2) || s.contains('\\') {
            return Err(Problem {
                msg: USAGE.into(),
                at: Some(lit.span()),
            });
        }
        let name = s[1..s.len() - 1].to_string();
        if name.is_empty() {
            return Err(Problem { msg: "a query name cannot be empty: write the name as it is in the URL, as in with query(\"sort\")".into(), at: Some(lit.span()) });
        }
        if names.contains(&name) {
            return Err(Problem {
                msg: format!("the query name \"{name}\" is written twice: name each one once"),
                at: Some(lit.span()),
            });
        }
        names.push(name);
        match inner.next() {
            None => break,
            Some(TokenTree::Punct(p)) if p.as_char() == ',' => {}
            Some(other) => {
                return Err(Problem {
                    msg: USAGE.into(),
                    at: Some(other.span()),
                })
            }
        }
    }
    if names.is_empty() {
        return Err(Problem { msg: "with query() names no query: an Island that takes none is written without it (\"cart\": cart::render), taking context::ServerIsland".into(), at: Some(group.span()) });
    }
    // The entry ends here: a comma or the end of the block
    match tokens.next() {
        None => {}
        Some(TokenTree::Punct(p)) if p.as_char() == ',' => {}
        Some(other) => {
            return Err(Problem {
                msg: USAGE.into(),
                at: Some(other.span()),
            })
        }
    }
    Ok(names)
}

/// Reads `islands { "name": path, … }` (prototype, 2026-11-26).
fn islands_block(group: &Group) -> Result<Vec<Wired>, Problem> {
    const USAGE: &str = "write the Islands as islands { \"cart\": crate::components::cart::render, … }: the name in data-island=\"…\", a colon, and the render function";
    let mut out = Vec::new();
    let mut tokens = group.stream().into_iter().peekable();
    while let Some(token) = tokens.next() {
        let TokenTree::Literal(lit) = &token else {
            return Err(Problem {
                msg: USAGE.into(),
                at: Some(token.span()),
            });
        };
        let s = lit.to_string();
        if !(s.starts_with('"') && s.ends_with('"') && s.len() > 2) || s.contains('\\') {
            return Err(Problem {
                msg: USAGE.into(),
                at: Some(lit.span()),
            });
        }
        let name = s[1..s.len() - 1].to_string();
        match tokens.next() {
            Some(TokenTree::Punct(p)) if p.as_char() == ':' => {}
            _ => {
                return Err(Problem {
                    msg: USAGE.into(),
                    at: Some(lit.span()),
                })
            }
        }
        // The render function is a path: names joined by ::, with an optional leading :: (crate::components::cart::render).
        // An expression (a closure, a call, a half-written path) is stopped here, at its first token, with how to write it
        const PATH: &str = "an Island's render function is written as its path (crate::components::cart::render): a function, not a closure or other expression. Write the function in a component and name it here";
        let mut render: Vec<TokenTree> = Vec::new();
        let mut expect_name = true;
        let mut query = None;
        while let Some(t) = tokens.peek().cloned() {
            match &t {
                // `with query(…)` after the path (a path segment named `with` is still a name: it comes where a name is expected)
                TokenTree::Ident(kw) if !expect_name && kw.to_string() == "with" => {
                    tokens.next();
                    query = Some(with_query(&t, &mut tokens)?);
                    break;
                }
                TokenTree::Punct(p) if p.as_char() == ',' => {
                    tokens.next();
                    break;
                }
                TokenTree::Ident(_) if expect_name => expect_name = false,
                TokenTree::Punct(p) if p.as_char() == ':' && p.spacing() == Spacing::Joint => {
                    // the first half of ::, which must be followed by its second half and then a name
                    tokens.next();
                    match tokens.peek() {
                        Some(TokenTree::Punct(q))
                            if q.as_char() == ':' && (render.is_empty() || !expect_name) => {}
                        _ => {
                            return Err(Problem {
                                msg: PATH.into(),
                                at: Some(t.span()),
                            })
                        }
                    }
                    render.push(t);
                    let second = tokens.next().unwrap();
                    render.push(second);
                    expect_name = true;
                    continue;
                }
                _ => {
                    return Err(Problem {
                        msg: PATH.into(),
                        at: Some(t.span()),
                    })
                }
            }
            render.push(tokens.next().unwrap());
        }
        if render.is_empty() || expect_name {
            let at = render.last().map_or(lit.span(), |t| t.span());
            return Err(Problem {
                msg: PATH.into(),
                at: Some(at),
            });
        }
        out.push(Wired {
            name,
            at: lit.span(),
            render: render.into_iter().collect(),
            query,
        });
    }
    Ok(out)
}

fn expand(input: TokenStream) -> Result<(String, Option<Problem>, TokenStream), Problem> {
    const USAGE: &str = "usage: hermet::template!(View, \"pages/product.html\"); or, with its Server Islands, hermet::template!(View, \"pages/product.html\", islands { \"cart\": cart::render })";
    let mut tokens = input.into_iter();
    let ty = match tokens.next() {
        Some(TokenTree::Ident(ident)) => ident.to_string(),
        _ => return Err(USAGE.into()),
    };
    match tokens.next() {
        Some(TokenTree::Punct(p)) if p.as_char() == ',' => {}
        _ => return Err(USAGE.into()),
    }
    let rel = match tokens.next() {
        Some(TokenTree::Literal(lit)) => {
            let s = lit.to_string();
            if !(s.starts_with('"') && s.ends_with('"') && s.len() >= 2) || s.contains('\\') {
                return Err(USAGE.into());
            }
            s[1..s.len() - 1].to_string()
        }
        _ => return Err(USAGE.into()),
    };
    // islands { … } (prototype, 2026-11-26)
    // A mistake in the islands { … } block (or after it) is reported after the template is read, together with its impls,
    // so it is the only error the compiler shows
    let mut block_problem = None;
    let mut has_block = false;
    let wired = match (tokens.next(), tokens.next(), tokens.next()) {
        (None, ..) => None,
        (Some(TokenTree::Punct(p)), None, None) if p.as_char() == ',' => None,
        (Some(TokenTree::Punct(p)), Some(TokenTree::Ident(kw)), Some(TokenTree::Group(g)))
            if p.as_char() == ','
                && kw.to_string() == "islands"
                && g.delimiter() == Delimiter::Brace =>
        {
            has_block = true;
            match islands_block(&g) {
                Ok(entries) => Some((entries, g.span())),
                Err(p) => {
                    block_problem = Some(p);
                    None
                }
            }
        }
        _ => return Err(USAGE.into()),
    };
    // Nothing after the block but one optional comma: a second block, or anything else, is a mistake to report, not to ignore
    if has_block {
        let extra = match (tokens.next(), tokens.next()) {
            (None, _) => None,
            (Some(TokenTree::Punct(p)), None) if p.as_char() == ',' => None,
            (Some(TokenTree::Punct(p)), Some(extra)) if p.as_char() == ',' => Some(Problem { msg: format!("nothing may follow islands {{ … }}: put every Island in the one block ({USAGE})"), at: Some(extra.span()) }),
            (Some(extra), _) => Some(Problem { msg: format!("nothing may follow islands {{ … }} ({USAGE})"), at: Some(extra.span()) }),
        };
        block_problem = block_problem.or(extra);
    }

    expand_file(&ty, &rel, wired, block_problem, false)
}

/// The impls of `ty` for the template at `rel` (relative to `src/`): what `hermet::template!` gives, after its arguments
/// are read. `alone` is `hermet::html!`: the type has no field and no `islands { … }` block, so a file that needs either
/// stops here, with what to write instead.
fn expand_file(
    ty: &str,
    rel: &str,
    wired: Option<(Vec<Wired>, Span)>,
    block_problem: Option<Problem>,
    alone: bool,
) -> Result<(String, Option<Problem>, TokenStream), Problem> {
    // Only the canonical path relative to src/ is accepted (2026-11-18). Local class names are derived from this path string, so
    // writing "./pages/A.html" or "pages//A.html" for the same file gives a different name than the build (the CSS side), and styles do not apply
    if !valid_rel(rel) {
        return Err(format!("{rel}: write the path relative to src/ (no leading / or ./, and no //, .., or \\; for example \"pages/product.html\")").into());
    }
    // A template must be a .html file (2026-11-26). The build reads only .html files under src/: from another name (.htm,
    // .tpl) the macro would render the HTML, but its <script> would not become an asset and its CSS would not be collected,
    // with no error anywhere
    if !html_rel(rel) {
        return Err(format!("{rel}: a template must be a .html file under src/ (the build reads only .html files: from another name, its <script> and CSS would be silently left out)").into());
    }
    let root = std::env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?;
    let path = std::path::Path::new(&root).join("src").join(rel);
    let src = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;

    check_comments(&src).map_err(|e| format!("{rel}:{}: {}", e.line, e.msg))?;
    // The build extracts the <script> of files under components/ as hashed assets (hermet-build)
    // Removing them shifts the lines up, so line numbers in later errors are mapped back to the original file
    let extracted = extract_scripts_mapped(&src);
    let line = |l: usize| extracted.original_line(l);
    let (html, scripts) = (&extracted.html, &extracted.scripts);
    if !scripts.is_empty() && !rel.starts_with("components/") {
        return Err(format!("{rel}: <script> is only allowed in files under components/ (put the JS in a component and use its element here)").into());
    }
    // Remove Light DOM <style> and rewrite local classes in class attributes (plan 11.1, D39).
    // The build rewrites the CSS side with the same function, so the names always match. <style> lines are kept as newlines, so line numbers do not shift
    let html = scope_file(rel, html)
        .map_err(|e| format!("{rel}:{}: {}", line(e.line), e.msg))?
        .html;
    let (parts, offsets) = parse_template_with_offsets(&html)
        .map_err(|e| format!("{rel}:{}: {}", line(e.line), e.msg))?;
    // {hermet:lang} and {hermet:dir} write the language of a page of a site with languages: the Cargo feature `locales`
    #[cfg(not(feature = "locales"))]
    if let Some((part, at)) = parts
        .iter()
        .filter(|part| !matches!(part, Part::Lit(_)))
        .zip(&offsets)
        .find(|(part, _)| matches!(part, Part::PageLang | Part::PageDir | Part::LangField))
    {
        let name = match part {
            Part::PageLang => "lang",
            Part::PageDir => "dir",
            _ => "lang-field",
        };
        return Err(format!(
            "{rel}:{}: {{hermet:{name}}} requires the `locales` feature of hermet.\nEnable it on the hermet dependency in Cargo.toml:\nfeatures = [\"locales\"]",
            line(html[..*at].matches('\n').count() + 1)
        )
        .into());
    }

    // The Server Island placeholders: data-island outside <template> (a browser does not search there, so nothing would fill
    // it), with the line each is on. The same function the Shared Renderer checks the rendered page with (hermet-syntax)
    let found: Vec<(&str, usize)> = data_islands(&html)
        .into_iter()
        .map(|name| {
            let at = name.as_ptr() as usize - html.as_ptr() as usize;
            (name, line(html[..at].matches('\n').count() + 1))
        })
        .collect();
    if alone {
        // A value has nowhere to come from, and an Island has no declaration to be wired in. Everything else a template
        // may hold is the file's own: its text, its <style>, the elements of Client Islands, {hermet:head}
        // The line is the one of the placeholder the parser found: the same text may be in a comment before it
        let field = parts
            .iter()
            .filter(|part| !matches!(part, Part::Lit(_)))
            .zip(&offsets)
            .find_map(|(part, at)| match part {
                Part::Text(f)
                | Part::Attr(f)
                | Part::Url(f)
                | Part::SrcsetUrl(f)
                | Part::Srcset(f) => Some((f, line(html[..*at].matches('\n').count() + 1))),
                Part::Lit(_)
                | Part::Head
                | Part::BasePath
                | Part::PageLang
                | Part::PageDir
                | Part::LangField => None,
            });
        if let Some((f, l)) = field {
            return Err(format!(
                "{rel}:{l}: {{{f}}} takes a value, and a page given as hermet::html!(\"{rel}\") has none: the file is the whole page. Write a type with that field and a load that returns it (pub struct View {{ pub {f}: … }} and hermet::template!(View, \"{rel}\");), and give the load to Page::at"
            )
            .into());
        }
        if let Some((name, l)) = found.first() {
            return Err(format!(
                "{rel}:{l}: data-island=\"{name}\" is a Server Island's placeholder, and a page given as hermet::html!(\"{rel}\") has no declaration to wire it in. Write a type and a load that returns it, wire the Island in the type's declaration (hermet::template!(View, \"{rel}\", islands {{ \"{name}\": path::to::render }});), and give the load to Page::at"
            )
            .into());
        }
    }
    // A placeholder inside another (2026-11-27): the outer one's content is replaced when its Island arrives, so the inner
    // one would be lost whichever arrives first
    let nesting = placeholder_nesting(&parts);
    let nested = nesting.nested.as_ref().map(|(outer, inner, l)| Problem {
        msg: format!("{rel}:{}: data-island=\"{inner}\" is inside data-island=\"{outer}\": a placeholder's content is replaced when its Island arrives, so a placeholder inside another would be lost. Put them side by side", line(*l)),
        at: wired.as_ref().map(|(_, block)| *block),
    });
    let problem = block_problem
        .or(nested)
        .or_else(|| island_problem(rel, &found, wired.as_ref()));
    let names: Vec<&str> = found.iter().map(|(n, _)| *n).collect();
    let document = is_document(&html);
    let islands_impl = islands_impl(
        ty,
        &names,
        !document,
        template_language(&parts),
        if problem.is_none() {
            wired.as_ref().map(|(entries, _)| entries.as_slice())
        } else {
            None
        },
    );
    // The page's own HTML (PageMarkup) goes only in a layout document, outside its placeholders (2026-11-27): each field
    // interpolated inside a placeholder must be something else, and so must every field of a fragment (a fragment can be
    // embedded anywhere, a placeholder included). A no-op call per field, checked by its type (hermet::PlaceholderContent)
    let checked: Vec<String> = if document {
        nesting.fields_in_placeholders.clone()
    } else {
        let mut all: Vec<String> = Vec::new();
        for part in &parts {
            if let Part::Text(f) = part {
                if !all.contains(f) {
                    all.push(f.clone());
                }
            }
        }
        all
    };
    let checks: String = checked
        .iter()
        .map(|f| format!("::hermet::placeholder_content(&self.{f});"))
        .collect();

    let mut body = checks;
    let mut size_hint: usize = 0;
    for part in parts {
        match &part {
            Part::Lit(s) => size_hint = size_hint.saturating_add(s.len()),
            Part::Text(_)
            | Part::Attr(_)
            | Part::Url(_)
            | Part::SrcsetUrl(_)
            | Part::Srcset(_)
            | Part::Head
            | Part::BasePath
            | Part::PageLang
            | Part::PageDir
            | Part::LangField => {
                size_hint = size_hint.saturating_add(32);
            }
        }
        body.push_str(&match part {
            Part::Lit(s) => format!("out.push_str({s:?});"),
            Part::Text(f) => format!("::hermet::TextValue::write_text(&self.{f}, out);"),
            Part::Attr(f) => format!("::hermet::AttrValue::write_attr(&self.{f}, out);"),
            Part::Url(f) => format!("::hermet::Url::write_attr_url(&self.{f}, out);"),
            Part::SrcsetUrl(f) => format!("::hermet::SrcsetUrl::write_srcset_url(&self.{f}, out);"),
            Part::Srcset(f) => format!("{{ use ::hermet::SrcsetField as _; ::hermet::SrcsetValue::write_srcset(self.{f}.__hermet_srcset(), out); }}"),
            Part::Head => "out.push_str(::hermet::head());".to_string(),
            Part::BasePath => "out.push_str(::hermet::__base_path());".to_string(),
            // The language of the page being rendered: what the Shared Renderer set for it (a site with languages)
            Part::PageLang => {
                "::hermet::AttrValue::write_attr(&::hermet::locale::__page_lang(), out);"
                    .to_string()
            }
            Part::PageDir => {
                "::hermet::AttrValue::write_attr(&::hermet::locale::__page_dir(), out);".to_string()
            }
            Part::LangField => "::hermet::locale::__lang_field(out);".to_string(),
        });
    }
    // A whole document (<head>…</head> then <body>) is also a DocumentTemplate: the view a page may return as it is. A
    // fragment is not, so a page that forgot the site's layout stops at compile time (hermet-syntax::is_document)
    let document = if document {
        format!(" impl ::hermet::DocumentTemplate for {ty} {{}}")
    } else {
        String::new()
    };
    // include_str! is there so cargo rebuilds when the HTML changes
    Ok((format!(
        "impl ::hermet::Template for {ty} {{ fn __hermet_render(&self, out: &mut ::std::string::String) {{ const _: &str = include_str!({path:?}); {body} }} fn __hermet_size_hint(&self) -> usize {{ {size_hint} }} }}{document}",
        path = path.to_string_lossy()
    ), problem, islands_impl))
}

/// Checks the template's placeholders against its islands { … } block (prototype, 2026-11-26). A placeholder written twice is
/// always a mistake (an Island fills one placeholder; the Shared Renderer would return 500), with or without the block.
fn island_problem(
    rel: &str,
    found: &[(&str, usize)],
    wired: Option<&(Vec<Wired>, Span)>,
) -> Option<Problem> {
    for (i, (name, l)) in found.iter().enumerate() {
        if let Some((_, first)) = found[..i].iter().find(|(n, _)| n == name) {
            let msg = format!("{rel}:{l}: data-island=\"{name}\" is already at line {first}: one placeholder per name (an Island fills one placeholder)");
            return Some(Problem {
                msg,
                at: wired.map(|(_, block)| *block),
            });
        }
    }
    // A placeholder belongs to a page's or a layout's template, which wires it (2026-11-27: PageBody::island is gone, so
    // a template with placeholders and no block would leave them without an Island)
    let Some((entries, block)) = wired else {
        let (name, l) = found.first()?;
        let all: Vec<String> = found
            .iter()
            .map(|(n, _)| format!("\"{n}\": path::to::render"))
            .collect();
        let msg = format!("{rel}:{l}: data-island=\"{name}\" has no Island: a template with Server Island placeholders wires them in its declaration, islands {{ {} }}", all.join(", "));
        return Some(Problem { msg, at: None });
    };
    let names: Vec<&str> = found.iter().map(|(n, _)| *n).collect();
    for (i, w) in entries.iter().enumerate() {
        if entries[..i].iter().any(|e| e.name == w.name) {
            return Some(Problem {
                msg: format!(
                    "\"{}\" is wired twice in islands {{ … }}: one Island per placeholder",
                    w.name
                ),
                at: Some(w.at),
            });
        }
        if !names.contains(&w.name.as_str()) {
            let has = if names.is_empty() {
                "none".to_string()
            } else {
                names.join(", ")
            };
            let msg = format!("{rel} has no data-island=\"{}\" outside <template> (a misspelling, or a placeholder that was removed); its placeholders: {has}", w.name);
            return Some(Problem {
                msg,
                at: Some(w.at),
            });
        }
    }
    let (name, l) = found
        .iter()
        .find(|(n, _)| !entries.iter().any(|e| e.name == *n))?;
    Some(Problem { msg: format!("{rel}:{l}: data-island=\"{name}\" has no Island: add \"{name}\": path::to::render to islands {{ … }}"), at: Some(*block) })
}

/// `impl Islands for View`: its placeholders, and, with an islands { … } block, the `wire` function that registers them (on
/// every target since 2026-11-30: the manifest the render program builds natively is then the one the Worker builds). Built as tokens: each render function goes in as the second argument of its
/// `islands.add(…)` exactly as the site wrote it, with its spans (a function of the wrong type is reported at its entry), and
/// nothing else in the generated code is touched.
fn islands_impl(
    ty: &str,
    found: &[&str],
    fragment: bool,
    language: u8,
    wired: Option<&[Wired]>,
) -> TokenStream {
    let names: String = found.iter().map(|n| format!("{n:?},")).collect();
    let mut items: TokenStream =
        format!("const PLACEHOLDER_NAMES: &'static [&'static str] = &[{names}];")
            .parse()
            .unwrap();
    // What the template writes of its page's language (hermet_syntax::template_language): on <html>, and
    // {hermet:lang-field} anywhere, which `App::page` compares with the site's languages. Left to its default, 0, for a
    // template that writes none
    if language != 0 {
        items.extend(
            format!("const PAGE_LANGUAGE: u8 = {language};")
                .parse::<TokenStream>()
                .unwrap(),
        );
    }
    if let Some(entries) = wired {
        let mut adds = TokenStream::new();
        for w in entries {
            let mut args: Vec<TokenTree> = vec![
                TokenTree::Literal(Literal::string(&w.name)),
                TokenTree::Punct(Punct::new(',', Spacing::Alone)),
            ];
            if let Some(names) = &w.query {
                // &["sort", "page"],
                let list: TokenStream = names
                    .iter()
                    .flat_map(|n| {
                        [
                            TokenTree::Literal(Literal::string(n)),
                            TokenTree::Punct(Punct::new(',', Spacing::Alone)),
                        ]
                    })
                    .collect();
                args.push(TokenTree::Punct(Punct::new('&', Spacing::Alone)));
                args.push(TokenTree::Group(Group::new(Delimiter::Bracket, list)));
                args.push(TokenTree::Punct(Punct::new(',', Spacing::Alone)));
            }
            args.extend(w.render.clone());
            adds.extend([
                TokenTree::Ident(Ident::new("islands", Span::call_site())),
                TokenTree::Punct(Punct::new('.', Spacing::Alone)),
                // At the entry: an error about what the render function returns (EmbeddableTemplate) points there
                // (a render function that takes another type than its entry's is reported there too: `context::ServerIsland`
                // without `with query(…)`, `context::ServerIslandWithQuery` with it)
                TokenTree::Ident(Ident::new(
                    if w.query.is_some() {
                        "add_with_query"
                    } else {
                        "add"
                    },
                    w.at,
                )),
                TokenTree::Group(Group::new(
                    Delimiter::Parenthesis,
                    args.into_iter().collect(),
                )),
                TokenTree::Punct(Punct::new(';', Spacing::Alone)),
            ]);
        }
        let head: TokenStream =
            "fn wire<K: ::hermet::IslandWiring>(islands: &mut ::hermet::IslandRegistry<K>)"
                .parse()
                .unwrap();
        items.extend(head);
        items.extend([TokenTree::Group(Group::new(Delimiter::Brace, adds))]);
    }
    let mut out: TokenStream = format!("impl ::hermet::Islands for {ty}").parse().unwrap();
    out.extend([TokenTree::Group(Group::new(Delimiter::Brace, items))]);
    // A fragment without placeholders may be embedded (Markup::of, Markup::each) and returned by an Island (2026-11-26, 27).
    // A whole document is a page, never embedded
    if found.is_empty() && fragment {
        out.extend(
            format!("impl ::hermet::EmbeddableTemplate for {ty} {{}}")
                .parse::<TokenStream>()
                .unwrap(),
        );
    }
    out
}

/// `hermet::asset_url!("img/logo.png")`: the URL of a file in the site's `assets/` folder, as a `Url`.
///
/// The file is served from the same site under a name with the hash of its contents, so a browser can keep it for a
/// year. A missing file, a kind that cannot be served (only images and fonts can) or a name that is not allowed is a
/// compile error.
///
/// **Writing this macro is what publishes the file**: without authentication, to anyone who has the URL. A file of
/// `assets/` that neither this macro nor a `url(…)` in the site's CSS names is not published. The rule follows what is
/// compiled, not what runs: the file named in a function that is never called can be published too.
///
/// On a site that still has a `static/` folder, that folder is used and `assets/` is not, so this macro does not compile.
#[proc_macro]
pub fn asset_url(input: TokenStream) -> TokenStream {
    expand_file_url(input, "asset_url!", "assets")
}

/// **Deprecated: use [`asset_url!`]**, with the files in `assets/`. This macro and the `static/` folder are removed in
/// Hermet 1.0.0.
///
/// `hermet::static_url!("img/logo.png")`: returns the served path (with hash) of a public file in `static/` as a `Url` (plan 11.2).
/// A missing file, a kind that cannot be placed there (`static_kind`), or a name that is not allowed is a compile error.
/// The hash in the name is computed by the same function (`static_url`) as the build (hermet-build), from the same contents, so they always match.
///
/// The compiler does not warn at each use (no `#[deprecated]`): the `hermet` commands say it once for the site, when it
/// has a `static/` folder, which also covers a site that uses the folder from CSS alone.
#[proc_macro]
pub fn static_url(input: TokenStream) -> TokenStream {
    expand_file_url(input, "static_url!", "static")
}

fn expand_file_url(input: TokenStream, name: &str, folder: &str) -> TokenStream {
    let code =
        file_url(input, name, folder).unwrap_or_else(|msg| format!("compile_error!({msg:?})"));
    code.parse()
        .expect("cannot parse the code generated by a file URL macro")
}

/// The code of `asset_url!` (`folder` is `assets`) and `static_url!` (`static`). `name` is the macro, for messages.
fn file_url(input: TokenStream, name: &str, folder: &str) -> Result<String, String> {
    let usage =
        || format!("usage: hermet::{name}(\"img/logo.png\") (a path relative to {folder}/)");
    let mut tokens: Vec<TokenTree> = input.into_iter().collect();
    // A `$path:literal` that another macro passes on arrives in a group without delimiters
    while let [TokenTree::Group(group)] = tokens.as_slice() {
        if group.delimiter() != Delimiter::None {
            break;
        }
        tokens = group.stream().into_iter().collect();
    }
    let rel = match tokens.as_slice() {
        [TokenTree::Literal(lit)] => {
            let s = lit.to_string();
            if !(s.starts_with('"') && s.ends_with('"') && s.len() >= 2) || s.contains('\\') {
                return Err(usage());
            }
            s[1..s.len() - 1].to_string()
        }
        _ => return Err(usage()),
    };
    if !hermet_syntax::static_rel_ok(&rel) {
        return Err(format!("{rel}: write a path relative to {folder}/ (only alphanumerics, -, _, and .; no segment starting with .)"));
    }
    if hermet_syntax::static_kind(&rel).is_none() {
        return Err(format!(
            "{rel}: only images and fonts can be served from {folder}/"
        ));
    }
    let root = std::env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?;
    let root = std::path::Path::new(&root);
    let has_static = std::fs::symlink_metadata(root.join("static")).is_ok();
    let assets = folder == "assets";
    if assets && has_static {
        return Err(format!("{rel}: this site has a static/ folder, so Hermet serves that folder and does not use assets/. To move the site to assets/, move the files of static/ there, delete static/, and write asset_url! in place of static_url!. static/ is deprecated and is removed in Hermet 1.0.0"));
    }
    if !assets && !has_static {
        return Err(format!("{rel}: this site has no static/ folder. For a file in assets/, write hermet::asset_url!({rel:?})"));
    }
    let path = root.join(folder).join(&rel);
    let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let url = hermet_syntax::static_url(&rel, &bytes);
    // What the build publishes: the names in the Wasm of the Worker, and, for code compiled for the build machine, the
    // names the render program of static generation came across (hermet_syntax::ASSETS_SECTION, PRERENDER_ASSETS_ENV)
    let reference = if assets {
        let line = format!("rust {rel}\t{url}\n");
        format!(
            "#[cfg(target_arch = \"wasm32\")] const _: () = {{ #[used] #[unsafe(link_section = {:?})] static NAMED: [u8; {}] = *b{line:?}; }}; #[cfg(not(target_arch = \"wasm32\"))] ::hermet::__asset_named({:?}, {rel:?}, {url:?});",
            hermet_syntax::ASSETS_SECTION,
            line.len(),
            root.display().to_string(),
        )
    } else {
        String::new()
    };
    // include_bytes! is there so cargo rebuilds when the file changes (an unused constant, so it does not end up in the output)
    Ok(format!(
        "{{ const _: &[u8] = include_bytes!({:?}); {reference} ::hermet::Url::local({url:?}).expect({name:?}) }}",
        path.display().to_string()
    ))
}

/// Whether `rel` is a canonical path relative to `src/`: no empty segments, `.`, `..`, `\`, or leading `/`.
fn valid_rel(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.contains('\\')
        && rel
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

/// Whether the template's file name ends in `.html` (lowercase, as the build collects them) with a name before it.
/// The name of the `load` that `hermet::html!` writes beside the type. No file gives it to the type: see `alone_type`.
const ALONE_LOAD: &str = "__hermet_html_load";

/// The name of the type that `hermet::html!` writes for the file `rel`. It is named after the file, so a compiler message
/// about it names the page ("`pages_about_html` is not a whole HTML document"). It is an item of the macro's block: two
/// calls, or a hermet::template! of the same file, do not meet.
///
/// The name ends with `_html`, as the file's name ends with `.html`, or is `html` when the argument is not such a path
/// (the macro reports that). So it is never `ALONE_LOAD`, and the type's constructor and the function, which are in one
/// block, do not have one name: a file named `__hermet.html` gives the type `__hermet_html`.
fn alone_type(rel: Option<&str>) -> String {
    let ty: String = match rel {
        Some(rel) if html_rel(rel) => rel
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect(),
        _ => "html".to_string(),
    };
    if ty.starts_with(|c: char| c.is_ascii_digit()) {
        format!("_{ty}")
    } else {
        ty
    }
}

fn html_rel(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.len() > ".html".len() && name.ends_with(".html")
}

#[cfg(test)]
mod tests {
    use super::{alone_type, html_rel, valid_rel, ALONE_LOAD};

    /// The type `hermet::html!` writes is named after the file, and never as the `load` written beside it: not for a
    /// file whose name gives the load's first letters, and not for an argument that is not an HTML file
    #[test]
    fn the_type_of_an_html_file_alone_is_not_named_as_its_load() {
        assert_eq!(alone_type(Some("pages/about.html")), "pages_about_html");
        assert_eq!(alone_type(Some("__hermet.html")), "__hermet_html");
        assert_eq!(alone_type(Some("404.html")), "_404_html");
        for rel in [
            "__hermet.html",
            "__hermet_html_load.html",
            "__hermet/html/load.html",
            "pages/__hermet.html",
        ] {
            assert!(alone_type(Some(rel)).ends_with("_html"), "{rel}");
        }
        // Not an HTML file (the macro says so): the type is `html`, whatever the argument is
        for rel in [
            "__hermet_html_load",
            "__hermet_html.load",
            "__hermet/html_load",
            "pages/frame.rs",
            "",
        ] {
            assert_eq!(alone_type(Some(rel)), "html", "{rel}");
        }
        assert_eq!(alone_type(None), "html");
        assert!(!ALONE_LOAD.ends_with("_html") && ALONE_LOAD != "html");
    }

    #[test]
    fn template_paths_have_one_spelling() {
        for ok in ["pages/product.html", "components/Layout.html", "a.html"] {
            assert!(valid_rel(ok), "{ok}");
        }
        for bad in [
            "",
            "./pages/A.html",
            "/pages/A.html",
            "pages//A.html",
            "pages/./A.html",
            "pages/../pages/A.html",
            "pages\\A.html",
            "pages/",
        ] {
            assert!(!valid_rel(bad), "{bad}");
        }
    }

    /// Only .html files are templates: the build collects nothing else, so another name would lose its <script> and CSS
    #[test]
    fn a_template_is_a_html_file() {
        for ok in [
            "pages/product.html",
            "components/cart.html",
            "components/shop/Cart.html",
        ] {
            assert!(html_rel(ok), "{ok}");
        }
        for bad in [
            "components/cart.htm",
            "components/cart.HTML",
            "pages/product.tpl",
            "components/cart.html.bak",
            "components/.html",
            "components/cart",
        ] {
            assert!(!html_rel(bad), "{bad}");
        }
    }
}
