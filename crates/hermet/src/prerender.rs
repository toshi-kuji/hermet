//! The rules of static generation (`Page::prerender`, `Page::prerender_each`; plan 5.8, 6.1) that are tested natively.
//!
//! In production, Static Assets serves generated pages before the Gate. Neither the Gate nor the Shared Renderer runs, so
//! nothing that runs per request (Server Islands, `only_for` checks, `redirect_with`, per-member-type Shared Renderers) can be attached.

/// The document's closing tags. The Shared Renderer cuts everything after the last `</body>` of the rendered page, and the Gate streams this after the Island fragments (D1).
/// Native rendering ([`write_prerendered`]) produces the same shape.
pub(crate) const TAIL: &str = "</body></html>\n";

/// `Cache-Control` of a generated page: a browser may keep the page, and asks whether it has changed before it uses its
/// copy for a new visit (Static Assets answers 304 when it has not), so a deploy is seen at the next visit.
///
/// A page the Gate answers is `private, no-store`: Server Island HTML for one visitor can follow the shared HTML in the
/// same response. A generated page has no Server Island, `only_for` or `redirect_with` ([`prerender_refusal`]): its HTML
/// is the same for everyone and changes only at a deploy. With `no-store` on it, a browser downloaded the page again at
/// every visit, and Firefox and Safari also did for Back and Forward (2026-12-03, Issue #58). The value is the one Static
/// Assets gives a file without a rule.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const GENERATED_CACHE_CONTROL: &str = "public, max-age=0, must-revalidate";

/// Why `.prerender()` is refused for a path with a `{param}`: such a path is many pages, and nothing says which exist.
pub(crate) fn prerender_needs_list(pattern: &str) -> String {
    format!(
        "page {pattern} cannot be generated with .prerender(): its path has a {{param}}, so it is many pages. Write .prerender_each(paths), where paths is a function that returns the URLs to generate (fn() -> Vec<String>). .prerender() is for a path without a {{param}}"
    )
}

/// Why a page rendered on request cannot have a `load` marked `#[hermet::build_time]`.
pub(crate) fn build_time_on_request(pattern: &str) -> String {
    format!(
        "page {pattern} is rendered on request, and its load is marked #[hermet::build_time]: that load runs only at build time, and the Worker has no body for it. Generate the page at build time (.prerender(), or .prerender_each(paths) for a path with a {{param}}) in place of .cache(…) or .until_deploy(), or remove #[hermet::build_time] from the load and what it calls that exists only at build time (such as hermet::built_html)"
    )
}

/// Why `Page::prerender` or `Page::prerender_each` is refused. `None` means the page can be generated.
pub fn prerender_refusal(
    pattern: &str,
    islands: usize,
    only_for: bool,
    access: bool,
    per_member: bool,
    redirect: bool,
) -> Option<String> {
    let mut why = Vec::new();
    if islands > 0 {
        why.push(format!("it has {islands} Server Island(s)"));
    }
    if only_for || per_member {
        why.push("it has only_for (access is restricted)".to_string());
    }
    if access {
        why.push("it has cloudflare_access (access is restricted)".to_string());
    }
    if redirect {
        why.push("it has redirect_with".to_string());
    }
    if why.is_empty() {
        return None;
    }
    Some(format!(
        "page {pattern} cannot be prerendered: {}. In production, generated pages are served by Static Assets and neither the Gate nor the Shared Renderer runs, so nothing that runs per request can be attached",
        why.join(", ")
    ))
}

/// Renders a static generation page natively at build time (a program on the local machine, not Wasm) and writes it to `out`
/// (plan 5.8; `render/src/main.rs` of examples/guide calls it for every page).
/// - The HTML goes to the file derived from `path` (`<path>/index.html` if it ends with `/`, otherwise `<path>.html`)
/// - A rule for this URL is added to `out/_headers`. The headers are the ones the Gate adds to pages, except
///   `Cache-Control`: `public, max-age=0, must-revalidate`, since a generated page is the same for everyone
///
/// `out` is a temporary directory passed by static generation (`hermet build` / `hermet deploy`). It then runs the site build,
/// checks the finished HTML, and copies it into the public directory. `generated` is this package's `hermet::generated!()`.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_prerendered(
    out: &std::path::Path,
    generated: &crate::Generated,
    path: &str,
    page: &impl crate::Template,
) -> Result<(), String> {
    // Before the page is rendered: {hermet:head} in its template reads this
    crate::set_head(generated.head);
    crate::set_base_path(generated.base_path);
    // {hermet:head} is set once: a page written with another Generated would carry the first one's <head> under its own policy
    if crate::head() != generated.head {
        return Err(format!("{path}: this page is written with another Generated than the first page. Call hermet::built_modules once, before the first page, and write every page with what it returns"));
    }
    let canonical = public_address(generated).map(|origin| format!("{origin}{path}"));
    // A render program writes in no language: {hermet:lang-field} in the page, or in a part rendered before it (recorded
    // outside any work, and taken here), stops static generation
    #[cfg(feature = "locales")]
    let html = {
        let (html, refused) = crate::locale::watched(|| page.to_html());
        // Taken whatever the page wrote, so that it is not left for the next page
        let rendered_before = crate::locale::take_recorded();
        if refused || rendered_before {
            return Err(format!(
                "{path}: {} (in this page, or in a part rendered before it was written)",
                crate::locale::FIELD_WITHOUT_LANGUAGE
            ));
        }
        html
    };
    #[cfg(not(feature = "locales"))]
    let html = page.to_html();
    write_html(out, generated, &[], path, &html, canonical.as_deref())
}

/// HTML the render program made at build time (Markdown it converted, for example), checked against the allowlist of
/// trusted HTML and made into a [`crate::TrustedHtml`]: a template's `{field}` then takes it as element content, without escaping.
/// It is the check `Shared::first_html` and `Shared::kv_html` run on HTML read from D1 and KV, with the same list.
///
/// Only a render program has it. The Worker's Wasm does not: there, the one source of `TrustedHtml` stays `Shared`, and a
/// string a Worker received cannot become one.
///
/// The error says what did not pass. The HTML is not changed: what a converter writes outside the list (an `id` without
/// the `c-` prefix, a relative URL) is the render program's to rewrite before the call.
#[cfg(not(target_arch = "wasm32"))]
pub fn built_html(html: impl Into<String>) -> Result<crate::TrustedHtml, String> {
    crate::TrustedHtml::checked(html.into())
        .map_err(|why| format!("built_html: the HTML does not pass the trusted HTML check: {why}"))
}

/// `generated` with modules the render program made added to it (name, body): data that exists only once the pages
/// are read, such as a search index made from their text. Each is written with the pages as `/assets/<name>.<hash>.js`,
/// joins the import map with its `integrity`, and is allowed in the policy by its hash, as a file in `src/modules/` is.
/// A Client Island loads it where it is used, with `const { … } = await import("name")`.
///
/// Call it once, before the first page is written, and write every page with what it returns
/// ([`write_prerendered`]): the pages of a site share one `<head>` and one policy.
///
/// A module is checked as a file in `src/modules/` is: its name (lowercase letters, digits, `-` and `_`) must not be
/// the name of another module or of a Client Island's JS, and it cannot have a static `import`.
#[cfg(not(target_arch = "wasm32"))]
pub fn built_modules(
    generated: &crate::Generated,
    modules: &[(&str, &str)],
) -> Result<&'static crate::Generated, String> {
    let base = generated.base_path;
    let mut files: Vec<(&'static str, &'static str)> = generated.files.to_vec();
    let mut added: Vec<(String, String, String)> = Vec::new();
    for (name, body) in modules {
        if !hermet_syntax::asset_name_ok(name) {
            return Err(format!("module {name:?}: a module's name is lowercase letters, digits, - and _ (64 at most)"));
        }
        // The names in the import map, and the files served as /assets/<name>.<hash>.js (Client Island JS among them)
        let taken = generated
            .head
            .contains(&format!("{name:?}:\"{base}/assets/"))
            || files.iter().any(|(path, _)| {
                path.strip_prefix("/assets/")
                    .and_then(|f| f.split('.').next())
                    == Some(name)
            });
        if taken || added.iter().any(|(n, _, _)| n == name) {
            return Err(format!("module {name:?}: the site already has a module or a Client Island of this name (both would be served as /assets/{name}.<hash>.js). Rename one"));
        }
        if let Some(found) = hermet_syntax::js::static_imports(body).first() {
            return Err(format!("module {name:?}, line {}: {} is a static import, and a module cannot have one: Safari stops the imported file under Hermet's Content-Security-Policy (scripts are allowed by hash only). Load it where it is used, with await import(\"<its name>\")", found.line, found.form));
        }
        let body = hermet_syntax::js::with_site_url(body, base)
            .map_err(|why| format!("module {name:?}, {why}"))?;
        let (path, integrity) = hermet_syntax::module_asset(name, &body);
        added.push((name.to_string(), format!("{base}{path}"), integrity));
        files.push((path.leak(), body.into_owned().leak()));
    }
    let list: Vec<hermet_syntax::BuiltModule> = added
        .iter()
        .map(|(name, path, integrity)| hermet_syntax::BuiltModule {
            name,
            path,
            integrity,
        })
        .collect();
    let (head, csp) = hermet_syntax::add_modules(generated.head, generated.csp, &list)?;
    if csp.len() > hermet_syntax::CSP_LIMIT {
        return Err(format!(
            "the CSP header is {} bytes with these modules, over the limit of {} bytes",
            csp.len(),
            hermet_syntax::CSP_LIMIT
        ));
    }
    let lazy_head = generated.lazy_head.map(|mut lazy| {
        if !modules.is_empty() {
            lazy.prunable_import_map_tag = None;
        }
        lazy
    });
    // A render program runs once and ends: the values live as long as it does
    Ok(Box::leak(Box::new(crate::Generated {
        head: head.leak(),
        csp: csp.leak(),
        form_redirects: generated.form_redirects,
        fixed_files: generated.fixed_files,
        public_origin: generated.public_origin,
        base_path: generated.base_path,
        page_scripts: generated.page_scripts,
        files: files.leak(),
        html_key: generated.html_key,
        websocket_classes: generated.websocket_classes,
        page_styles: generated.page_styles,
        lazy_head,
    })))
}

/// `generated` for the pages of one folder of Markdown that has CSS of its own (the standard page, or a `style.css`),
/// a `<script>` in its `layout.html`, or both: the CSS and the JS are in their `<head>`, and their policy allows them.
/// The pages of the folder are rendered and written with it, under [`crate::with_head`]; every other page keeps the
/// site's head and policy.
///
/// - The CSS reaches the pages as the site's own CSS does (`hermet_syntax::add_folder_css`): a `<style>` allowed by
///   its hash, or, on a site whose CSS is a file (`css = "external"`), a file of its own written with the pages.
/// - The JS reaches them as a Client Island's does (`hermet_syntax::add_folder_script`; Issue #350): a file written
///   with the pages, named by its contents (`/assets/hermet/markdown.<hash>.js`), allowed by its hash. With `load`,
///   the file is in the import map by its integrity, and a loader with this file alone
///   (`hermet_syntax::client::loader`) loads it.
///
/// The second value is the folder's script when it is for elements (`for` without `load`): the pages of the folder
/// that do not have the element lose its `<script>`, as for a Client Island of the site. It is given to [`write_html`]
/// with each page of the folder, and is not among the `page_scripts` of the returned value, which are the site's: two
/// folders with the same JS share the file, and one of them can load it for an element while the other loads it always.
#[cfg(all(feature = "markdown", not(target_arch = "wasm32")))]
pub(crate) fn with_folder(
    generated: &'static crate::Generated,
    css: Option<&str>,
    script: Option<&crate::markdown::FolderScript>,
) -> Result<
    (
        &'static crate::Generated,
        Option<crate::ElementScript<'static>>,
    ),
    String,
> {
    use hermet_syntax::client::{loader, Later};
    let base = generated.base_path;
    let mut files = generated.files.to_vec();
    // The site's head as the templates write it (crate::head), not generated.head: the two are one in a render program
    let (mut head, mut csp) = (crate::head().to_string(), generated.csp.to_string());
    if let Some(css) = css {
        let (with_css, policy, file) = hermet_syntax::add_folder_css(&head, &csp, css, base)
            .map_err(|why| format!("the CSS: {why}"))?;
        (head, csp) = (with_css, policy);
        if let Some(path) = file {
            files.push((path.leak(), css.to_string().leak()));
        }
    }
    let mut own = None;
    let mut folder_has_lazy = false;
    if let Some(script) = script {
        let body = hermet_syntax::js::with_site_url(&script.body, base)
            .map_err(|why| format!("the JS, {why}"))?;
        let (path, integrity) = hermet_syntax::folder_script_asset(&body);
        let later = script.loading.when.clone().map(|when| {
            let later = Later {
                elements: script.loading.elements.clone(),
                when,
                path: path.clone(),
                integrity: integrity.clone(),
                body: String::new(),
            };
            loader(&[later], base)
        });
        files.push((path.clone().leak(), body.into_owned().leak()));
        // As the pages name it
        let (path, integrity): (&'static str, &'static str) =
            (format!("{base}{path}").leak(), integrity.leak());
        folder_has_lazy = later.is_some();
        (head, csp) =
            hermet_syntax::add_folder_script(&head, &csp, path, integrity, later.as_deref())
                .map_err(|why| format!("the JS: {why}"))?;
        // for="x-…" without load: on the pages of the folder that have the element
        if later.is_none() && !script.loading.elements.is_empty() {
            let elements: Vec<&'static str> = script
                .loading
                .elements
                .iter()
                .map(|name| &*name.clone().leak())
                .collect();
            own = Some(crate::ElementScript {
                elements: elements.leak(),
                src: path,
                integrity,
            });
        }
    }
    if csp.len() > hermet_syntax::CSP_LIMIT {
        return Err(format!(
            "the CSP header is {} bytes with them, over the limit of {} bytes",
            csp.len(),
            hermet_syntax::CSP_LIMIT
        ));
    }
    let lazy_head = generated.lazy_head.map(|mut lazy| {
        if folder_has_lazy {
            lazy.prunable_import_map_tag = None;
        }
        lazy
    });
    // A render program runs once and ends: the values live as long as it does
    let generated: &'static crate::Generated = Box::leak(Box::new(crate::Generated {
        head: head.leak(),
        csp: csp.leak(),
        form_redirects: generated.form_redirects,
        fixed_files: generated.fixed_files,
        public_origin: generated.public_origin,
        base_path: generated.base_path,
        page_scripts: generated.page_scripts,
        files: files.leak(),
        html_key: generated.html_key,
        websocket_classes: generated.websocket_classes,
        page_styles: generated.page_styles,
        lazy_head,
    }));
    Ok((generated, own))
}

// Number of times `write_file` checked or wrote a static asset on disk on the current thread (for tests).
#[cfg(all(test, not(target_arch = "wasm32")))]
thread_local! {
    static ASSET_DISK_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Writes one file of `generated` ([`crate::Generated::files`]) to `out`, once: a file that is there with the same body is left.
#[cfg(not(target_arch = "wasm32"))]
fn write_file(out: &std::path::Path, path: &str, body: &str) -> Result<(), String> {
    #[cfg(test)]
    ASSET_DISK_CHECKS.with(|n| n.set(n.get() + 1));
    let file = out.join(path.trim_start_matches('/'));
    match std::fs::read(&file) {
        Ok(there) if there == body.as_bytes() => return Ok(()),
        Ok(_) => {
            return Err(format!(
                "{path} is already in the output folder with another body"
            ))
        }
        Err(_) => {}
    }
    let io = |e: std::io::Error| format!("cannot write {}: {e}", file.display());
    std::fs::create_dir_all(file.parent().unwrap_or(out)).map_err(io)?;
    std::fs::write(&file, body).map_err(io)
}

/// Session writer for static generation (`App::write_prerendered`): keeps buffered append handles for `out/_headers`
/// and `PAGE_SCRIPTS_ENV`, and remembers which static assets in `generated.files` have already been verified on disk
/// so a multi-page build scales linearly in page count.
///
/// Because each verified asset path is cached for the lifetime of the session, it is not re-read from disk on later
/// pages; this assumes page files written during the session do not overwrite asset paths (which only arises for a
/// hand-built `Generated` whose page file equals an asset path).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct PrerenderWriter<'a> {
    out: &'a std::path::Path,
    scripts_list: Option<std::path::PathBuf>,
    styles_list: Option<std::path::PathBuf>,
    styles_written: bool,
    headers: Option<std::io::BufWriter<std::fs::File>>,
    scripts: Option<std::io::BufWriter<std::fs::File>>,
    written_files: std::collections::HashMap<&'static str, &'static str>,
}

#[cfg(not(target_arch = "wasm32"))]
impl<'a> PrerenderWriter<'a> {
    /// Starts a session writing into `out`, reading `PAGE_SCRIPTS_ENV` once.
    /// Neither `out/_headers` nor `scripts_list` is created until the first page is written.
    pub(crate) fn new(out: &'a std::path::Path) -> Self {
        let list = std::env::var_os(hermet_syntax::PAGE_SCRIPTS_ENV)
            .filter(|file| !file.is_empty())
            .map(std::path::PathBuf::from);
        let mut writer = Self::with_scripts_list(out, list);
        writer.styles_list = std::env::var_os(hermet_syntax::PAGE_STYLES_ENV)
            .filter(|file| !file.is_empty())
            .map(std::path::PathBuf::from);
        writer
    }

    fn with_scripts_list(
        out: &'a std::path::Path,
        scripts_list: Option<std::path::PathBuf>,
    ) -> Self {
        Self {
            out,
            scripts_list,
            styles_list: None,
            styles_written: false,
            headers: None,
            scripts: None,
            written_files: std::collections::HashMap::new(),
        }
    }

    fn write_files(&mut self, generated: &crate::Generated) -> Result<(), String> {
        for &(path, body) in generated.files {
            let key = path.trim_start_matches('/');
            if let Some(&existing) = self.written_files.get(key) {
                if existing == body {
                    continue;
                }
                return Err(format!(
                    "{path} is already in the output folder with another body"
                ));
            }
            write_file(self.out, path, body)?;
            self.written_files.insert(key, body);
        }
        Ok(())
    }

    /// Writes one already-rendered HTML page, its static assets, its `page-scripts` entries, and its `_headers` rule.
    pub(crate) fn write_html(
        &mut self,
        generated: &crate::Generated,
        own: &[crate::ElementScript],
        path: &str,
        html: &str,
        canonical: Option<&str>,
    ) -> Result<(), String> {
        self.write_html_in_languages(generated, own, path, html, canonical, &[])
    }

    /// [`Self::write_html`], with the languages the page is in: the `hreflang` and the absolute URL of each, written into
    /// its `<head>` ([`hermet_syntax::insert_alternates`]). Empty: none is written.
    pub(crate) fn write_html_in_languages(
        &mut self,
        generated: &crate::Generated,
        own: &[crate::ElementScript],
        path: &str,
        html: &str,
        canonical: Option<&str>,
        alternates: &[(&str, &str)],
    ) -> Result<(), String> {
        use hermet_syntax::prerender::{format_rule, output_file};
        use std::io::Write;
        let named = output_file(path).map_err(|why| format!("generated URL {why}"))?;
        let file = self.out.join(&named);
        if file.exists() {
            return Err(format!("generated URL {path:?} is duplicated (URLs that differ only by a trailing / can map to the same file)"));
        }
        // Same shape as rendering in the Worker: run the Shared Renderer checks (no Server Island placeholders, placement of {hermet:head}),
        // cut everything after the last </body>, prune unused ElementScript tags (unless static generation will do so after assemble),
        // insert the canonical URL, and append the closing tags the Gate streams
        let page_scripts = if self.scripts_list.is_some() {
            Vec::new()
        } else {
            [generated.page_scripts, own].concat()
        };
        let page_styles = if self.styles_list.is_some() {
            &[]
        } else {
            generated.page_styles
        };
        let lazy_head = if self.scripts_list.is_some() {
            None
        } else {
            generated.lazy_head
        };
        let body = hermet_syntax::postprocess_rendered_html_with_lazy(
            html,
            &[],
            crate::head(),
            &page_scripts,
            page_styles,
            lazy_head,
            canonical,
        )
        .map(|out| out.html)
        .map_err(|why| format!("{path}: {why}"))?;
        let body = match alternates {
            [] => body,
            links => match hermet_syntax::insert_alternates(&body, links)
                .map_err(|why| format!("{path}: {why}"))?
            {
                Some(with_links) => with_links.into(),
                None => body,
            },
        };
        // The list: the site's scripts once, at its start (static generation gives a file that is not there yet, and the
        // site's scripts are the same for every page), then a line for each script this page has of its own (Issue #350)
        if let Some(list) = self.scripts_list.as_deref() {
            let io = |e: std::io::Error| format!("cannot write {}: {e}", list.display());
            let writer = match &mut self.scripts {
                Some(writer) => writer,
                None => {
                    let listed = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(list)
                        .map_err(io)?;
                    let empty = listed.metadata().map_err(io)?.len() == 0;
                    let mut writer = std::io::BufWriter::new(listed);
                    if empty {
                        writer
                            .write_all(
                                hermet_syntax::page_scripts_list_with_lazy(
                                    generated.page_scripts,
                                    generated.lazy_head,
                                )
                                .as_bytes(),
                            )
                            .map_err(io)?;
                    }
                    self.scripts.insert(writer)
                }
            };
            writer
                .write_all(hermet_syntax::page_scripts_lines(&named, own).as_bytes())
                .map_err(io)?;
        }
        // The stylesheet list is site-wide. Assemble needs it once, even for many pages.
        if let Some(list) = self.styles_list.as_deref().filter(|_| !self.styles_written) {
            std::fs::write(list, hermet_syntax::page_styles_list(generated.page_styles))
                .map_err(|e| format!("cannot write {}: {e}", list.display()))?;
            self.styles_written = true;
        }
        self.write_files(generated)?;
        let html = format!("{body}{TAIL}");
        let io = |e: std::io::Error| format!("cannot write {}: {e}", file.display());
        std::fs::create_dir_all(file.parent().unwrap_or(self.out)).map_err(io)?;
        std::fs::write(&file, html).map_err(io)?;
        // The same values, in the same order, as the headers the Gate adds to page responses (where runtime returns the
        // Shared Renderer response), except Cache-Control: a generated page is the same for everyone
        let headers = [
            ("content-security-policy", generated.csp),
            ("x-content-type-options", "nosniff"),
            ("referrer-policy", "strict-origin-when-cross-origin"),
            ("cache-control", GENERATED_CACHE_CONTROL),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()));
        let rules = self.out.join("_headers");
        let io = |e: std::io::Error| format!("cannot write {}: {e}", rules.display());
        let writer = match &mut self.headers {
            Some(writer) => writer,
            None => {
                let file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&rules)
                    .map_err(io)?;
                self.headers.insert(std::io::BufWriter::new(file))
            }
        };
        writer
            .write_all(
                format_rule(
                    &hermet_syntax::base_path::public_url(crate::__base_path(), path),
                    &headers,
                )
                .as_bytes(),
            )
            .map_err(io)
    }

    /// Flushes any buffered `scripts_list` and `out/_headers` writers opened during the session.
    pub(crate) fn finish(mut self) -> Result<(), String> {
        use std::io::Write;
        if let Some(writer) = &mut self.scripts {
            let list = self
                .scripts_list
                .as_deref()
                .expect("scripts writer opened from scripts_list");
            writer
                .flush()
                .map_err(|e| format!("cannot write {}: {e}", list.display()))?;
        }
        if let Some(writer) = &mut self.headers {
            let rules = self.out.join("_headers");
            writer
                .flush()
                .map_err(|e| format!("cannot write {}: {e}", rules.display()))?;
        }
        Ok(())
    }
}

/// The name of the environment variable static generation passes the mode's public origin in, to the render program.
#[cfg(not(target_arch = "wasm32"))]
pub const PUBLIC_ORIGIN_ENV: &str = "HERMET_PUBLIC_ORIGIN";

/// The site's public origin, in a render program: what static generation passed ([`PUBLIC_ORIGIN_ENV`], the origin of
/// the mode being built), or else what this package was built with. A render package of its own reads no configuration
/// when it is built (`run_static`), so for it the variable is the only source.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn public_origin(generated: &crate::Generated) -> Option<String> {
    origin_from(std::env::var(PUBLIC_ORIGIN_ENV).ok(), generated)
}

/// [`public_origin`] with the site's base path: what a path of the site is added to for its absolute URL.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn public_address(generated: &crate::Generated) -> Option<String> {
    public_origin(generated).map(|origin| origin + crate::__base_path())
}

/// `passed` is the variable's value. Set and empty means the mode being built declares no origin: nothing is taken from
/// the package then, which may have been built with another mode's.
#[cfg(not(target_arch = "wasm32"))]
fn origin_from(passed: Option<String>, generated: &crate::Generated) -> Option<String> {
    match passed {
        Some(origin) => (!origin.is_empty()).then_some(origin),
        None => generated.public_origin.map(str::to_string),
    }
}

/// Writes `sitemap.xml` to `out`, listing the generated pages at `paths` (`/guide/a/`, `/about`), when the site
/// declares its public origin; without one nothing is written (a sitemap's URLs are absolute). For a render program
/// that writes its pages one by one with [`write_prerendered`]; `App::write_prerendered` writes the sitemap itself.
/// With more URLs than one sitemap file may hold (50,000, or 25 MiB: the most Cloudflare serves as one static file), `sitemap.xml` is a sitemap index naming
/// `sitemap-1.xml`, `sitemap-2.xml`, …, which hold the URLs in the order given.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_sitemap(
    out: &std::path::Path,
    generated: &crate::Generated,
    paths: &[&str],
) -> Result<(), String> {
    write_sitemap_dated(
        out,
        generated,
        &paths
            .iter()
            .map(|path| PrerenderUrl::new(*path))
            .collect::<Vec<_>>(),
    )
}

/// As [`write_sitemap`], with the date each page last changed: a URL given with `.modified(date)`
/// (`PrerenderUrl::new("/guide/a/").modified("2026-12-01")`) has that date as its `<lastmod>`, and one without has
/// none. A date in a form `<lastmod>` does not take is an `Err`, also when no sitemap is written (no public origin).
#[cfg(not(target_arch = "wasm32"))]
pub fn write_sitemap_dated(
    out: &std::path::Path,
    generated: &crate::Generated,
    urls: &[PrerenderUrl],
) -> Result<(), String> {
    let origin = public_address(generated);
    let mut listed = Vec::with_capacity(urls.len());
    for PrerenderUrl { path, modified } in urls {
        if let Some(date) = modified {
            hermet_syntax::sitemap_lastmod(date)
                .map_err(|why| format!("sitemap.xml: {path}: {why}"))?;
        }
        if let Some(origin) = &origin {
            // The same reading of a path as write_prerendered: "about" (no leading /) would be written as https://example.comabout
            hermet_syntax::prerender::output_file(path).map_err(|e| format!("sitemap.xml: {e}"))?;
            listed.push((format!("{origin}{path}"), modified.clone()));
        }
    }
    match origin {
        Some(origin) => write_sitemap_files(out, &sitemap_files(&origin, &listed)?),
        None => Ok(()),
    }
}

/// The files of the sitemap ([`hermet_syntax::sitemap_files`]) for these absolute URLs, on the public origin `origin`.
/// None for an empty list.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn sitemap_files(
    origin: &str,
    urls: &[(String, Option<String>)],
) -> Result<Vec<(String, String)>, String> {
    if urls.is_empty() {
        return Ok(Vec::new());
    }
    hermet_syntax::sitemap_files(origin, urls)
}

/// Writes the files of the sitemap to `out`: none if any of them is already there.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write_sitemap_files(
    out: &std::path::Path,
    files: &[(String, String)],
) -> Result<(), String> {
    for (name, _) in files {
        if !out.join(name).exists() {
            continue;
        }
        if name == "sitemap.xml" {
            return Err("sitemap.xml is already in the output folder (a page generated at /sitemap.xml?). With a public origin declared, static generation writes it".to_string());
        }
        return Err(format!("{name} is already in the output folder. With a public origin declared and more URLs than one sitemap file holds, static generation writes sitemap.xml as a sitemap index and the files it names, sitemap-1.xml to {}", files.last().map_or(name.as_str(), |(last, _)| last.as_str())));
    }
    for (name, xml) in files {
        let file = out.join(name);
        std::fs::write(&file, xml).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    }
    Ok(())
}

/// [`write_prerendered`] for HTML that is already rendered (a page's `load`, called by `App::write_prerendered`).
/// `own`: the scripts for elements that this page has beside the site's (`generated.page_scripts`): the JS of its
/// folder of Markdown's `layout.html` ([`with_folder`]).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write_html(
    out: &std::path::Path,
    generated: &crate::Generated,
    own: &[crate::ElementScript],
    path: &str,
    html: &str,
    canonical: Option<&str>,
) -> Result<(), String> {
    let mut writer = PrerenderWriter::new(out);
    writer.write_html(generated, own, path, html, canonical)?;
    writer.finish()
}

/// [`write_html`], with the file static generation asked the scripts list to be written to (`scripts_list`), if it did.
#[cfg(all(test, not(target_arch = "wasm32")))]
fn write_html_with(
    out: &std::path::Path,
    generated: &crate::Generated,
    own: &[crate::ElementScript],
    path: &str,
    html: &str,
    canonical: Option<&str>,
    scripts_list: Option<&std::path::Path>,
) -> Result<(), String> {
    let mut writer =
        PrerenderWriter::with_scripts_list(out, scripts_list.map(std::path::Path::to_path_buf));
    writer.write_html(generated, own, path, html, canonical)?;
    writer.finish()
}

/// The value of a future that is finished the first time it is asked, `None` if it is not. A page's `load` generated at
/// build time has nothing to wait for (no request, no storage, no timer): one that waits anyway cannot be run here.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn finished<T>(
    mut future: std::pin::Pin<Box<dyn std::future::Future<Output = T>>>,
) -> Option<T> {
    match future
        .as_mut()
        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
    {
        std::task::Poll::Ready(value) => Some(value),
        std::task::Poll::Pending => None,
    }
}

/// The site's render program, as [`crate::render_main!`] writes it: the folder to write to is the first argument (static
/// generation in `hermet build` passes a temporary one), and every page the manifest declares with `.prerender()` or `.prerender_each(…)` is
/// written there. Exit code 0 when all are written, 1 with the reason when one is not, 2 without the argument. A panic of
/// the manifest or of a page's `load` is a reason too (exit code 1); Rust also prints its own line for the panic.
#[cfg(not(target_arch = "wasm32"))]
pub fn render_main<L: crate::locale::SiteLocale>(
    app: fn() -> crate::App<L>,
) -> std::process::ExitCode {
    let Some(out) = std::env::args_os().nth(1) else {
        eprintln!("usage: render <output directory> (passed by static generation in hermet build)");
        return std::process::ExitCode::from(2);
    };
    // The manifest's own checks stop by panicking (they are written to stop a Worker at startup): a path that does not
    // parse, .prerender() or .prerender_each(…) on a page with Server Islands or only_for. Here that is a reason and exit code 1, like the rest
    let written = match std::panic::catch_unwind(|| crate::runtime::__erase_app(app())) {
        Ok(app) => {
            for at in app.generated_pages_kept() {
                eprintln!("{}", kept_warning(&at));
            }
            // A site with languages writes its pages in the site: its default language for what is not a page in a
            // language (the pages of a folder of Markdown)
            let write = || app.write_prerendered(std::path::Path::new(&out));
            #[cfg(feature = "locales")]
            let write = || match app.core.locales {
                Some(hooks) => crate::locale::in_site((hooks.default_locale)(), write),
                None => write(),
            };
            write()
        }
        Err(panic) => Err(format!("the manifest stopped: {}", panic_text(&panic))),
    };
    match written {
        Ok(n) => {
            println!("rendered {n} page(s)");
            std::process::ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("render: {why}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// What the render program says for a page that is generated at build time and is still in the Worker
/// ([`crate::App::generated_pages_kept`]). Not an error: the page is written and served as any other.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn kept_warning(at: &str) -> String {
    format!(
        "warning: page {at} is generated at build time, and its load and templates are in the Worker's Wasm too, where nothing calls them: it is given to Page::at as a PageBody. To leave it out of the Worker, write Page::at(\"{at}\", load).layout(f) for a page in a layout, or Page::at(\"{at}\", load) for a view that is a whole document"
    )
}

/// What a panic said (the message of `panic!`, `assert!`, `expect`).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn panic_text(panic: &Box<dyn std::any::Any + Send>) -> String {
    panic
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_else(|| "(no message)".to_string())
}

/// A site's render program (`src/bin/render.rs`): `hermet::render_main!(manifest::app);`, after the lines that read
/// the site's `src/lib.rs` as a module (`#[path = "../lib.rs"] mod site; use site::*;`, both natively only). A render
/// program in a package of its own names the site's crate: `hermet::render_main!(my_site::manifest::app);`.
///
/// The argument is the site's manifest function (`fn() -> App`). Natively, `main` writes every page declared with
/// `.prerender()` or `.prerender_each(…)` ([`render_main`]). The binary is also compiled when the Worker is built (wasm32), where it has nothing
/// to do: there `main` is empty.
#[macro_export]
macro_rules! render_main {
    ($app:path) => {
        #[cfg(target_arch = "wasm32")]
        fn main() {}

        #[cfg(not(target_arch = "wasm32"))]
        fn main() -> ::std::process::ExitCode {
            $crate::render_main($app)
        }
    };
}

/// One URL of a page generated at build time, with the date the page last changed when the site knows it. The date
/// goes to `sitemap.xml` as `<lastmod>`; a URL without one is listed without `<lastmod>`.
///
/// ```ignore
/// pub fn paths() -> Vec<hermet::PrerenderUrl> {
///     posts::all().iter().map(|post| hermet::PrerenderUrl::new(format!("/posts/{}", post.slug)).modified(post.updated)).collect()
/// }
/// ```
///
/// Give the date the page's content last changed (a post's updated date, the date in a document's front matter), not
/// the day of the build: a search engine uses `<lastmod>` only where it is right. Hermet works no date out by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrerenderUrl {
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) path: String,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) modified: Option<String>,
}

impl PrerenderUrl {
    /// The URL to generate (`/posts/a`, or `/posts/a/` to write it as a folder), with no date.
    pub fn new(path: impl Into<String>) -> Self {
        PrerenderUrl {
            path: path.into(),
            modified: None,
        }
    }

    /// The date the page last changed: a date (`2026-12-01`), or a date and time with its seconds and its
    /// time zone (`2026-12-01T09:30:00+09:00`, `2026-12-01T00:30:00Z`). It is checked when `sitemap.xml` is written, and a
    /// value in another form stops the build with the URL and the value.
    pub fn modified(mut self, date: impl Into<String>) -> Self {
        self.modified = Some(date.into());
        self
    }
}

impl From<String> for PrerenderUrl {
    fn from(path: String) -> Self {
        PrerenderUrl::new(path)
    }
}

impl From<&str> for PrerenderUrl {
    fn from(path: &str) -> Self {
        PrerenderUrl::new(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_html_is_the_allowlist_check() {
        // What Shared::first_html would take from D1, a render program can make from a string
        let html = "<h2 id=\"c-見出し\">見出し</h2><p><a href=\"#c-見出し\">上へ</a> <img src=\"/img/a.png\" alt=\"図\"></p>";
        assert_eq!(built_html(html).unwrap().as_str(), html);
        // Nothing is rewritten: what is outside the list is refused, and the error says what
        // Headings as people write them (Issue #217): an emoji, a combining voiced sound mark, Devanagari; a link to each
        for id in [
            "c-お問い合わせ-☎\u{fe0f}",
            "c-か\u{3099}いと\u{3099}",
            "c-हिन्दी-शीर्षक",
        ] {
            let html = format!("<h2 id=\"{id}\">a</h2><p><a href=\"#{id}\">up</a></p>");
            assert_eq!(built_html(html.as_str()).unwrap().as_str(), html);
        }
        for id in ["c-a b", "c-a\u{202e}b", "c-a'b", "c-100%", "c-a:~:b"] {
            assert!(
                built_html(format!("<h2 id=\"{id}\">a</h2>")).is_err(),
                "{id:?}"
            );
        }
        let why = built_html("<h2 id=\"見出し\">a</h2>").unwrap_err();
        assert!(
            why.starts_with("built_html: ") && why.contains("id must start with c-"),
            "{why}"
        );
        assert!(built_html("<script>x</script>").is_err());
    }

    struct Doc(&'static str);
    impl crate::Islands for Doc {}
    impl crate::Template for Doc {
        fn __hermet_render(&self, out: &mut String) {
            out.push_str(self.0);
        }
    }

    /// A form that writes `{hermet:lang-field}`, as a render program writes it: in no language
    #[cfg(feature = "locales")]
    struct WithField;
    #[cfg(feature = "locales")]
    impl crate::Islands for WithField {}
    #[cfg(feature = "locales")]
    impl crate::EmbeddableTemplate for WithField {}
    #[cfg(feature = "locales")]
    impl crate::Template for WithField {
        fn __hermet_render(&self, out: &mut String) {
            out.push_str("<form method=\"post\">");
            crate::locale::__lang_field(out);
            out.push_str("</form>");
        }
    }

    /// A render program writes in no language: the field in the page, or in a part rendered before it, stops static
    /// generation, and the page is not written
    #[cfg(feature = "locales")]
    #[test]
    fn a_page_a_render_program_writes_with_the_language_field_stops_it() {
        let out = std::env::temp_dir().join(format!(
            "hermet-write-prerendered-field-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        let generated = crate::Generated {
            head: "",
            csp: "default-src 'none'",
            form_redirects: &[],
            fixed_files: &[],
            public_origin: None,
            base_path: "",
            page_scripts: &[],
            files: &[],
            html_key: "",
            websocket_classes: None,
            page_styles: &[],
            lazy_head: None,
        };
        let why = write_prerendered(&out, &generated, "/contact", &WithField).unwrap_err();
        assert!(
            why.starts_with(
                "/contact: a template writes {hermet:lang-field} where no page's language is known"
            ),
            "{why}"
        );
        assert!(!out.join("contact.html").exists());
        // A part rendered before the page is written (crate::Markup::of), then a page without the field
        let part = crate::Markup::of(&WithField);
        let why = write_prerendered(
            &out,
            &generated,
            "/part",
            &Doc("<html><head></head><body></body></html>"),
        )
        .unwrap_err();
        assert!(
            why.contains("in this page, or in a part rendered before it was written"),
            "{why}"
        );
        drop(part);
        // Taken once: the next page is written
        write_prerendered(
            &out,
            &generated,
            "/next",
            &Doc("<html><head></head><body></body></html>"),
        )
        .unwrap();
        // A part before the page, and the page itself, both with the field: one refusal, and nothing left for the next
        let part = crate::Markup::of(&WithField);
        assert!(write_prerendered(&out, &generated, "/both", &WithField).is_err());
        drop(part);
        write_prerendered(
            &out,
            &generated,
            "/after-both",
            &Doc("<html><head></head><body></body></html>"),
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&out);
    }

    /// Native rendering: file names, how the document is closed (the Shared Renderer cuts, the Gate streams), and the _headers rules
    #[test]
    fn writes_the_page_and_its_headers_like_the_worker() {
        let out =
            std::env::temp_dir().join(format!("hermet-write-prerendered-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        let generated = crate::Generated {
            head: "",
            csp: "default-src 'none'",
            form_redirects: &[],
            fixed_files: &[],
            public_origin: None,
            base_path: "",
            page_scripts: &[],
            files: &[],
            html_key: "",
            websocket_classes: None,
            page_styles: &[],
            lazy_head: None,
        };
        write_prerendered(
            &out,
            &generated,
            "/guide/a/",
            &Doc("<!doctype html><html><head></head><body><p>a</p>\n</body>\n</html>\n"),
        )
        .unwrap();
        write_prerendered(
            &out,
            &generated,
            "/about",
            &Doc("<!doctype html><html><head></head><body>b</body></html>"),
        )
        .unwrap();
        // Cut everything after the last </body> and append the closing tags the Gate streams (same as rendered in the Worker)
        assert_eq!(
            std::fs::read_to_string(out.join("guide/a/index.html")).unwrap(),
            "<!doctype html><html><head></head><body><p>a</p>\n</body></html>\n"
        );
        assert_eq!(
            std::fs::read_to_string(out.join("about.html")).unwrap(),
            "<!doctype html><html><head></head><body>b</body></html>\n"
        );
        // Cache-Control is not the Gate's private, no-store: the page is the same for everyone, and a browser may keep it
        let rule = "  content-security-policy: default-src 'none'\n  x-content-type-options: nosniff\n  referrer-policy: strict-origin-when-cross-origin\n  cache-control: public, max-age=0, must-revalidate\n";
        assert_eq!(
            std::fs::read_to_string(out.join("_headers")).unwrap(),
            format!("/guide/a/\n{rule}/about\n{rule}")
        );
        // Duplicate URLs, URLs that cannot be written, and Server Island placeholders stop without writing
        assert!(write_prerendered(&out, &generated, "/about", &Doc("x"))
            .unwrap_err()
            .contains("is duplicated"));
        assert!(write_prerendered(&out, &generated, "/assets/x", &Doc("x"))
            .unwrap_err()
            .contains("reserved by Hermet"));
        assert!(write_prerendered(&out, &generated, "/a b", &Doc("x")).is_err());
        let island = write_prerendered(
            &out,
            &generated,
            "/island",
            &Doc("<html><head></head><body><div data-island=\"cart\"></div></body></html>"),
        )
        .unwrap_err();
        assert!(island.contains("Server Island"), "{island}");
        assert!(!out.join("island.html").exists() && !out.join("assets").exists());
        // Under static generation (Issue #75): the list of the scripts that are for certain elements goes to the file it
        // named, for the step after the assembly, and the page is written whole
        static SCRIPTS: [crate::ElementScript<'static>; 1] = [crate::ElementScript {
            elements: &["x-chart"],
            src: "/assets/chart.1.js",
            integrity: "AAA=",
        }];
        let with_scripts = crate::Generated {
            head: "",
            csp: "default-src 'none'",
            form_redirects: &[],
            fixed_files: &[],
            public_origin: None,
            base_path: "",
            page_scripts: &SCRIPTS,
            files: &[],
            html_key: "",
            websocket_classes: None,
            page_styles: &[],
            lazy_head: None,
        };
        let list = out.join("page-scripts");
        write_html_with(
            &out,
            &with_scripts,
            &[],
            "/listed",
            "<!doctype html><html><head></head><body>c</body></html>",
            None,
            Some(&list),
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&list).unwrap(),
            "/assets/chart.1.js\tAAA=\tx-chart\n"
        );
        assert_eq!(
            std::fs::read_to_string(out.join("listed.html")).unwrap(),
            "<!doctype html><html><head></head><body>c</body></html>\n"
        );
        // A page that has a script beside the site's (the JS of its folder of Markdown's layout.html, Issue #350) adds a
        // line of its own, with its file. The site's lines are written once, whichever page comes first or last
        let toc = crate::ElementScript {
            elements: &["x-toc"],
            src: "/assets/hermet/markdown.2.js",
            integrity: "BBB=",
        };
        write_html_with(
            &out,
            &with_scripts,
            &[toc],
            "/folder/",
            "<!doctype html><html><head></head><body>c</body></html>",
            None,
            Some(&list),
        )
        .unwrap();
        write_html_with(
            &out,
            &with_scripts,
            &[],
            "/after",
            "<!doctype html><html><head></head><body>c</body></html>",
            None,
            Some(&list),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&list).unwrap(), "/assets/chart.1.js\tAAA=\tx-chart\npage\tfolder/index.html\t/assets/hermet/markdown.2.js\tBBB=\tx-toc\n");
        let first = out.join("page-scripts-folder-first");
        write_html_with(
            &out,
            &with_scripts,
            &[toc],
            "/first/",
            "<!doctype html><html><head></head><body>c</body></html>",
            None,
            Some(&first),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "/assets/chart.1.js\tAAA=\tx-chart\npage\tfirst/index.html\t/assets/hermet/markdown.2.js\tBBB=\tx-toc\n");
        // Run by hand (no list), the render program takes the unused scripts out itself: the site's and the page's own
        let head: &'static str = format!("{}{}", SCRIPTS[0].head_tag(), toc.head_tag()).leak();
        let by_hand = |url: &str, body: &str| {
            crate::with_head(Some(head), || {
                write_html_with(
                    &out,
                    &with_scripts,
                    &[toc],
                    url,
                    &format!("<!doctype html><html><head>{head}</head><body>{body}</body></html>"),
                    None,
                    None,
                )
            })
            .unwrap();
            std::fs::read_to_string(out.join(hermet_syntax::prerender::output_file(url).unwrap()))
                .unwrap()
        };
        assert_eq!(
            by_hand("/hand/toc", "<x-toc></x-toc>"),
            format!(
                "<!doctype html><html><head>{}</head><body><x-toc></x-toc></body></html>\n",
                toc.head_tag()
            )
        );
        assert_eq!(
            by_hand("/hand/plain", "c"),
            "<!doctype html><html><head></head><body>c</body></html>\n"
        );
        let _ = std::fs::remove_dir_all(&out);
    }

    #[test]
    fn prerender_writer_prunes_lazy_head_and_emits_lazy_list_entry() {
        const MAP: &str = "<script type=\"importmap\">{\"imports\":{},\"integrity\":{\"/assets/stage.1.js\":\"sha256-S=\"}}</script>";
        const LOADER: &str = "<script>(()=>{/*lazy*/})()</script>";
        const STYLE: &str = "<style>body{}</style>";
        const HEAD: &str = "<style>body{}</style><script type=\"importmap\">{\"imports\":{},\"integrity\":{\"/assets/stage.1.js\":\"sha256-S=\"}}</script><script>(()=>{/*lazy*/})()</script>";
        const LAZY: crate::LazyHead<'static> = crate::LazyHead {
            elements: &["x-stage"],
            loader_tag: LOADER,
            prunable_import_map_tag: Some(MAP),
        };
        let generated = crate::Generated {
            head: HEAD,
            csp: "default-src 'none'; script-src 'sha256-M' 'sha256-L'; trusted-types 'none'",
            form_redirects: &[],
            fixed_files: &[],
            public_origin: None,
            base_path: "",
            page_scripts: &[],
            files: &[],
            html_key: "",
            websocket_classes: None,
            page_styles: &[],
            lazy_head: Some(LAZY),
        };

        // Direct prerender (scripts_list = None) prunes lazy head on static pages and keeps it on lazy pages
        let out_direct = out_dir("lazy-direct");
        crate::with_head(Some(HEAD), || {
            let mut writer = PrerenderWriter::with_scripts_list(&out_direct, None);
            writer
                .write_html(
                    &generated,
                    &[],
                    "/plain",
                    &format!(
                        "<!doctype html><html><head>{HEAD}</head><body><p>plain</p></body></html>"
                    ),
                    None,
                )
                .unwrap();
            writer.write_html(&generated, &[], "/lazy", &format!("<!doctype html><html><head>{HEAD}</head><body><x-stage></x-stage></body></html>"), None).unwrap();
            writer.finish().unwrap();
        });
        let plain_html = std::fs::read_to_string(out_direct.join("plain.html")).unwrap();
        let lazy_html = std::fs::read_to_string(out_direct.join("lazy.html")).unwrap();
        assert!(
            !plain_html.contains(LOADER) && !plain_html.contains(MAP) && plain_html.contains(STYLE),
            "{plain_html}"
        );
        assert!(
            lazy_html.contains(LOADER) && lazy_html.contains(MAP) && lazy_html.contains(STYLE),
            "{lazy_html}"
        );
        let _ = std::fs::remove_dir_all(&out_direct);

        // Deferred prerender (scripts_list = Some) keeps full head and writes lazy line to scripts_list
        let out_deferred = out_dir("lazy-deferred");
        let list = out_deferred.join("page-scripts");
        crate::with_head(Some(HEAD), || {
            let mut writer = PrerenderWriter::with_scripts_list(&out_deferred, Some(list.clone()));
            writer
                .write_html(
                    &generated,
                    &[],
                    "/plain",
                    &format!(
                        "<!doctype html><html><head>{HEAD}</head><body><p>plain</p></body></html>"
                    ),
                    None,
                )
                .unwrap();
            writer.finish().unwrap();
        });
        let raw_plain = std::fs::read_to_string(out_deferred.join("plain.html")).unwrap();
        assert!(
            raw_plain.contains(LOADER) && raw_plain.contains(MAP),
            "{raw_plain}"
        );
        let listed = hermet_syntax::ScriptsList::read(&std::fs::read_to_string(&list).unwrap());
        let pruned = listed.drop_unused("plain.html", &raw_plain).unwrap();
        assert!(
            !pruned.contains(LOADER) && !pruned.contains(MAP) && pruned.contains(STYLE),
            "{pruned}"
        );
        let _ = std::fs::remove_dir_all(&out_deferred);

        // built_modules marks the import map non-prunable when modules are added
        let with_mod = built_modules(&generated, &[("search", "export const ok = 1;")]).unwrap();
        assert_eq!(with_mod.lazy_head.unwrap().prunable_import_map_tag, None);
    }

    /// Two folders of Markdown with the same JS in their `layout.html` share the file, and each keeps its own word on
    /// when its pages load it (Issue #350): one loads it for an element (`for`), the other always. Whichever folder is
    /// written first, static generation takes the `<script>` out of the pages of the first folder that do not have the
    /// element, and leaves it in the pages of the second
    #[cfg(feature = "markdown")]
    #[test]
    fn two_folders_with_the_same_js_each_keep_their_own_loading() {
        use hermet_syntax::client::Loading;
        static SITE: crate::Generated = crate::Generated {
            head: "",
            csp: "default-src 'none'; script-src 'none'",
            form_redirects: &[],
            fixed_files: &[],
            public_origin: None,
            base_path: "",
            page_scripts: &[],
            files: &[],
            html_key: "",
            websocket_classes: None,
            page_styles: &[],
            lazy_head: None,
        };
        let body = "customElements.define(\"x-menu\", class extends HTMLElement {});";
        let script = |elements: &[&str]| crate::markdown::FolderScript {
            body: body.to_string(),
            loading: Loading {
                elements: elements.iter().map(|name| name.to_string()).collect(),
                when: None,
            },
        };
        let (path, integrity) = hermet_syntax::folder_script_asset(body);
        let tag = hermet_syntax::module_script(&path, &integrity);
        for blog_first in [true, false] {
            let out = std::env::temp_dir().join(format!(
                "hermet-folders-same-js-{}-{blog_first}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&out);
            std::fs::create_dir_all(&out).unwrap();
            let list = out.join("page-scripts");
            // What App::write_prerendered does for each folder: the folder's head and policy, then its pages
            let write = |url: &str, script: &crate::markdown::FolderScript, page_body: &str| {
                let (generated, own) =
                    crate::with_head(Some(""), || with_folder(&SITE, None, Some(script))).unwrap();
                assert_eq!(generated.head, tag, "the same file for the two folders");
                assert!(
                    generated.page_scripts.is_empty(),
                    "the site's scripts, and not the folder's"
                );
                let html = format!(
                    "<!doctype html><html><head>{}</head><body>{page_body}</body></html>",
                    generated.head
                );
                crate::with_head(Some(generated.head), || {
                    write_html_with(
                        &out,
                        generated,
                        own.as_slice(),
                        url,
                        &html,
                        None,
                        Some(&list),
                    )
                })
                .unwrap();
            };
            let blog = |url: &str, page_body: &str| write(url, &script(&["x-menu"]), page_body);
            let docs = |url: &str| write(url, &script(&[]), "<p>docs</p>");
            if blog_first {
                blog("/blog/", "<p>blog</p>");
                blog("/blog/with/", "<x-menu></x-menu>");
                docs("/docs/");
            } else {
                docs("/docs/");
                blog("/blog/with/", "<x-menu></x-menu>");
                blog("/blog/", "<p>blog</p>");
            }
            assert_eq!(
                std::fs::read_to_string(out.join(path.trim_start_matches('/'))).unwrap(),
                body
            );
            // The step of static generation after the assembly, on the three pages as written
            let listed = hermet_syntax::ScriptsList::read(&std::fs::read_to_string(&list).unwrap());
            let finished = |file: &str| {
                let html = std::fs::read_to_string(out.join(file)).unwrap();
                assert!(
                    html.contains(&tag),
                    "the render program leaves every script in the page: {html}"
                );
                listed.drop_unused(file, &html).unwrap_or(html)
            };
            assert!(
                !finished("blog/index.html").contains("<script"),
                "blog first: {blog_first}"
            );
            assert!(
                finished("blog/with/index.html").contains(&tag),
                "blog first: {blog_first}"
            );
            assert!(
                finished("docs/index.html").contains(&tag),
                "blog first: {blog_first}"
            );
            let _ = std::fs::remove_dir_all(&out);
        }
    }

    /// A render package's Client Island JS and modules are written with its pages, and a module the render program
    /// made joins them, the import map and the policy (Issue #125)
    #[test]
    fn the_render_program_writes_its_js_and_the_modules_it_made() {
        use hermet_syntax::{base64, sha256};
        let out = std::env::temp_dir().join(format!("hermet-built-modules-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        const HEAD: &str = "<script type=\"module\" src=\"/assets/search.0123456789abcdef.js\" integrity=\"sha256-S\"></script>";
        let generated = crate::Generated {
            head: HEAD,
            csp: "default-src 'none'; script-src 'sha256-S'; trusted-types 'none'",
            form_redirects: &[],
            fixed_files: &[],
            public_origin: None,
            base_path: "",
            page_scripts: &[],
            files: &[("/assets/search.0123456789abcdef.js", "search()")],
            html_key: "",
            websocket_classes: None,
            page_styles: &[],
            lazy_head: None,
        };
        let index = "export const pages = [\"a\"];";
        let with = built_modules(&generated, &[("search-index", index)]).unwrap();
        let (path, integrity) = hermet_syntax::module_asset("search-index", index);
        let map = format!("{{\"imports\":{{\"search-index\":\"{path}\"}},\"integrity\":{{\"{path}\":\"sha256-{integrity}\"}}}}");
        assert_eq!(
            with.head,
            format!("<script type=\"importmap\">{map}</script>{HEAD}")
        );
        assert_eq!(with.csp, format!("default-src 'none'; script-src 'sha256-S' 'sha256-{}' 'sha256-{integrity}'; trusted-types 'none'", base64(&sha256(map.as_bytes()))));
        assert_eq!(
            with.files,
            [
                ("/assets/search.0123456789abcdef.js", "search()"),
                (path.as_str(), index)
            ]
        );
        // Every page writes the files once, and its rule carries the new policy
        for url in ["/a/", "/b/"] {
            write_html_with(
                &out,
                with,
                &[],
                url,
                "<!doctype html><html><head></head><body>c</body></html>",
                None,
                None,
            )
            .unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(out.join("assets/search.0123456789abcdef.js")).unwrap(),
            "search()"
        );
        assert_eq!(
            std::fs::read_to_string(out.join(path.trim_start_matches('/'))).unwrap(),
            index
        );
        assert_eq!(
            std::fs::read_to_string(out.join("_headers"))
                .unwrap()
                .matches(&format!("content-security-policy: {}", with.csp))
                .count(),
            2
        );
        // A file of that name with another body is not overwritten
        std::fs::write(out.join("assets/search.0123456789abcdef.js"), "other").unwrap();
        assert!(write_html_with(
            &out,
            with,
            &[],
            "/c/",
            "<!doctype html><html><head></head><body>c</body></html>",
            None,
            None
        )
        .unwrap_err()
        .contains("another body"));
        // The checks of a module: its name, a name that is taken (a Client Island's JS, a module, one given twice), a static import
        let err = |modules: &[(&str, &str)]| built_modules(with, modules).err().unwrap();
        assert!(err(&[("Search Index", "x")]).contains("lowercase letters"));
        assert!(
            err(&[("search", "x")]).contains("already has"),
            "a Client Island's JS"
        );
        assert!(
            err(&[("search-index", "x")]).contains("already has"),
            "a module in the import map"
        );
        assert!(err(&[("words", "x"), ("words", "y")]).contains("already has"));
        let import = err(&[(
            "words",
            "export const a = 1;\nimport { b } from \"search-index\";\n",
        )]);
        assert!(
            import.contains("module \"words\", line 2") && import.contains("static import"),
            "{import}"
        );
        // No modules: the same values
        let same = built_modules(&generated, &[]).unwrap();
        assert_eq!(
            (same.head, same.csp, same.files),
            (generated.head, generated.csp, generated.files)
        );
        // A page written with another Generated than the first one would carry the first one's <head>: stopped
        crate::set_head("");
        assert!(write_prerendered(&out, with, "/d/", &Doc("x"))
            .unwrap_err()
            .contains("another Generated"));
        let _ = std::fs::remove_dir_all(&out);
    }

    impl crate::DocumentTemplate for Doc {}
    struct Note(String);
    impl crate::Islands for Note {}
    impl crate::DocumentTemplate for Note {}
    impl crate::Template for Note {
        fn __hermet_render(&self, out: &mut String) {
            out.push_str(&format!(
                "<!doctype html><html><head></head><body><p>{}</p></body></html>",
                self.0
            ));
        }
    }

    static GENERATED: crate::Generated = crate::Generated {
        head: "",
        csp: "default-src 'none'",
        form_redirects: &[],
        fixed_files: &[],
        public_origin: None,
        base_path: "",
        page_scripts: &[],
        files: &[],
        html_key: "",
        websocket_classes: None,
        page_styles: &[],
        lazy_head: None,
    };

    fn out_dir(name: &str) -> std::path::PathBuf {
        let out = std::env::temp_dir().join(format!(
            "hermet-manifest-prerender-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        out
    }

    async fn note(ctx: crate::context::BundledPage) -> crate::Result<Option<Note>> {
        // Only the notes the site has: another slug is a 404
        Ok(match ctx.params().get("slug") {
            Some(slug @ ("a" | "b")) => Some(Note(format!("note {slug}"))),
            _ => None,
        })
    }
    async fn home() -> crate::Result<Doc> {
        Ok(Doc(
            "<!doctype html><html><head></head><body>home</body></html>",
        ))
    }

    /// The manifest drives static generation: every URL of every page declared with .prerender() or .prerender_each(…)
    /// is written from that page's own load, called with the URL's route values. Other pages are not written.
    #[test]
    fn the_manifest_says_which_pages_are_written() {
        let out = out_dir("pages");
        let app = crate::App::new(&GENERATED)
            .page(
                crate::Page::at("/notes/{slug}", note)
                    .prerender_each(|| vec!["/notes/a/".into(), "/notes/b".into()]),
            )
            .page(crate::Page::at("/", home).prerender())
            .page(crate::Page::at("/live", home).until_deploy());
        assert_eq!(app.write_prerendered(&out), Ok(3));
        // A trailing / is the same route, served as a folder
        assert_eq!(
            std::fs::read_to_string(out.join("notes/a/index.html")).unwrap(),
            "<!doctype html><html><head></head><body><p>note a</p></body></html>\n"
        );
        assert_eq!(
            std::fs::read_to_string(out.join("notes/b.html")).unwrap(),
            "<!doctype html><html><head></head><body><p>note b</p></body></html>\n"
        );
        assert_eq!(
            std::fs::read_to_string(out.join("index.html")).unwrap(),
            "<!doctype html><html><head></head><body>home</body></html>\n"
        );
        assert!(!out.join("live.html").exists());
        let rules = std::fs::read_to_string(out.join("_headers")).unwrap();
        assert_eq!(
            rules
                .lines()
                .filter(|l| l.starts_with('/'))
                .collect::<Vec<_>>(),
            ["/notes/a/", "/notes/b", "/"]
        );
        assert_eq!(
            rules
                .matches("content-security-policy: default-src 'none'")
                .count(),
            3
        );
        // A manifest without a generated page writes nothing
        let none = out_dir("empty");
        assert_eq!(
            crate::App::new(&GENERATED)
                .page(crate::Page::at("/live", home).until_deploy())
                .write_prerendered(&none),
            Ok(0)
        );
        assert!(std::fs::read_dir(&none).unwrap().next().is_none());
        for dir in [out, none] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    static WITH_ORIGIN: crate::Generated = crate::Generated {
        head: "",
        csp: "default-src 'none'",
        form_redirects: &[],
        fixed_files: &[],
        public_origin: Some("https://example.com"),
        base_path: "",
        page_scripts: &[],
        files: &[],
        html_key: "",
        websocket_classes: None,
        page_styles: &[],
        lazy_head: None,
    };

    /// .prerender_each_dated(paths): a URL with .modified(date) has <lastmod> in sitemap.xml, one without has none, as
    /// the URLs of .prerender() and .prerender_each(paths). A date in another form stops the generation, also where
    /// no sitemap is written. write_sitemap_dated takes the same list
    #[test]
    fn a_date_given_with_a_url_is_the_lastmod_of_the_sitemap() {
        use crate::PrerenderUrl;
        fn dated() -> Vec<PrerenderUrl> {
            vec![
                PrerenderUrl::new("/notes/a/").modified("2026-12-01"),
                PrerenderUrl::new("/notes/b"),
                "/notes/c".into(),
            ]
        }
        fn about() -> Vec<PrerenderUrl> {
            vec![PrerenderUrl::new("/about").modified("2026-11-30T09:30:00+09:00")]
        }
        let app = || {
            crate::App::new(&WITH_ORIGIN)
                .page(crate::Page::at("/notes/{slug}", note_or_c).prerender_each_dated(dated))
                .page(crate::Page::at("/about", home).prerender_each_dated(about))
                .page(crate::Page::at("/", home).prerender())
                .page(
                    crate::Page::at("/copy", home)
                        .prerender_each_dated(|| {
                            vec![PrerenderUrl::new("/copy").modified("2026-01-01")]
                        })
                        .canonical(|_| None),
                )
        };
        async fn note_or_c(ctx: crate::context::BundledPage) -> crate::Result<Option<Doc>> {
            Ok(
                matches!(ctx.params().get("slug"), Some("a" | "b" | "c")).then_some(Doc(
                    "<!doctype html><html><head></head><body>n</body></html>",
                )),
            )
        }
        let out = out_dir("dated");
        assert_eq!(app().write_prerendered(&out), Ok(6));
        let dated_xml = |entries: &[(&str, Option<&str>)]| {
            hermet_syntax::sitemap_xml_dated(
                &entries
                    .iter()
                    .map(|(u, d)| (u.to_string(), d.map(str::to_string)))
                    .collect::<Vec<_>>(),
            )
        };
        // In the manifest's order; /copy has no canonical URL of its own, so it is not listed and its date is not used
        assert_eq!(
            std::fs::read_to_string(out.join("sitemap.xml")).unwrap(),
            dated_xml(&[
                ("https://example.com/notes/a/", Some("2026-12-01")),
                ("https://example.com/notes/b", None),
                ("https://example.com/notes/c", None),
                (
                    "https://example.com/about",
                    Some("2026-11-30T09:30:00+09:00")
                ),
                ("https://example.com/", None)
            ])
        );
        // The pages are written as with .prerender_each(paths)
        assert!(
            out.join("notes/a/index.html").exists()
                && out.join("notes/b.html").exists()
                && out.join("about.html").exists()
        );

        // A date in another form stops the generation and names the URL and the value, with and without a sitemap
        fn wrong() -> Vec<PrerenderUrl> {
            vec![
                PrerenderUrl::new("/notes/a").modified("2026-12-01"),
                PrerenderUrl::new("/notes/b").modified("01/12/2026"),
            ]
        }
        for (name, generated) in [
            ("dated-wrong", &WITH_ORIGIN),
            ("dated-wrong-no-origin", &GENERATED),
        ] {
            let dir = out_dir(name);
            let why = crate::App::new(generated)
                .page(crate::Page::at("/notes/{slug}", note_or_c).prerender_each_dated(wrong))
                .write_prerendered(&dir)
                .unwrap_err();
            assert!(why.starts_with("/notes/b: the page at /notes/{slug} lists this URL in .prerender_each_dated(…) with .modified(…), and \"01/12/2026\" is not a date for <lastmod>"), "{why}");
            assert!(!dir.join("sitemap.xml").exists() && !dir.join("notes/b.html").exists());
        }
        // The build's date is not written for anything: a site that gives no date has the sitemap of before
        let plain = out_dir("dated-none");
        assert_eq!(
            crate::App::new(&WITH_ORIGIN)
                .page(
                    crate::Page::at("/notes/{slug}", note_or_c)
                        .prerender_each_dated(|| vec!["/notes/a".into()])
                )
                .write_prerendered(&plain),
            Ok(1)
        );
        assert_eq!(
            std::fs::read_to_string(plain.join("sitemap.xml")).unwrap(),
            hermet_syntax::sitemap_xml(&["https://example.com/notes/a".to_string()])
        );

        // write_sitemap_dated, for a render program that writes its pages one by one
        let own = out_dir("dated-own");
        write_sitemap_dated(
            &own,
            &WITH_ORIGIN,
            &[
                PrerenderUrl::new("/guide/a/").modified("2026-12-01T00:30:00Z"),
                PrerenderUrl::new("/guide/b/"),
            ],
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(own.join("sitemap.xml")).unwrap(),
            dated_xml(&[
                ("https://example.com/guide/a/", Some("2026-12-01T00:30:00Z")),
                ("https://example.com/guide/b/", None)
            ])
        );
        let refused = out_dir("dated-own-wrong");
        for generated in [&WITH_ORIGIN, &GENERATED] {
            let why = write_sitemap_dated(
                &refused,
                generated,
                &[PrerenderUrl::new("/guide/a/").modified("yesterday")],
            )
            .unwrap_err();
            assert!(
                why.starts_with(
                    "sitemap.xml: /guide/a/: \"yesterday\" is not a date for <lastmod>"
                ),
                "{why}"
            );
        }
        assert!(!refused.join("sitemap.xml").exists());
        // write_sitemap keeps its signature: what a site wrote for it compiles as before (&[] and .into() name &str)
        let before = out_dir("dated-own-before");
        write_sitemap(&before, &WITH_ORIGIN, &[]).unwrap();
        assert!(!before.join("sitemap.xml").exists());
        write_sitemap(&before, &WITH_ORIGIN, &["/a".into(), "/b"]).unwrap();
        assert_eq!(
            std::fs::read_to_string(before.join("sitemap.xml")).unwrap(),
            hermet_syntax::sitemap_xml(&[
                "https://example.com/a".to_string(),
                "https://example.com/b".to_string()
            ])
        );
        assert!(!before.join("sitemap-1.xml").exists());
    }

    /// More URLs than one sitemap file holds (#383): sitemap.xml is a sitemap index naming sitemap-1.xml and
    /// sitemap-2.xml, which hold every URL once, in the order given. Within the limit, sitemap.xml is the one file of
    /// before. A file of the sitemap already in the output folder, or a route at its URL, stops it
    #[test]
    fn above_50000_urls_the_sitemap_is_an_index_of_numbered_files() {
        const MAX: usize = hermet_syntax::SITEMAP_MAX_URLS;
        let all: Vec<String> = (1..=MAX + 1).map(|i| format!("/p/{i}")).collect();
        let all: Vec<&str> = all.iter().map(String::as_str).collect();
        let urls = |range: std::ops::Range<usize>| {
            all[range]
                .iter()
                .map(|path| format!("https://example.com{path}"))
                .collect::<Vec<_>>()
        };
        let read =
            |dir: &std::path::Path, file: &str| std::fs::read_to_string(dir.join(file)).unwrap();
        let files_in = |dir: &std::path::Path| {
            let mut names: Vec<String> = std::fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".xml"))
                .collect();
            names.sort();
            names
        };
        let index = hermet_syntax::sitemap_index_xml(&[
            "https://example.com/sitemap-1.xml".to_string(),
            "https://example.com/sitemap-2.xml".to_string(),
        ]);
        // Exactly 50,000: the one sitemap.xml of before, and no numbered file
        let at = out_dir("sitemap-at-limit");
        write_sitemap(&at, &WITH_ORIGIN, &all[..MAX]).unwrap();
        assert_eq!(
            read(&at, "sitemap.xml"),
            hermet_syntax::sitemap_xml(&urls(0..MAX))
        );
        assert_eq!(files_in(&at), ["sitemap.xml"]);
        // One more: the index, and the files it names
        let over = out_dir("sitemap-over");
        write_sitemap(&over, &WITH_ORIGIN, &all).unwrap();
        assert_eq!(read(&over, "sitemap.xml"), index);
        assert_eq!(
            read(&over, "sitemap-1.xml"),
            hermet_syntax::sitemap_xml(&urls(0..MAX))
        );
        assert_eq!(
            read(&over, "sitemap-2.xml"),
            hermet_syntax::sitemap_xml(&urls(MAX..MAX + 1))
        );
        assert_eq!(
            files_in(&over),
            ["sitemap-1.xml", "sitemap-2.xml", "sitemap.xml"]
        );
        // Without a public origin, nothing, as before
        let plain = out_dir("sitemap-over-no-origin");
        write_sitemap(&plain, &GENERATED, &all).unwrap();
        assert!(files_in(&plain).is_empty());
        // A numbered file already in the output folder: nothing is written. Within the limit, such a file is not the sitemap's
        let taken = out_dir("sitemap-part-taken");
        std::fs::write(taken.join("sitemap-2.xml"), "x").unwrap();
        let why = write_sitemap(&taken, &WITH_ORIGIN, &all).unwrap_err();
        assert!(
            why.starts_with("sitemap-2.xml is already in the output folder")
                && why.contains("sitemap-1.xml to sitemap-2.xml"),
            "{why}"
        );
        assert_eq!(files_in(&taken), ["sitemap-2.xml"]);
        write_sitemap(&taken, &WITH_ORIGIN, &["/a"]).unwrap();
        assert_eq!(
            (read(&taken, "sitemap-2.xml"), read(&taken, "sitemap.xml")),
            (
                "x".to_string(),
                hermet_syntax::sitemap_xml(&["https://example.com/a".to_string()])
            )
        );
        // App::write_prerendered writes the same files (app_above_50000_urls_writes_the_sitemap_index, ignored for its
        // time). A route written exactly at the URL of a numbered file would be replaced by it: stopped, as at
        // /sitemap.xml. One with a {param} that accepts the URL is not
        async fn feed(_ctx: crate::context::SharedApiGet) -> crate::Result<Option<crate::Text>> {
            Ok(None)
        }
        async fn any() -> crate::Result<Option<Doc>> {
            Ok(Some(Doc(
                "<!doctype html><html><head></head><body>any</body></html>",
            )))
        }
        let files = sitemap_files(
            "https://example.com",
            &urls(0..MAX + 1)
                .into_iter()
                .map(|url| (url, None))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let app = || {
            crate::App::new(&WITH_ORIGIN)
                .page(crate::Page::at("/", home).prerender())
                .page(crate::Page::at("/{slug}", any).until_deploy())
        };
        assert_eq!(app().sitemap_parts_routed(&files), Ok(()));
        let why = app()
            .api(
                crate::Api::get(crate::shared("/sitemap-2.xml"), feed)
                    .cache(crate::Cache::Ttl(3600)),
            )
            .sitemap_parts_routed(&files)
            .unwrap_err();
        assert!(
            why.starts_with("/sitemap-2.xml: ")
                && why.contains("sitemap-1.xml to sitemap-2.xml")
                && why.contains("the GET API at /sitemap-2.xml answers /sitemap-2.xml")
                && why.contains("App::own_sitemap()"),
            "{why}"
        );
        // Within the limit, sitemap-2.xml is not the sitemap's, and the route stays
        let one = sitemap_files(
            "https://example.com",
            &[("https://example.com/".to_string(), None)],
        )
        .unwrap();
        let routed = out_dir("sitemap-part-routed");
        let site = app().api(
            crate::Api::get(crate::shared("/sitemap-2.xml"), feed).cache(crate::Cache::Ttl(3600)),
        );
        assert_eq!(site.sitemap_parts_routed(&one), Ok(()));
        assert_eq!(site.write_prerendered(&routed), Ok(1));
        assert_eq!(files_in(&routed), ["sitemap.xml"]);
        for dir in [at, over, plain, taken, routed] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// App::write_prerendered with 50,001 generated pages writes the index and the files it names, and a route at the
    /// URL of a numbered file stops it. Ignored: writing the pages takes minutes. Run it with
    /// `cargo test -p hermet --lib -- --ignored app_above_50000_urls`
    #[test]
    #[ignore = "writes 50,001 pages twice: minutes"]
    fn app_above_50000_urls_writes_the_sitemap_index() {
        const MAX: usize = hermet_syntax::SITEMAP_MAX_URLS;
        fn paths() -> Vec<String> {
            (1..=MAX + 1).map(|i| format!("/p/{i}")).collect()
        }
        async fn page() -> crate::Result<Option<Doc>> {
            Ok(Some(Doc(
                "<!doctype html><html><head></head><body>p</body></html>",
            )))
        }
        async fn feed(_ctx: crate::context::SharedApiGet) -> crate::Result<Option<crate::Text>> {
            Ok(None)
        }
        let urls: Vec<String> = paths()
            .iter()
            .map(|path| format!("https://example.com{path}"))
            .collect();
        let read =
            |dir: &std::path::Path, file: &str| std::fs::read_to_string(dir.join(file)).unwrap();
        let app = || {
            crate::App::new(&WITH_ORIGIN)
                .page(crate::Page::at("/p/{n}", page).prerender_each(paths))
        };
        let out = out_dir("sitemap-over-app");
        assert_eq!(app().write_prerendered(&out), Ok(MAX + 1));
        assert_eq!(
            read(&out, "sitemap.xml"),
            hermet_syntax::sitemap_index_xml(&[
                "https://example.com/sitemap-1.xml".to_string(),
                "https://example.com/sitemap-2.xml".to_string()
            ])
        );
        assert_eq!(
            read(&out, "sitemap-1.xml"),
            hermet_syntax::sitemap_xml(&urls[..MAX])
        );
        assert_eq!(
            read(&out, "sitemap-2.xml"),
            hermet_syntax::sitemap_xml(&urls[MAX..])
        );
        assert!(!out.join("sitemap-3.xml").exists());
        let routed = out_dir("sitemap-over-app-route");
        let why = app()
            .api(
                crate::Api::get(crate::shared("/sitemap-2.xml"), feed)
                    .cache(crate::Cache::Ttl(3600)),
            )
            .write_prerendered(&routed)
            .unwrap_err();
        assert!(why.starts_with("/sitemap-2.xml: "), "{why}");
        assert!(!routed.join("sitemap.xml").exists() && !routed.join("sitemap-1.xml").exists());
        for dir in [out, routed] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// With a public origin: every generated page names its canonical URL (its own address, as it is served), and
    /// sitemap.xml lists the pages whose canonical URL is their own. Page::canonical names another URL, or none.
    #[test]
    fn with_a_public_origin_pages_get_a_canonical_url_and_the_sitemap_lists_them() {
        let out = out_dir("origin");
        let app = crate::App::new(&WITH_ORIGIN)
            .page(
                crate::Page::at("/notes/{slug}", note)
                    .prerender_each(|| vec!["/notes/a/".into(), "/notes/b".into()]),
            )
            .page(crate::Page::at("/", home).prerender())
            .page(
                crate::Page::at("/copy", home)
                    .prerender()
                    .canonical(|_| crate::Url::local("/")),
            )
            .page(
                crate::Page::at("/reprint", home)
                    .prerender()
                    .canonical(|_| crate::Url::https("https://first.example/post?a=1&b=2")),
            )
            .page(
                crate::Page::at("/unlisted", home)
                    .prerender()
                    .canonical(|_| None),
            )
            .page(crate::Page::at("/live", home).until_deploy());
        assert_eq!(app.write_prerendered(&out), Ok(6));
        let page_in =
            |dir: &std::path::Path, file: &str| std::fs::read_to_string(dir.join(file)).unwrap();
        let page = |file: &str| page_in(&out, file);
        let head = |href: &str| format!("<head><link rel=\"canonical\" href=\"{href}\"></head>");
        // The address as it is served: /notes/a/ is a folder, /notes/b is not
        assert!(page("notes/a/index.html").contains(&head("https://example.com/notes/a/")));
        assert!(page("notes/b.html").contains(&head("https://example.com/notes/b")));
        assert_eq!(page("index.html"), "<!doctype html><html><head><link rel=\"canonical\" href=\"https://example.com/\"></head><body>home</body></html>\n");
        // Named by the page: another page of the site (written with the origin), another site, none
        assert!(page("copy.html").contains(&head("https://example.com/")));
        assert!(page("reprint.html").contains(&head("https://first.example/post?a=1&amp;b=2")));
        assert!(page("unlisted.html").contains("<head></head>"));
        // The sitemap: only the pages whose canonical URL is their own address, in the manifest's order
        assert_eq!(
            page("sitemap.xml"),
            hermet_syntax::sitemap_xml(&[
                "https://example.com/notes/a/".to_string(),
                "https://example.com/notes/b".to_string(),
                "https://example.com/".to_string()
            ])
        );
        // Without a public origin: no canonical URL (whatever Page::canonical says) and no sitemap
        let plain = out_dir("no-origin");
        let app = crate::App::new(&GENERATED).page(
            crate::Page::at("/", home)
                .prerender()
                .canonical(|_| crate::Url::https("https://first.example/")),
        );
        assert_eq!(app.write_prerendered(&plain), Ok(1));
        assert_eq!(
            std::fs::read_to_string(plain.join("index.html")).unwrap(),
            "<!doctype html><html><head></head><body>home</body></html>\n"
        );
        assert!(!plain.join("sitemap.xml").exists());
        // A page that writes rel="canonical" itself stops when the site declares its origin (two would be named)
        async fn own() -> crate::Result<Doc> {
            Ok(Doc("<!doctype html><html><head><link rel=\"canonical\" href=\"https://example.com/own\"></head><body>own</body></html>"))
        }
        let twice = out_dir("twice");
        let why = crate::App::new(&WITH_ORIGIN)
            .page(crate::Page::at("/own", own).prerender())
            .write_prerendered(&twice)
            .unwrap_err();
        assert!(
            why.starts_with("/own: the page already has <link rel=\"canonical\">"),
            "{why}"
        );
        // A page generated at /sitemap.xml and the sitemap cannot both be written
        let taken = out_dir("taken");
        std::fs::write(taken.join("sitemap.xml"), "x").unwrap();
        assert!(write_sitemap(&taken, &WITH_ORIGIN, &["/"])
            .unwrap_err()
            .contains("sitemap.xml is already in the output folder"));
        // The one-page form: the canonical URL is the page's own address, and the program lists its pages for the sitemap
        let single = out_dir("single");
        write_prerendered(
            &single,
            &WITH_ORIGIN,
            "/about",
            &Doc("<!doctype html><html><head></head><body>b</body></html>"),
        )
        .unwrap();
        write_sitemap(&single, &WITH_ORIGIN, &["/about"]).unwrap();
        assert!(std::fs::read_to_string(single.join("about.html"))
            .unwrap()
            .contains(&head("https://example.com/about")));
        assert_eq!(
            std::fs::read_to_string(single.join("sitemap.xml")).unwrap(),
            hermet_syntax::sitemap_xml(&["https://example.com/about".to_string()])
        );
        write_sitemap(&single, &GENERATED, &["/about"]).unwrap();
        // A path is read as write_prerendered reads it: one without the leading / is refused, not joined to the host name
        assert!(write_sitemap(&single, &WITH_ORIGIN, &["/about", "about"])
            .unwrap_err()
            .starts_with("sitemap.xml: \"about\" does not start with /"));
        // A route that answers /sitemap.xml would be replaced by the generated file: stopped, unless the site says its sitemap is its own
        async fn feed(_ctx: crate::context::SharedApiGet) -> crate::Result<Option<crate::Text>> {
            Ok(None)
        }
        let hybrid = || {
            crate::App::new(&WITH_ORIGIN)
                .page(crate::Page::at("/", home).prerender())
                .api(
                    crate::Api::get(crate::shared("/sitemap.xml"), feed)
                        .cache(crate::Cache::Ttl(3600)),
                )
        };
        let both = out_dir("both");
        let why = hybrid().write_prerendered(&both).unwrap_err();
        assert!(
            why.starts_with("/sitemap.xml: ")
                && why.contains("the GET API at /sitemap.xml answers that URL")
                && why.contains("App::own_sitemap()"),
            "{why}"
        );
        assert!(!both.join("sitemap.xml").exists());
        let own_dir = out_dir("own-sitemap");
        assert_eq!(hybrid().own_sitemap().write_prerendered(&own_dir), Ok(1));
        assert!(
            !own_dir.join("sitemap.xml").exists()
                && page_in(&own_dir, "index.html")
                    .contains("rel=\"canonical\" href=\"https://example.com/\"")
        );
        // A route with a {param} that also accepts /sitemap.xml is not a second sitemap (Issue #74): a generated page at
        // the top level, and a page the Worker renders there beside a generated /. The sitemap is written
        async fn any() -> crate::Result<Option<Doc>> {
            Ok(Some(Doc(
                "<!doctype html><html><head></head><body>any</body></html>",
            )))
        }
        let top = out_dir("top-param");
        assert_eq!(
            crate::App::new(&WITH_ORIGIN)
                .page(crate::Page::at("/{slug}", any).prerender_each(|| vec!["/a".into()]))
                .write_prerendered(&top),
            Ok(1)
        );
        assert_eq!(
            page_in(&top, "sitemap.xml"),
            hermet_syntax::sitemap_xml(&["https://example.com/a".to_string()])
        );
        let beside = out_dir("beside-param");
        let app = crate::App::new(&WITH_ORIGIN)
            .page(crate::Page::at("/", home).prerender())
            .page(crate::Page::at("/{slug}", any).until_deploy());
        assert_eq!(app.write_prerendered(&beside), Ok(1));
        assert_eq!(
            page_in(&beside, "sitemap.xml"),
            hermet_syntax::sitemap_xml(&["https://example.com/".to_string()])
        );
        // The origin passed by static generation wins; passed empty (the mode declares none), the package's own is not used
        assert_eq!(
            origin_from(Some("https://other.example".into()), &WITH_ORIGIN).as_deref(),
            Some("https://other.example")
        );
        assert_eq!(origin_from(Some(String::new()), &WITH_ORIGIN), None);
        assert_eq!(
            origin_from(None, &WITH_ORIGIN).as_deref(),
            Some("https://example.com")
        );
        assert_eq!(origin_from(None, &GENERATED), None);
        for dir in [out, plain, twice, taken, single, both, own_dir] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// What stops the generation, each with the URL and the page's path in the reason
    #[test]
    fn a_page_that_cannot_be_written_stops_with_the_reason() {
        async fn fails() -> crate::Result<Option<Note>> {
            Err(worker::Error::RustError("no such data".into()))
        }
        async fn waits() -> crate::Result<Option<Note>> {
            std::future::pending::<()>().await;
            Ok(None)
        }
        let stopped = |name: &str, app: crate::App| {
            let out = out_dir(name);
            let why = app.write_prerendered(&out).unwrap_err();
            let _ = std::fs::remove_dir_all(&out);
            why
        };
        // A URL in the list that the page's path does not match: the Gate would never route it to this page
        let why = stopped(
            "mismatch",
            crate::App::new(&GENERATED).page(
                crate::Page::at("/notes/{slug}", note).prerender_each(|| vec!["/note/a".into()]),
            ),
        );
        assert!(
            why.starts_with("/note/a: the page at /notes/{slug} lists this URL")
                && why.contains("does not match the page's path"),
            "{why}"
        );
        let why = stopped(
            "deeper",
            crate::App::new(&GENERATED).page(
                crate::Page::at("/notes/{slug}", note).prerender_each(|| vec!["/notes/a/b".into()]),
            ),
        );
        assert!(why.contains("does not match"), "{why}");
        // The page's own load says 404 for a URL its list names
        let why = stopped(
            "load-none",
            crate::App::new(&GENERATED).page(
                crate::Page::at("/notes/{slug}", note).prerender_each(|| vec!["/notes/zzz".into()]),
            ),
        );
        assert!(
            why.starts_with("/notes/zzz: the load of the page at /notes/{slug} returned None"),
            "{why}"
        );
        let why = stopped(
            "error",
            crate::App::new(&GENERATED).page(
                crate::Page::at("/notes/{slug}", fails).prerender_each(|| vec!["/notes/a".into()]),
            ),
        );
        assert!(
            why.contains("failed") && why.contains("no such data"),
            "{why}"
        );
        // A URL that cannot stand in a srcset stops the generation, with the page and the URL (#242)
        async fn srcset() -> crate::Result<Option<Note>> {
            crate::SrcsetUrl::new(crate::Url::local("/img/a,b.png").unwrap())?;
            unreachable!("the URL has a comma")
        }
        let why = stopped(
            "srcset",
            crate::App::new(&GENERATED).page(
                crate::Page::at("/notes/{slug}", srcset).prerender_each(|| vec!["/notes/a".into()]),
            ),
        );
        assert!(
            why.starts_with("/notes/a: ")
                && why.contains("SrcsetUrl::new: the URL \"/img/a,b.png\""),
            "{why}"
        );
        // A load that waits for something: nothing can be waited for at build time
        let why = stopped(
            "waits",
            crate::App::new(&GENERATED).page(
                crate::Page::at("/notes/{slug}", waits).prerender_each(|| vec!["/notes/a".into()]),
            ),
        );
        assert!(why.contains("did not finish at once"), "{why}");
        // A load that panics (as one that reaches the Worker runtime does): a reason with the URL, not a panic of the program
        async fn panics() -> crate::Result<Option<Note>> {
            panic!("no runtime here")
        }
        let why = stopped(
            "panics",
            crate::App::new(&GENERATED).page(
                crate::Page::at("/notes/{slug}", panics).prerender_each(|| vec!["/notes/a".into()]),
            ),
        );
        assert!(
            why.starts_with(
                "/notes/a: the load of the page at /notes/{slug} panicked: no runtime here"
            ),
            "{why}"
        );
        // A URL of the list that the Gate answers with another route. The fixed page wins over /notes/{slug} for
        // /notes/search, so the generated note would be served in place of the search page
        let listed = || {
            crate::Page::at("/notes/{slug}", note)
                .prerender_each(|| vec!["/notes/a".into(), "/notes/search".into()])
        };
        let why = stopped(
            "other-page",
            crate::App::new(&GENERATED)
                .page(listed())
                .page(crate::Page::at("/notes/search", home).until_deploy()),
        );
        assert!(
            why.starts_with("/notes/search: the page at /notes/{slug} lists this URL")
                && why.contains("the page at /notes/search answers it"),
            "{why}"
        );
        // The same whichever is registered first, and for the other kinds of GET route
        let why = stopped(
            "other-first",
            crate::App::new(&GENERATED)
                .page(crate::Page::at("/notes/search", home).until_deploy())
                .page(listed()),
        );
        assert!(
            why.contains("the page at /notes/search answers it"),
            "{why}"
        );
        async fn text(_ctx: crate::context::BundledApiGet) -> crate::Result<Option<crate::Text>> {
            Ok(Some(crate::Text::plain("x")))
        }
        let why = stopped(
            "other-text",
            crate::App::new(&GENERATED)
                .page(listed())
                .api(crate::Api::get(crate::bundled("/notes/search"), text).until_deploy()),
        );
        assert!(
            why.contains("the GET API at /notes/search answers it"),
            "{why}"
        );
        // Without the overlapping URL in the list, both live side by side
        let out = out_dir("beside");
        let app = crate::App::new(&GENERATED)
            .page(crate::Page::at("/notes/{slug}", note).prerender_each(|| vec!["/notes/a".into()]))
            .page(crate::Page::at("/notes/search", home).until_deploy());
        assert_eq!(app.write_prerendered(&out), Ok(1));
        let _ = std::fs::remove_dir_all(&out);
        // The pages before the one that stops are already in the temporary folder; static generation applies nothing when the program fails
        let out = out_dir("partial");
        let app = crate::App::new(&GENERATED).page(
            crate::Page::at("/notes/{slug}", note)
                .prerender_each(|| vec!["/notes/a".into(), "/notes/zzz".into()]),
        );
        assert!(app.write_prerendered(&out).is_err() && out.join("notes/a.html").is_file());
        let _ = std::fs::remove_dir_all(&out);
    }

    /// .prerender() is the page's own path; .prerender_each(paths) names the URLs, also for a path without a {param}
    /// (the only way to write it as a folder: a path given to Page::at cannot end with /).
    #[test]
    fn a_fixed_path_is_generated_without_a_list_or_with_one() {
        let out = out_dir("fixed");
        let app = crate::App::new(&GENERATED)
            .page(crate::Page::at("/about", home).prerender())
            .page(crate::Page::at("/terms", home).prerender_each(|| vec!["/terms/".into()]))
            .page(crate::Page::at("/both", home).prerender_each(|| vec!["/both".into()]));
        assert_eq!(app.write_prerendered(&out), Ok(3));
        assert!(out.join("about.html").is_file() && !out.join("about").exists());
        assert!(out.join("terms/index.html").is_file() && !out.join("terms.html").exists());
        assert!(out.join("both.html").is_file());
        let _ = std::fs::remove_dir_all(&out);
        // The messages name the method the manifest used
        async fn gone() -> crate::Result<Option<Doc>> {
            Ok(None)
        }
        let out = out_dir("fixed-none");
        let why = crate::App::new(&GENERATED)
            .page(crate::Page::at("/about", gone).prerender())
            .write_prerendered(&out)
            .unwrap_err();
        assert_eq!(why, "/about: the load of the page at /about returned None (a 404), and the page is generated at this URL with .prerender()");
        let _ = std::fs::remove_dir_all(&out);
    }

    /// A path with a {param} is many pages: .prerender() cannot know which exist, and says what to write.
    #[test]
    fn prerender_without_a_list_is_refused_for_a_path_with_a_param() {
        let why = std::panic::catch_unwind(|| {
            crate::App::new(&GENERATED).page(crate::Page::at("/notes/{slug}", note).prerender())
        })
        .err()
        .expect("the manifest stops");
        let why = panic_text(&why);
        assert!(
            why.starts_with("page /notes/{slug} cannot be generated with .prerender()")
                && why.contains(".prerender_each(paths)"),
            "{why}"
        );
        // With the list, the same page is accepted
        let _ = crate::App::new(&GENERATED).page(
            crate::Page::at("/notes/{slug}", note).prerender_each(|| vec!["/notes/a".into()]),
        );
    }

    /// A view that is a fragment, for a page in a layout
    struct Part(&'static str);
    impl crate::Islands for Part {}
    impl crate::Template for Part {
        fn __hermet_render(&self, out: &mut String) {
            out.push_str(self.0);
        }
    }
    /// The layout's document
    struct Frame(String);
    impl crate::Islands for Frame {}
    impl crate::DocumentTemplate for Frame {}
    impl crate::Template for Frame {
        fn __hermet_render(&self, out: &mut String) {
            out.push_str(&self.0);
        }
    }
    fn frame(main: crate::PageMain<Part>) -> Frame {
        Frame(format!("<!doctype html><html><head></head><body><header>frame</header><main>{}</main></body></html>", main.into_markup().0.into_html()))
    }
    async fn part() -> crate::Result<Part> {
        Ok(Part("<p>part</p>"))
    }

    /// Page::at(pattern, load).layout(f): the page is written in the layout, whichever way its cache is chosen, and it is
    /// not one of the generated pages the Worker keeps. The same page as a PageBody is one, and the render program says so.
    #[test]
    fn a_page_in_a_layout_is_generated_from_page_at() {
        let out = out_dir("layout");
        let app = crate::App::new(&GENERATED)
            .page(crate::Page::at("/about", part).layout(frame).prerender())
            .page(
                crate::Page::at("/terms", part)
                    .layout(frame)
                    .prerender_each(|| vec!["/terms/".into()]),
            )
            .page(crate::Page::at("/live", part).layout(frame).until_deploy())
            .page(
                crate::Page::at("/timed", part)
                    .layout(frame)
                    .cache(crate::Cache::None),
            );
        assert_eq!(app.write_prerendered(&out), Ok(2));
        let page = "<!doctype html><html><head></head><body><header>frame</header><main><p>part</p></main></body></html>\n";
        assert_eq!(
            std::fs::read_to_string(out.join("about.html")).unwrap(),
            page
        );
        assert_eq!(
            std::fs::read_to_string(out.join("terms/index.html")).unwrap(),
            page
        );
        assert!(!out.join("live.html").exists() && !out.join("timed.html").exists());
        assert_eq!(app.generated_pages_kept(), Vec::<String>::new());
        let _ = std::fs::remove_dir_all(&out);

        // The same page as a PageBody: written the same, and named as kept in the Worker. One rendered on request is not
        let out = out_dir("layout-body");
        let app = crate::App::new(&GENERATED)
            .page(
                crate::Page::at(
                    "/about",
                    crate::PageBody::bundled(part_option).layout(frame),
                )
                .prerender(),
            )
            .page(
                crate::Page::at("/live", crate::PageBody::bundled(part_option).layout(frame))
                    .until_deploy(),
            );
        assert_eq!(app.write_prerendered(&out), Ok(1));
        assert_eq!(
            std::fs::read_to_string(out.join("about.html")).unwrap(),
            page
        );
        assert_eq!(app.generated_pages_kept(), ["/about"]);
        let warning = kept_warning("/about");
        assert!(
            warning.starts_with("warning: page /about is generated at build time")
                && warning.contains("Page::at(\"/about\", load).layout(f)"),
            "{warning}"
        );
        let _ = std::fs::remove_dir_all(&out);
    }
    async fn part_option(_ctx: crate::context::BundledPage) -> crate::Result<Option<Part>> {
        Ok(Some(Part("<p>part</p>")))
    }

    /// A Server Island that only the layout has: the page in it is refused for .prerender(), with .layout on Page::at as
    /// with a PageBody. The Islands are counted from the view and from the layout.
    #[test]
    fn a_layout_with_a_server_island_refuses_prerender() {
        struct FrameWithIsland;
        impl crate::Islands for FrameWithIsland {
            const PLACEHOLDER_NAMES: &'static [&'static str] = &["who"];
            fn wire<K: crate::IslandWiring>(islands: &mut crate::IslandRegistry<K>) {
                islands.add("who", |_ctx: crate::context::ServerIsland| async {
                    Ok(crate::Markup::wired(&Part("who")))
                });
            }
        }
        impl crate::DocumentTemplate for FrameWithIsland {}
        impl crate::Template for FrameWithIsland {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str("<!doctype html><html><head></head><body><div data-island=\"who\"></div></body></html>");
            }
        }
        fn frame_with_island(_main: crate::PageMain<Part>) -> FrameWithIsland {
            FrameWithIsland
        }
        let why = std::panic::catch_unwind(|| {
            crate::App::new(&GENERATED).page(
                crate::Page::at("/about", part)
                    .layout(frame_with_island)
                    .prerender(),
            )
        })
        .err()
        .expect("the manifest stops");
        let why = panic_text(&why);
        assert!(
            why.starts_with("page /about cannot be prerendered: it has 1 Server Island(s)"),
            "{why}"
        );
        // Rendered on request, the same page is accepted
        let _ = crate::App::new(&GENERATED).page(
            crate::Page::at("/about", part)
                .layout(frame_with_island)
                .until_deploy(),
        );
    }

    #[test]
    fn refuses_request_time_features() {
        assert_eq!(
            prerender_refusal("/guide/{a}", 0, false, false, false, false),
            None
        );
        let island = prerender_refusal("/p", 1, false, false, false, false).unwrap();
        assert!(island.contains("1 Server Island(s)"), "{island}");
        let only = prerender_refusal("/p", 0, true, false, false, false).unwrap();
        assert!(only.contains("only_for"), "{only}");
        assert!(
            prerender_refusal("/p", 0, false, false, true, false)
                .unwrap()
                .contains("only_for"),
            "per-member-type Shared Renderer"
        );
        assert!(prerender_refusal("/p", 0, false, false, false, true)
            .unwrap()
            .contains("redirect_with"));
        let access = prerender_refusal("/p", 0, false, true, false, false).unwrap();
        assert!(
            access.contains("cloudflare_access") && !access.contains("only_for"),
            "{access}"
        );
        let all = prerender_refusal("/p", 2, true, false, false, true).unwrap();
        assert!(
            all.contains("2 Server Island(s)")
                && all.contains("only_for")
                && all.contains("redirect_with"),
            "{all}"
        );
    }

    #[test]
    fn prerender_writer_batches_headers_scripts_and_deduplicates_assets() {
        const PAGES: usize = 400;
        static ASSETS: [(&str, &str); 4] = [
            ("/assets/app.1111111111111111.js", "console.log('app');"),
            ("/assets/chart.2222222222222222.js", "console.log('chart');"),
            ("/assets/site.3333333333333333.css", "body { color: #111; }"),
            (
                "/assets/search.4444444444444444.js",
                "export const ok = true;",
            ),
        ];
        static WITH_ASSETS: crate::Generated = crate::Generated {
            head: "",
            csp: "default-src 'none'",
            form_redirects: &[],
            fixed_files: &[],
            public_origin: None,
            base_path: "",
            page_styles: &[],
            page_scripts: &[],
            files: &ASSETS,
            html_key: "",
            websocket_classes: None,
            lazy_head: None,
        };
        fn paths() -> Vec<String> {
            (0..PAGES).map(|i| format!("/p/{i}/")).collect()
        }
        async fn page(ctx: crate::context::BundledPage) -> crate::Result<Option<Note>> {
            Ok(ctx.params().get("n").map(|n| Note(format!("page {n}"))))
        }

        // App::write_prerendered checks/writes each unique asset on disk once across all N pages (O(F), not O(N * F))
        let out = out_dir("session-scale");
        ASSET_DISK_CHECKS.with(|n| n.set(0));
        let app = crate::App::new(&WITH_ASSETS)
            .page(crate::Page::at("/p/{n}", page).prerender_each(paths));
        assert_eq!(app.write_prerendered(&out), Ok(PAGES));
        assert_eq!(
            ASSET_DISK_CHECKS.with(|n| n.get()),
            ASSETS.len(),
            "each unique asset should touch disk once per App::write_prerendered session"
        );

        for (path, body) in ASSETS {
            assert_eq!(
                std::fs::read_to_string(out.join(path.trim_start_matches('/'))).unwrap(),
                body
            );
        }
        assert_eq!(
            std::fs::read_to_string(out.join("p/0/index.html")).unwrap(),
            "<!doctype html><html><head></head><body><p>page 0</p></body></html>\n"
        );
        assert_eq!(
            std::fs::read_to_string(out.join(format!("p/{}/index.html", PAGES - 1))).unwrap(),
            format!(
                "<!doctype html><html><head></head><body><p>page {}</p></body></html>\n",
                PAGES - 1
            )
        );
        let headers = std::fs::read_to_string(out.join("_headers")).unwrap();
        let expected_urls: Vec<String> = (0..PAGES).map(|i| format!("/p/{i}/")).collect();
        let actual_urls: Vec<&str> = headers.lines().filter(|l| l.starts_with('/')).collect();
        assert_eq!(actual_urls, expected_urls);
        assert_eq!(
            headers
                .matches("content-security-policy: default-src 'none'")
                .count(),
            PAGES
        );
        let _ = std::fs::remove_dir_all(&out);

        // PrerenderWriter with scripts_list writes site scripts once and buffers per-page lines + _headers
        static SCRIPTS: [crate::ElementScript<'static>; 1] = [crate::ElementScript {
            elements: &["x-chart"],
            src: "/assets/chart.2222222222222222.js",
            integrity: "AAA=",
        }];
        static WITH_SCRIPTS: crate::Generated = crate::Generated {
            head: "",
            csp: "default-src 'none'",
            form_redirects: &[],
            fixed_files: &[],
            public_origin: None,
            base_path: "",
            page_styles: &[],
            page_scripts: &SCRIPTS,
            files: &ASSETS,
            html_key: "",
            websocket_classes: None,
            lazy_head: None,
        };
        let own_script = crate::ElementScript {
            elements: &["x-toc"],
            src: "/assets/hermet/markdown.5.js",
            integrity: "BBB=",
        };
        let session_out = out_dir("session-scripts");
        let list = session_out.join("page-scripts");
        ASSET_DISK_CHECKS.with(|n| n.set(0));
        let mut writer = PrerenderWriter::with_scripts_list(&session_out, Some(list.clone()));
        for i in 0..100 {
            let own = if i % 25 == 0 {
                std::slice::from_ref(&own_script)
            } else {
                &[]
            };
            writer
                .write_html(
                    &WITH_SCRIPTS,
                    own,
                    &format!("/s/{i}/"),
                    "<!doctype html><html><head></head><body>ok</body></html>",
                    None,
                )
                .unwrap();
        }
        writer.finish().unwrap();
        assert_eq!(ASSET_DISK_CHECKS.with(|n| n.get()), ASSETS.len());
        let expected_scripts = "/assets/chart.2222222222222222.js\tAAA=\tx-chart\n\
            page\ts/0/index.html\t/assets/hermet/markdown.5.js\tBBB=\tx-toc\n\
            page\ts/25/index.html\t/assets/hermet/markdown.5.js\tBBB=\tx-toc\n\
            page\ts/50/index.html\t/assets/hermet/markdown.5.js\tBBB=\tx-toc\n\
            page\ts/75/index.html\t/assets/hermet/markdown.5.js\tBBB=\tx-toc\n";
        assert_eq!(std::fs::read_to_string(&list).unwrap(), expected_scripts);
        let session_headers = std::fs::read_to_string(session_out.join("_headers")).unwrap();
        assert_eq!(
            session_headers
                .lines()
                .filter(|l| l.starts_with('/'))
                .count(),
            100
        );
        let _ = std::fs::remove_dir_all(&session_out);

        // Zero written pages creates neither out/_headers nor scripts_list
        let empty_out = out_dir("session-empty");
        let empty_list = empty_out.join("page-scripts");
        PrerenderWriter::with_scripts_list(&empty_out, Some(empty_list.clone()))
            .finish()
            .unwrap();
        assert!(!empty_out.join("_headers").exists());
        assert!(!empty_list.exists());
        let _ = std::fs::remove_dir_all(&empty_out);

        // Standalone write_prerendered appends _headers rules in order across many pages
        let standalone_out = out_dir("standalone-append");
        for i in 0..200 {
            write_prerendered(
                &standalone_out,
                &GENERATED,
                &format!("/solo/{i}"),
                &Doc("<!doctype html><html><head></head><body>s</body></html>"),
            )
            .unwrap();
        }
        let standalone_headers = std::fs::read_to_string(standalone_out.join("_headers")).unwrap();
        let expected_solo: Vec<String> = (0..200).map(|i| format!("/solo/{i}")).collect();
        assert_eq!(
            standalone_headers
                .lines()
                .filter(|l| l.starts_with('/'))
                .collect::<Vec<_>>(),
            expected_solo
        );
        let _ = std::fs::remove_dir_all(&standalone_out);
    }

    #[test]
    fn prerender_writer_detects_asset_conflicts_in_session_and_on_disk() {
        static FOLDER_A: crate::Generated = crate::Generated {
            head: "",
            csp: "default-src 'none'",
            form_redirects: &[],
            fixed_files: &[],
            public_origin: None,
            base_path: "",
            page_styles: &[],
            page_scripts: &[],
            files: &[("/assets/shared.js", "export const v = 1;")],
            html_key: "",
            websocket_classes: None,
            lazy_head: None,
        };
        static FOLDER_B: crate::Generated = crate::Generated {
            head: "",
            csp: "default-src 'none'",
            form_redirects: &[],
            fixed_files: &[],
            public_origin: None,
            base_path: "",
            page_styles: &[],
            page_scripts: &[],
            files: &[("/assets/shared.js", "export const v = 2;")],
            html_key: "",
            websocket_classes: None,
            lazy_head: None,
        };
        static FOLDER_B_NO_SLASH: crate::Generated = crate::Generated {
            head: "",
            csp: "default-src 'none'",
            form_redirects: &[],
            fixed_files: &[],
            public_origin: None,
            base_path: "",
            page_styles: &[],
            page_scripts: &[],
            files: &[("assets/shared.js", "export const v = 2;")],
            html_key: "",
            websocket_classes: None,
            lazy_head: None,
        };

        // Two folders/Generated values with conflicting bodies for the same asset path in one session
        let out = out_dir("conflict-session");
        let mut writer = PrerenderWriter::with_scripts_list(&out, None);
        writer
            .write_html(
                &FOLDER_A,
                &[],
                "/a/",
                "<!doctype html><html><head></head><body>a</body></html>",
                None,
            )
            .unwrap();
        let why = writer
            .write_html(
                &FOLDER_B,
                &[],
                "/b/",
                "<!doctype html><html><head></head><body>b</body></html>",
                None,
            )
            .unwrap_err();
        assert!(why.contains("another body"), "{why}");
        let why_no_slash = writer
            .write_html(
                &FOLDER_B_NO_SLASH,
                &[],
                "/b2/",
                "<!doctype html><html><head></head><body>b2</body></html>",
                None,
            )
            .unwrap_err();
        assert!(why_no_slash.contains("another body"), "{why_no_slash}");
        assert_eq!(
            std::fs::read_to_string(out.join("assets/shared.js")).unwrap(),
            "export const v = 1;"
        );
        let _ = std::fs::remove_dir_all(&out);

        // Pre-existing conflicting asset on disk stops App::write_prerendered with "another body"
        let on_disk = out_dir("conflict-disk");
        std::fs::create_dir_all(on_disk.join("assets")).unwrap();
        std::fs::write(
            on_disk.join("assets/shared.js"),
            "pre-existing different body",
        )
        .unwrap();
        let why = crate::App::new(&FOLDER_A)
            .page(crate::Page::at("/", home).prerender())
            .write_prerendered(&on_disk)
            .unwrap_err();
        assert!(why.contains("another body"), "{why}");
        assert_eq!(
            std::fs::read_to_string(on_disk.join("assets/shared.js")).unwrap(),
            "pre-existing different body"
        );
        let _ = std::fs::remove_dir_all(&on_disk);

        // Pre-existing identical asset on disk succeeds and only checks disk once across multiple pages
        let same_disk = out_dir("same-disk");
        std::fs::create_dir_all(same_disk.join("assets")).unwrap();
        std::fs::write(same_disk.join("assets/shared.js"), "export const v = 1;").unwrap();
        ASSET_DISK_CHECKS.with(|n| n.set(0));
        let app = crate::App::new(&FOLDER_A).page(
            crate::Page::at("/notes/{slug}", note)
                .prerender_each(|| vec!["/notes/a".into(), "/notes/b".into()]),
        );
        assert_eq!(app.write_prerendered(&same_disk), Ok(2));
        assert_eq!(ASSET_DISK_CHECKS.with(|n| n.get()), 1);
        let _ = std::fs::remove_dir_all(&same_disk);

        // Standalone write_html_with remains stateless and detects external disk changes between calls
        let solo = out_dir("conflict-standalone");
        write_html_with(
            &solo,
            &FOLDER_A,
            &[],
            "/x/",
            "<!doctype html><html><head></head><body>x</body></html>",
            None,
            None,
        )
        .unwrap();
        std::fs::write(solo.join("assets/shared.js"), "modified externally").unwrap();
        let why = write_html_with(
            &solo,
            &FOLDER_A,
            &[],
            "/y/",
            "<!doctype html><html><head></head><body>y</body></html>",
            None,
            None,
        )
        .unwrap_err();
        assert!(why.contains("another body"), "{why}");
        let _ = std::fs::remove_dir_all(&solo);
    }
}
