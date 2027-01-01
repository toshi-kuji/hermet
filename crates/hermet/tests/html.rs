//! `hermet::html!("…")`: a page made of an HTML file alone, from the macro to the page written at build time. Run
//! natively, as the site's render program runs (`App::write_prerendered`).
//! (What does not compile, a file with a `{field}` or a Server Island's placeholder and a fragment without the layout, is
//! checked on a site with `hermet check --full`: crates/hermet-cli/tests/check_rust.rs.)

use hermet::{App, Cache, Generated, Page, PageMain, PageMarkup, Template};

static GENERATED: Generated = Generated {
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

/// The site's layout, bound in the usual way
struct Frame {
    main: PageMarkup,
}
hermet::template!(Frame, "testdata/html/Frame.html");

fn frame<V: Template>(main: PageMain<V>) -> Frame {
    Frame {
        main: main.into_markup(),
    }
}

fn out_dir(name: &str) -> std::path::PathBuf {
    let out = std::env::temp_dir().join(format!("hermet-html-page-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    out
}

/// A whole document is a page as it is, and a fragment is one in the layout. The cache is chosen as for a page given
/// as a `load`: both are generated at build time here, each way, and the pages rendered on request are not written.
#[test]
fn an_html_file_alone_is_a_page() {
    let out = out_dir("generated");
    let app = App::new(&GENERATED)
        .page(Page::at("/terms", hermet::html!("testdata/html/Terms.html")).prerender())
        .page(
            Page::at("/about", hermet::html!("testdata/html/About.html"))
                .layout(frame)
                .prerender(),
        )
        .page(
            Page::at("/legal", hermet::html!("testdata/html/Terms.html"))
                .prerender_each(|| vec!["/legal/".into()]),
        )
        .page(
            Page::at("/live", hermet::html!("testdata/html/About.html"))
                .layout(frame)
                .until_deploy(),
        )
        .page(Page::at("/timed", hermet::html!("testdata/html/Terms.html",)).cache(Cache::Ttl(60)));
    assert_eq!(app.write_prerendered(&out), Ok(3));

    let terms = std::fs::read_to_string(out.join("terms.html")).unwrap();
    // The file's own <style> is taken out, and its class is the file's local name, as for a template bound to a type
    let title = hermet_syntax::local_class_name("testdata/html/Terms.html", "title");
    assert!(
        terms.starts_with("<!doctype html>")
            && terms.contains(&format!("<h1 class=\"{title}\">Terms</h1>"))
            && terms.contains("<p>The file is the whole page.</p>"),
        "{terms}"
    );
    assert!(!terms.contains("<style"), "{terms}");
    // The same file at a second path: the two calls do not meet
    assert_eq!(
        std::fs::read_to_string(out.join("legal/index.html")).unwrap(),
        terms
    );

    let about = std::fs::read_to_string(out.join("about.html")).unwrap();
    assert!(
        about.starts_with("<!doctype html>") && about.contains("<header>frame</header>"),
        "{about}"
    );
    assert!(
        about.contains(
            "<main><h1>About</h1>\n<p>Only the content: it goes in the layout.</p>\n</main>"
        ),
        "{about}"
    );

    assert!(!out.join("live.html").exists() && !out.join("timed.html").exists());
    // None of them is a generated page the Worker keeps: each is given as a load, which the Worker leaves out
    assert_eq!(app.generated_pages_kept(), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(&out);
}

/// A layout that needs something from each page (its title). The page made of an HTML file alone has no type of the
/// site's to carry it, so the manifest gives it: a function that returns the layout function, or a closure.
struct Titled {
    title: &'static str,
    main: PageMarkup,
}
hermet::template!(Titled, "testdata/html/Titled.html");

fn titled<V: Template>(title: &'static str) -> impl Fn(PageMain<V>) -> Titled {
    move |main| Titled {
        title,
        main: main.into_markup(),
    }
}

#[test]
fn the_manifest_gives_the_layout_what_the_file_cannot() {
    let out = out_dir("titled");
    let app = App::new(&GENERATED)
        .page(
            Page::at("/about", hermet::html!("testdata/html/About.html"))
                .layout(titled("About us"))
                .prerender(),
        )
        .page(
            Page::at("/contact", hermet::html!("testdata/html/About.html"))
                .layout(|main| Titled {
                    title: "Contact",
                    main: main.into_markup(),
                })
                .prerender(),
        );
    assert_eq!(app.write_prerendered(&out), Ok(2));
    let about = std::fs::read_to_string(out.join("about.html")).unwrap();
    assert!(
        about.contains("<title>About us</title>") && about.contains("<main><h1>About</h1>"),
        "{about}"
    );
    assert!(std::fs::read_to_string(out.join("contact.html"))
        .unwrap()
        .contains("<title>Contact</title>"));
    assert_eq!(app.generated_pages_kept(), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(&out);
}

/// The file bound to a type of the site's own too (`hermet::template!`), beside the page made of it alone.
#[test]
fn the_same_file_may_be_bound_to_a_type_as_well() {
    struct About;
    hermet::template!(About, "testdata/html/About.html");
    let out = out_dir("both");
    let app = App::new(&GENERATED).page(
        Page::at("/about", hermet::html!("testdata/html/About.html"))
            .layout(frame)
            .prerender(),
    );
    assert_eq!(app.write_prerendered(&out), Ok(1));
    assert!(std::fs::read_to_string(out.join("about.html"))
        .unwrap()
        .contains(&About.to_html()));
    let _ = std::fs::remove_dir_all(&out);
}
