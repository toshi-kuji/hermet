//! The ways a site holds a page outside the manifest's chain of calls. Each compiles and gives the manifest its
//! pages. They are here so that a change to the types of `Page` and `App` that stops one of them is seen: a site's
//! code is written in these ways, and none of them names more than `Page` and `App`.

use hermet::{App, Cache, Generated, Page, Result, TrustedHtml};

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

struct Whole {
    body: TrustedHtml,
}
hermet::template!(Whole, "testdata/build_time/Whole.html");

async fn load() -> Result<Whole> {
    Ok(Whole {
        body: hermet::built_html("<p>a page</p>").map_err(worker::Error::RustError)?,
    })
}

/// How many pages the render program writes for a manifest: its pages generated at build time.
fn generated(app: App) -> usize {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "hermet-page-outside-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let written = app.write_prerendered(&dir).expect("the pages are rendered");
    let _ = std::fs::remove_dir_all(&dir);
    written
}

// 1. A helper that returns a page
fn helper(path: &str) -> Page {
    Page::at(path, load).prerender()
}

#[test]
fn a_helper_returns_a_page() {
    assert_eq!(generated(App::new(&GENERATED).page(helper("/a"))), 1);
}

// 2. A page in a variable, then given to the manifest
#[test]
fn a_page_in_a_variable() {
    let page = Page::at("/a", load).prerender();
    assert_eq!(generated(App::new(&GENERATED).page(page)), 1);
}

// 3. Pages in a list, added in a loop
#[test]
fn pages_in_a_list() {
    let pages = vec![
        Page::at("/a", load).prerender(),
        Page::at("/b", load).prerender(),
    ];
    let mut app = App::new(&GENERATED);
    for page in pages {
        app = app.page(page);
    }
    assert_eq!(generated(app), 2);
}

// 4. A page in a field whose type is written
struct Holder {
    page: Page,
}

#[test]
fn a_page_in_a_field() {
    let holder = Holder {
        page: Page::at("/a", load).prerender(),
    };
    assert_eq!(generated(App::new(&GENERATED).page(holder.page)), 1);
}

// 5. A helper that takes the manifest and adds pages to it
fn adds(app: App) -> App {
    app.page(helper("/c"))
        .page(Page::at("/d", load).prerender())
}

#[test]
fn a_helper_adds_pages_to_a_manifest() {
    assert_eq!(generated(adds(App::new(&GENERATED).page(helper("/a")))), 3);
}

// 6. A page changed step by step in a variable
#[test]
fn a_page_changed_step_by_step() {
    for short in [false, true] {
        let mut page = Page::at("/a", load).cache(Cache::Ttl(60));
        if short {
            page = page.not_found_ttl(5);
        }
        // Rendered on request: it is in the manifest, and the render program writes nothing for it
        assert_eq!(
            generated(App::new(&GENERATED).page(page).page(helper("/b"))),
            1
        );
    }
}

// 7. A closure that makes pages
#[test]
fn a_closure_makes_pages() {
    let make = |path: &str| Page::at(path, load).prerender();
    assert_eq!(
        generated(App::new(&GENERATED).page(make("/a")).page(make("/b"))),
        2
    );
}

// 8. The manifest in a variable whose type is not written
#[test]
fn the_manifest_in_a_variable() {
    let app = App::new(&GENERATED);
    let app = app.page(Page::at("/a", load).prerender());
    assert_eq!(generated(app), 1);
}
