//! The rules of static generation (`Page::prerender`; plan 5.8, 6.1) that are tested natively.
//!
//! In production, Static Assets serves generated pages before the Gate. Neither the Gate nor the Renderer runs, so
//! nothing that runs per request (Server Islands, `only_for` checks, `redirect_with`, per-member-type Renderers) can be attached.

/// The document's closing tags. The Renderer cuts everything after the last `</body>` of the rendered page, and the Gate streams this after the Island fragments (D1).
/// Native rendering ([`write_prerendered`]) produces the same shape.
pub(crate) const TAIL: &str = "</body></html>\n";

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
/// - A rule for this URL is added to `out/_headers`. The headers are the same as the ones the Gate adds to pages
///
/// `out` is a temporary directory passed by static generation (`hermet build` / `hermet deploy`). It then runs the site build,
/// checks the finished HTML, and copies it into the public directory. `generated` is this package's `hermet::generated!()`.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_prerendered(out: &std::path::Path, generated: &crate::Generated, path: &str, page: &impl crate::Template) -> Result<(), String> {
    use hermet_syntax::prerender::{format_rule, output_file};
    let file = out.join(output_file(path).map_err(|why| format!("generated URL {why}"))?);
    if file.exists() {
        return Err(format!("generated URL {path:?} is duplicated (URLs that differ only by a trailing / can map to the same file)"));
    }
    crate::set_head(generated.head);
    let html = page.to_html();
    // Same shape as rendering in the Worker: run the Renderer checks (no Server Island placeholders, placement of {hermet:head}),
    // cut everything after the last </body>, and append the closing tags the Gate streams
    let body = hermet_syntax::check_rendered_html(&html, &[], crate::head()).map_err(|why| format!("{path}: {why}"))?;
    let html = format!("{body}{TAIL}");
    let io = |e: std::io::Error| format!("cannot write {}: {e}", file.display());
    std::fs::create_dir_all(file.parent().unwrap_or(out)).map_err(io)?;
    std::fs::write(&file, html).map_err(io)?;
    // The same values, in the same order, as the headers the Gate adds to page responses (where runtime returns the Renderer response)
    let headers = [
        ("content-security-policy", generated.csp),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "strict-origin-when-cross-origin"),
        ("cache-control", "private, no-store"),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()));
    let rules = out.join("_headers");
    let mut text = std::fs::read_to_string(&rules).unwrap_or_default();
    text.push_str(&format_rule(path, &headers));
    std::fs::write(&rules, text).map_err(|e| format!("cannot write {}: {e}", rules.display()))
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
        let rule = "  content-security-policy: default-src 'none'\n  x-content-type-options: nosniff\n  referrer-policy: strict-origin-when-cross-origin\n  cache-control: private, no-store\n";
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
