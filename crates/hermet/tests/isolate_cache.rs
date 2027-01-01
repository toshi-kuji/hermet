//! Integration tests and benchmarks for `hermet::cached_app!`, `hermet::cached_middleware!`,
//! and `Borrow<App>` / `Borrow<Middleware>` entrypoint signatures.

use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use hermet::{
    App, Cache, DocumentTemplate, Generated, Islands, Middleware, Page, Result, Template,
};

static GENERATED: Generated = Generated {
    head: "",
    csp: "default-src 'self'",
    form_redirects: &[],
    fixed_files: &[
        "/favicon.ico",
        "/robots.txt",
        "/static/app.css",
        "/static/logo.svg",
        "/static/og.png",
        "/assets/island-a.js",
        "/assets/island-b.js",
        "/assets/island-c.js",
    ],
    public_origin: Some("https://example.com"),
    base_path: "",
    page_scripts: &[],
    files: &[],
    html_key: "bench-html-key",
    websocket_classes: None,
    page_styles: &[],
    lazy_head: None,
};

struct Doc;
impl Islands for Doc {}
impl DocumentTemplate for Doc {}
impl Template for Doc {
    fn __hermet_render(&self, out: &mut String) {
        out.push_str("<!doctype html><html><head></head><body>ok</body></html>");
    }
}

async fn load() -> Result<Doc> {
    Ok(Doc)
}

fn build_manifest(route_count: usize) -> App {
    let mut app = App::new(&GENERATED);
    for i in 0..route_count {
        let path = if i % 3 == 0 {
            format!("/section-{i}/items/{{id}}")
        } else {
            format!("/pages/route-{i}")
        };
        app = app.page(Page::at(&path, load).cache(Cache::Ttl(300)));
    }
    app
}

fn manifest_25() -> App {
    build_manifest(25)
}

fn manifest_100() -> App {
    build_manifest(100)
}

#[test]
fn cached_app_runs_builder_once_across_repeated_requests() {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    fn app() -> App {
        COUNT.fetch_add(1, Ordering::SeqCst);
        build_manifest(25)
    }

    let first = hermet::cached_app!(app);
    assert_eq!(COUNT.load(Ordering::SeqCst), 1);

    for _ in 0..50 {
        let next = hermet::cached_app!(app);
        assert!(Rc::ptr_eq(&first, &next));
        assert_eq!(COUNT.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn cached_middleware_runs_builder_once_across_repeated_requests() {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    fn mw() -> Middleware {
        COUNT.fetch_add(1, Ordering::SeqCst);
        Middleware::new()
    }

    let first = hermet::cached_middleware!(mw);
    assert_eq!(COUNT.load(Ordering::SeqCst), 1);

    for _ in 0..50 {
        let next = hermet::cached_middleware!(mw);
        assert!(Rc::ptr_eq(&first, &next));
        assert_eq!(COUNT.load(Ordering::SeqCst), 1);
    }
}

#[allow(unexpected_cfgs, unused_imports)]
mod websocket_classes_expansion {
    use super::manifest_25;
    hermet::websocket_classes!(manifest_25());
}

#[test]
fn cached_app_with_an_expression_builds_once_across_callers() {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    // The form `websocket_classes!` writes: one function that both classes are given
    fn app() -> Rc<App> {
        hermet::cached_app(|| {
            COUNT.fetch_add(1, Ordering::SeqCst);
            build_manifest(25)
        })
    }

    let room_loader: fn() -> Rc<App> = app;
    let registry_loader: fn() -> Rc<App> = app;

    let from_room = room_loader();
    let from_registry = registry_loader();
    assert_eq!(COUNT.load(Ordering::SeqCst), 1);
    assert!(Rc::ptr_eq(&from_room, &from_registry));

    for _ in 0..50 {
        assert!(Rc::ptr_eq(&from_room, &room_loader()));
        assert!(Rc::ptr_eq(&from_room, &registry_loader()));
    }
    assert_eq!(COUNT.load(Ordering::SeqCst), 1);
}

#[test]
#[ignore]
fn bench_manifest_rebuild_vs_cached_app() {
    for (label, build, rebuild_iters, cached_iters) in [
        (
            "25-route manifest",
            manifest_25 as fn() -> App,
            2_000usize,
            1_000_000usize,
        ),
        (
            "100-route manifest",
            manifest_100 as fn() -> App,
            500usize,
            1_000_000usize,
        ),
    ] {
        // Warm up once for the cached path (cold start)
        let _cold = hermet::cached_app!(build);

        let t0 = Instant::now();
        for _ in 0..rebuild_iters {
            let app = std::hint::black_box(build());
            std::hint::black_box(&app);
        }
        let rebuild_elapsed = t0.elapsed();
        let rebuild_ns = rebuild_elapsed.as_nanos() as f64 / rebuild_iters as f64;

        let t1 = Instant::now();
        for _ in 0..cached_iters {
            let app = std::hint::black_box(hermet::cached_app!(build));
            std::hint::black_box(&app);
        }
        let cached_elapsed = t1.elapsed();
        let cached_ns = cached_elapsed.as_nanos() as f64 / cached_iters as f64;

        let speedup = rebuild_ns / cached_ns;
        println!(
            "{label}: rebuild = {:.2} us/req ({rebuild_iters} iters), cached = {:.2} ns/req ({cached_iters} iters), speedup = {:.0}x",
            rebuild_ns / 1_000.0,
            cached_ns,
            speedup
        );
    }
}
