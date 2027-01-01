//! `#[hermet::build_time]`: a `load` that runs only at build time, written once. Run natively, as the site's render
//! program runs (`App::write_prerendered`). The Worker's build of such a `load` is checked on a sample
//! (`examples/prerender-worker`, built for wasm32 in CI), and the refusal in a Worker on `examples/prerender-refusals`.

use hermet::{
    context, App, Cache, Generated, Page, PageMain, PageMarkup, Result, Template, TrustedHtml,
};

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

struct Frame {
    main: PageMarkup,
}
hermet::template!(Frame, "testdata/html/Frame.html");

fn frame<V: Template>(main: PageMain<V>) -> Frame {
    Frame {
        main: main.into_markup(),
    }
}

struct Part {
    body: TrustedHtml,
}
hermet::template!(Part, "testdata/build_time/Part.html");

struct Whole {
    body: TrustedHtml,
}
hermet::template!(Whole, "testdata/build_time/Whole.html");

/// A `load` with route values that returns `Option`, with `?` in its body
#[hermet::build_time]
async fn part(ctx: context::BundledPage) -> Result<Option<Part>> {
    let slug = ctx.params().require("slug")?.to_string();
    let body =
        hermet::built_html(format!("<p>built for {slug}</p>")).map_err(worker::Error::RustError)?;
    Ok(Some(Part { body }))
}

/// A `load` without arguments that returns the view, public and with a comment of its own
#[hermet::build_time]
pub async fn whole() -> Result<Whole> {
    Ok(Whole {
        body: hermet::built_html("<p>built once</p>").map_err(worker::Error::RustError)?,
    })
}

fn out_dir(name: &str) -> std::path::PathBuf {
    let out = std::env::temp_dir().join(format!("hermet-build-time-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    out
}

/// The one function is the page's `load` at build time: directly, and in a layout.
#[test]
fn a_build_time_load_generates_its_page() {
    let out = out_dir("generated");
    let app = App::new(&GENERATED)
        .page(Page::at("/once", whole).prerender())
        .page(
            Page::at("/notes/{slug}", part)
                .layout(frame)
                .prerender_each(|| vec!["/notes/a".into(), "/notes/b".into()]),
        );
    assert_eq!(app.write_prerendered(&out), Ok(3));
    let once = std::fs::read_to_string(out.join("once.html")).unwrap();
    assert!(once.contains("<div><p>built once</p></div>"), "{once}");
    let a = std::fs::read_to_string(out.join("notes/a.html")).unwrap();
    assert!(
        a.contains("<header>frame</header>") && a.contains("<div><p>built for a</p></div>"),
        "{a}"
    );
    let b = std::fs::read_to_string(out.join("notes/b.html")).unwrap();
    assert!(b.contains("<div><p>built for b</p></div>"), "{b}");
    // Given as a load, so the Worker leaves the pages out as for any other
    assert_eq!(app.generated_pages_kept(), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(&out);
}

/// Why the manifest stopped, when it did
fn refusal(app: impl FnOnce() -> App + std::panic::UnwindSafe) -> Option<String> {
    let stopped = std::panic::catch_unwind(app).err()?;
    Some(
        stopped
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default(),
    )
}

/// A page rendered on request cannot have such a `load`: the manifest stops before any request, and says which page
/// and what to write. Each way of choosing a cache that is not a generation, directly and through `.layout(f)`.
#[test]
fn a_page_rendered_on_request_refuses_a_build_time_load() {
    let cases: [(&str, fn() -> App); 5] = [
        ("/once", || {
            App::new(&GENERATED).page(Page::at("/once", whole).until_deploy())
        }),
        ("/once", || {
            App::new(&GENERATED).page(Page::at("/once", whole).cache(Cache::Ttl(60)))
        }),
        ("/once", || {
            App::new(&GENERATED).page(
                Page::at("/once", whole)
                    .cache(Cache::Ttl(60))
                    .keep_across_deploys(1),
            )
        }),
        ("/notes/{slug}", || {
            App::new(&GENERATED).page(Page::at("/notes/{slug}", part).layout(frame).until_deploy())
        }),
        ("/notes/{slug}", || {
            App::new(&GENERATED).page(
                Page::at("/notes/{slug}", part)
                    .layout(frame)
                    .cache(Cache::Ttl(60)),
            )
        }),
    ];
    for (i, (route, app)) in cases.into_iter().enumerate() {
        let why = refusal(app).unwrap_or_else(|| panic!("case {i}: the manifest took the page"));
        assert!(
            why.starts_with(&format!(
                "page {route} is rendered on request, and its load is marked #[hermet::build_time]"
            )),
            "case {i}: {why}"
        );
        assert!(
            why.contains(".prerender()")
                && why.contains(".prerender_each(paths)")
                && why.contains("remove #[hermet::build_time]"),
            "case {i}: {why}"
        );
    }
    // The same pages without the mark's refusal: a load that is not marked, in the same layout, is taken
    async fn plain() -> Result<Option<Part>> {
        Ok(None)
    }
    assert_eq!(
        refusal(|| App::new(&GENERATED).page(
            Page::at("/notes/{slug}", plain)
                .layout(frame)
                .until_deploy()
        )),
        None
    );
}

/// In a test the function is called and awaited as it was written.
#[test]
fn a_build_time_load_is_awaited_as_written() {
    let view = poll_once(async { whole().await }).unwrap();
    assert_eq!(view.to_html().matches("<p>built once</p>").count(), 1);
}

/// The loads here wait for nothing: one poll finishes them.
fn poll_once<T>(fut: impl std::future::Future<Output = T>) -> T {
    let mut fut = std::pin::pin!(fut);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    match fut.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(v) => v,
        std::task::Poll::Pending => panic!("the load waited for something"),
    }
}
