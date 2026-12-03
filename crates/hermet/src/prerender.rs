//! The rules of static generation (`Page::prerender`; plan 5.8, 6.1) that are tested natively.
//!
//! In production, Static Assets serves generated pages before the Gate. Neither the Gate nor the Renderer runs, so
//! nothing that runs per request (Server Islands, `only_for` checks, `redirect_with`, per-member-type Renderers) can be attached.

/// The document's closing tags. The Renderer cuts everything after the last `</body>` of the rendered page, and the Gate streams this after the Island fragments (D1).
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

/// Why `Page::prerender` is refused. `None` means the page can be generated.
pub fn prerender_refusal(pattern: &str, islands: usize, only_for: bool, per_member: bool, redirect: bool) -> Option<String> {
    let mut why = Vec::new();
    if islands > 0 {
        why.push(format!("it has {islands} Server Island(s)"));
    }
    if only_for || per_member {
        why.push("it has only_for (access is restricted)".to_string());
    }
    if redirect {
        why.push("it has redirect_with".to_string());
    }
    if why.is_empty() {
        return None;
    }
    Some(format!(
        "page {pattern} cannot be prerendered: {}. In production, generated pages are served by Static Assets and neither the Gate nor the Renderer runs, so nothing that runs per request can be attached",
        why.join(", ")
    ))
}

/// Renders a static generation page natively at build time (a program on the local machine, not Wasm) and writes it to `out`
/// (plan 5.8. As of 2026-11-22 this is being tried on one page of examples/guide. The shape is not settled yet).
/// - The HTML goes to the file derived from `path` (`<path>/index.html` if it ends with `/`, otherwise `<path>.html`)
/// - A rule for this URL is added to `out/_headers`. The headers are the ones the Gate adds to pages, except
///   `Cache-Control`: `public, max-age=0, must-revalidate`, since a generated page is the same for everyone
///
/// `out` is a temporary directory passed by static generation (`hermet build` / `hermet deploy`). It then runs the site build,
/// checks the finished HTML, and copies it into the public directory. `generated` is this package's `hermet::generated!()`.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_prerendered(out: &std::path::Path, generated: &crate::Generated, path: &str, page: &impl crate::Template) -> Result<(), String> {
    // Before the page is rendered: {hermet:head} in its template reads this
    crate::set_head(generated.head);
    write_html(out, generated, path, &page.to_html())
}

/// [`write_prerendered`] for HTML that is already rendered (a page's `load`, called by `App::write_prerendered`).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write_html(out: &std::path::Path, generated: &crate::Generated, path: &str, html: &str) -> Result<(), String> {
    use hermet_syntax::prerender::{format_rule, output_file};
    let file = out.join(output_file(path).map_err(|why| format!("generated URL {why}"))?);
    if file.exists() {
        return Err(format!("generated URL {path:?} is duplicated (URLs that differ only by a trailing / can map to the same file)"));
    }
    // Same shape as rendering in the Worker: run the Renderer checks (no Server Island placeholders, placement of {hermet:head}),
    // cut everything after the last </body>, and append the closing tags the Gate streams
    let body = hermet_syntax::check_rendered_html(html, &[], crate::head()).map_err(|why| format!("{path}: {why}"))?;
    let html = format!("{body}{TAIL}");
    let io = |e: std::io::Error| format!("cannot write {}: {e}", file.display());
    std::fs::create_dir_all(file.parent().unwrap_or(out)).map_err(io)?;
    std::fs::write(&file, html).map_err(io)?;
    // The same values, in the same order, as the headers the Gate adds to page responses (where runtime returns the
    // Renderer response), except Cache-Control: a generated page is the same for everyone
    let headers = [
        ("content-security-policy", generated.csp),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "strict-origin-when-cross-origin"),
        ("cache-control", GENERATED_CACHE_CONTROL),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()));
    let rules = out.join("_headers");
    let mut text = std::fs::read_to_string(&rules).unwrap_or_default();
    text.push_str(&format_rule(path, &headers));
    std::fs::write(&rules, text).map_err(|e| format!("cannot write {}: {e}", rules.display()))
}

/// The value of a future that is finished the first time it is asked, `None` if it is not. A page's `load` generated at
/// build time has nothing to wait for (no request, no storage, no timer): one that waits anyway cannot be run here.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn finished<T>(mut future: std::pin::Pin<Box<dyn std::future::Future<Output = T>>>) -> Option<T> {
    match future.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(value) => Some(value),
        std::task::Poll::Pending => None,
    }
}

/// The site's render program, as [`crate::render_main!`] writes it: the folder to write to is the first argument (static
/// generation in `hermet build` passes a temporary one), and every page the manifest declares with `.prerender(…)` is
/// written there. Exit code 0 when all are written, 1 with the reason when one is not, 2 without the argument. A panic of
/// the manifest or of a page's `load` is a reason too (exit code 1); Rust also prints its own line for the panic.
#[cfg(not(target_arch = "wasm32"))]
pub fn render_main(app: fn() -> crate::App) -> std::process::ExitCode {
    let Some(out) = std::env::args_os().nth(1) else {
        eprintln!("usage: render <output directory> (passed by static generation in hermet build)");
        return std::process::ExitCode::from(2);
    };
    // The manifest's own checks stop by panicking (they are written to stop a Worker at startup): a path that does not
    // parse, .prerender(…) on a page with Server Islands or only_for. Here that is a reason and exit code 1, like the rest
    let written = match std::panic::catch_unwind(app) {
        Ok(app) => app.write_prerendered(std::path::Path::new(&out)),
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

/// What a panic said (the message of `panic!`, `assert!`, `expect`).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn panic_text(panic: &Box<dyn std::any::Any + Send>) -> String {
    panic.downcast_ref::<String>().cloned().or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_else(|| "(no message)".to_string())
}

/// The whole of a site's render program (`src/bin/render.rs`): `hermet::render_main!(my_site::manifest::app);`.
///
/// The argument is the site's manifest function (`fn() -> App`). Natively, `main` writes every page declared with
/// `.prerender(…)` ([`render_main`]). The binary is also compiled when the Worker is built (wasm32), where it has nothing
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

#[cfg(test)]
mod tests {
    use super::*;

    struct Doc(&'static str);
    impl crate::Islands for Doc {}
    impl crate::Template for Doc {
        fn __hermet_render(&self, out: &mut String) {
            out.push_str(self.0);
        }
    }

    /// Native rendering: file names, how the document is closed (the Renderer cuts, the Gate streams), and the _headers rules
    #[test]
    fn writes_the_page_and_its_headers_like_the_worker() {
        let out = std::env::temp_dir().join(format!("hermet-write-prerendered-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        let generated = crate::Generated { head: "", csp: "default-src 'none'", form_redirects: &[], fixed_files: &[] };
        write_prerendered(&out, &generated, "/guide/a/", &Doc("<!doctype html><html><head></head><body><p>a</p>\n</body>\n</html>\n")).unwrap();
        write_prerendered(&out, &generated, "/about", &Doc("<!doctype html><html><head></head><body>b</body></html>")).unwrap();
        // Cut everything after the last </body> and append the closing tags the Gate streams (same as rendered in the Worker)
        assert_eq!(std::fs::read_to_string(out.join("guide/a/index.html")).unwrap(), "<!doctype html><html><head></head><body><p>a</p>\n</body></html>\n");
        assert_eq!(std::fs::read_to_string(out.join("about.html")).unwrap(), "<!doctype html><html><head></head><body>b</body></html>\n");
        // Cache-Control is not the Gate's private, no-store: the page is the same for everyone, and a browser may keep it
        let rule = "  content-security-policy: default-src 'none'\n  x-content-type-options: nosniff\n  referrer-policy: strict-origin-when-cross-origin\n  cache-control: public, max-age=0, must-revalidate\n";
        assert_eq!(std::fs::read_to_string(out.join("_headers")).unwrap(), format!("/guide/a/\n{rule}/about\n{rule}"));
        // Duplicate URLs, URLs that cannot be written, and Server Island placeholders stop without writing
        assert!(write_prerendered(&out, &generated, "/about", &Doc("x")).unwrap_err().contains("is duplicated"));
        assert!(write_prerendered(&out, &generated, "/assets/x", &Doc("x")).unwrap_err().contains("reserved by Hermet"));
        assert!(write_prerendered(&out, &generated, "/a b", &Doc("x")).is_err());
        let island = write_prerendered(&out, &generated, "/island", &Doc("<html><head></head><body><div data-island=\"cart\"></div></body></html>")).unwrap_err();
        assert!(island.contains("Server Island"), "{island}");
        assert!(!out.join("island.html").exists() && !out.join("assets").exists());
        let _ = std::fs::remove_dir_all(&out);
    }

    impl crate::DocumentTemplate for Doc {}
    struct Note(String);
    impl crate::Islands for Note {}
    impl crate::DocumentTemplate for Note {}
    impl crate::Template for Note {
        fn __hermet_render(&self, out: &mut String) {
            out.push_str(&format!("<!doctype html><html><head></head><body><p>{}</p></body></html>", self.0));
        }
    }

    static GENERATED: crate::Generated = crate::Generated { head: "", csp: "default-src 'none'", form_redirects: &[], fixed_files: &[] };

    fn out_dir(name: &str) -> std::path::PathBuf {
        let out = std::env::temp_dir().join(format!("hermet-manifest-prerender-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        out
    }

    async fn note(params: crate::RouteParams) -> crate::Result<Option<Note>> {
        // Only the notes the site has: another slug is a 404
        Ok(match params.get("slug") {
            Some(slug @ ("a" | "b")) => Some(Note(format!("note {slug}"))),
            _ => None,
        })
    }
    async fn home() -> crate::Result<Doc> {
        Ok(Doc("<!doctype html><html><head></head><body>home</body></html>"))
    }

    /// The manifest drives static generation: every URL of every page declared with .prerender(…) is written from that
    /// page's own load, called with the URL's route values. Pages without .prerender are not written.
    #[test]
    fn the_manifest_says_which_pages_are_written() {
        let out = out_dir("pages");
        let app = crate::App::new(&GENERATED)
            .page(crate::Page::at("/notes/{slug}", note).prerender(|| vec!["/notes/a/".into(), "/notes/b".into()]))
            .page(crate::Page::at("/", home).prerender(|| vec!["/".into()]))
            .page(crate::Page::at("/live", home).until_deploy());
        assert_eq!(app.write_prerendered(&out), Ok(3));
        // A trailing / is the same route, served as a folder
        assert_eq!(std::fs::read_to_string(out.join("notes/a/index.html")).unwrap(), "<!doctype html><html><head></head><body><p>note a</p></body></html>\n");
        assert_eq!(std::fs::read_to_string(out.join("notes/b.html")).unwrap(), "<!doctype html><html><head></head><body><p>note b</p></body></html>\n");
        assert_eq!(std::fs::read_to_string(out.join("index.html")).unwrap(), "<!doctype html><html><head></head><body>home</body></html>\n");
        assert!(!out.join("live.html").exists());
        let rules = std::fs::read_to_string(out.join("_headers")).unwrap();
        assert_eq!(rules.lines().filter(|l| l.starts_with('/')).collect::<Vec<_>>(), ["/notes/a/", "/notes/b", "/"]);
        assert_eq!(rules.matches("content-security-policy: default-src 'none'").count(), 3);
        // A manifest without a generated page writes nothing
        let none = out_dir("empty");
        assert_eq!(crate::App::new(&GENERATED).page(crate::Page::at("/live", home).until_deploy()).write_prerendered(&none), Ok(0));
        assert!(std::fs::read_dir(&none).unwrap().next().is_none());
        for dir in [out, none] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// What stops the generation, each with the URL and the page's path in the reason
    #[test]
    fn a_page_that_cannot_be_written_stops_with_the_reason() {
        async fn fails(_params: crate::RouteParams) -> crate::Result<Option<Note>> {
            Err(worker::Error::RustError("no such data".into()))
        }
        async fn waits(_params: crate::RouteParams) -> crate::Result<Option<Note>> {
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
        let why = stopped("mismatch", crate::App::new(&GENERATED).page(crate::Page::at("/notes/{slug}", note).prerender(|| vec!["/note/a".into()])));
        assert!(why.starts_with("/note/a: the page at /notes/{slug} lists this URL") && why.contains("does not match the page's path"), "{why}");
        let why = stopped("deeper", crate::App::new(&GENERATED).page(crate::Page::at("/notes/{slug}", note).prerender(|| vec!["/notes/a/b".into()])));
        assert!(why.contains("does not match"), "{why}");
        // The page's own load says 404 for a URL its list names
        let why = stopped("load-none", crate::App::new(&GENERATED).page(crate::Page::at("/notes/{slug}", note).prerender(|| vec!["/notes/zzz".into()])));
        assert!(why.starts_with("/notes/zzz: the load of the page at /notes/{slug} returned None"), "{why}");
        let why = stopped("error", crate::App::new(&GENERATED).page(crate::Page::at("/notes/{slug}", fails).prerender(|| vec!["/notes/a".into()])));
        assert!(why.contains("failed") && why.contains("no such data"), "{why}");
        // A load that waits for something: nothing can be waited for at build time
        let why = stopped("waits", crate::App::new(&GENERATED).page(crate::Page::at("/notes/{slug}", waits).prerender(|| vec!["/notes/a".into()])));
        assert!(why.contains("did not finish at once"), "{why}");
        // A load that panics (as one that reaches the Worker runtime does): a reason with the URL, not a panic of the program
        async fn panics(_params: crate::RouteParams) -> crate::Result<Option<Note>> {
            panic!("no runtime here")
        }
        let why = stopped("panics", crate::App::new(&GENERATED).page(crate::Page::at("/notes/{slug}", panics).prerender(|| vec!["/notes/a".into()])));
        assert!(why.starts_with("/notes/a: the load of the page at /notes/{slug} panicked: no runtime here"), "{why}");
        // A URL of the list that the Gate answers with another route. The fixed page wins over /notes/{slug} for
        // /notes/search, so the generated note would be served in place of the search page
        let listed = || crate::Page::at("/notes/{slug}", note).prerender(|| vec!["/notes/a".into(), "/notes/search".into()]);
        let why = stopped("other-page", crate::App::new(&GENERATED).page(listed()).page(crate::Page::at("/notes/search", home).until_deploy()));
        assert!(why.starts_with("/notes/search: the page at /notes/{slug} lists this URL") && why.contains("the page at /notes/search answers it"), "{why}");
        // The same whichever is registered first, and for the other kinds of GET route
        let why = stopped("other-first", crate::App::new(&GENERATED).page(crate::Page::at("/notes/search", home).until_deploy()).page(listed()));
        assert!(why.contains("the page at /notes/search answers it"), "{why}");
        async fn text(_params: crate::RouteParams) -> crate::Result<Option<crate::Text>> {
            Ok(Some(crate::Text::plain("x")))
        }
        let why = stopped("other-text", crate::App::new(&GENERATED).page(listed()).download(crate::Download::bundled("/notes/search", text).until_deploy()));
        assert!(why.contains("the public text at /notes/search answers it"), "{why}");
        // Without the overlapping URL in the list, both live side by side
        let out = out_dir("beside");
        let app = crate::App::new(&GENERATED).page(crate::Page::at("/notes/{slug}", note).prerender(|| vec!["/notes/a".into()])).page(crate::Page::at("/notes/search", home).until_deploy());
        assert_eq!(app.write_prerendered(&out), Ok(1));
        let _ = std::fs::remove_dir_all(&out);
        // The pages before the one that stops are already in the temporary folder; static generation applies nothing when the program fails
        let out = out_dir("partial");
        let app = crate::App::new(&GENERATED).page(crate::Page::at("/notes/{slug}", note).prerender(|| vec!["/notes/a".into(), "/notes/zzz".into()]));
        assert!(app.write_prerendered(&out).is_err() && out.join("notes/a.html").is_file());
        let _ = std::fs::remove_dir_all(&out);
    }

    #[test]
    fn refuses_request_time_features() {
        assert_eq!(prerender_refusal("/guide/{a}", 0, false, false, false), None);
        let island = prerender_refusal("/p", 1, false, false, false).unwrap();
        assert!(island.contains("1 Server Island(s)"), "{island}");
        let only = prerender_refusal("/p", 0, true, false, false).unwrap();
        assert!(only.contains("only_for"), "{only}");
        assert!(prerender_refusal("/p", 0, false, true, false).unwrap().contains("only_for"), "per-member-type Renderer");
        assert!(prerender_refusal("/p", 0, false, false, true).unwrap().contains("redirect_with"));
        let all = prerender_refusal("/p", 2, true, false, true).unwrap();
        assert!(all.contains("2 Server Island(s)") && all.contains("only_for") && all.contains("redirect_with"), "{all}");
    }
}
