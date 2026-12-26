//! Integration tests and benchmarks for `hermet::cached_app!`, `hermet::cached_middleware!`,
//! and `Borrow<App>` / `Borrow<Middleware>` entrypoint signatures.

use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use hermet::{App, Cache, DocumentTemplate, Generated, Islands, Middleware, Page, Result, Template};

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

mod ws_path_site {
    use std::rc::Rc;

    pub mod manifest {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use hermet::App;

        pub static COUNT: AtomicUsize = AtomicUsize::new(0);

        pub fn app() -> App {
            COUNT.fetch_add(1, Ordering::SeqCst);
            crate::build_manifest(25)
        }
    }

    #[allow(unexpected_cfgs, unused_imports)]
    mod public_expansion {
        use super::manifest;
        hermet::websocket_classes!(manifest::app());
    }

    mod worker_entry {
        use super::manifest;
        hermet::websocket_classes!(@test_loaders manifest::app());

        pub fn room_app() -> std::rc::Rc<hermet::App> {
            hermet_websocket_classes::room_app()
        }

        pub fn registry_app() -> std::rc::Rc<hermet::App> {
            hermet_revocation_record::registry_app()
        }
    }

    pub fn room_app() -> Rc<hermet::App> {
        worker_entry::room_app()
    }

    pub fn registry_app() -> Rc<hermet::App> {
        worker_entry::registry_app()
    }
}

#[test]
fn websocket_classes_path_call_shares_cached_app_and_builds_once() {
    let from_room = ws_path_site::room_app();
    assert_eq!(ws_path_site::manifest::COUNT.load(Ordering::SeqCst), 1);

    let from_registry = ws_path_site::registry_app();
    assert_eq!(ws_path_site::manifest::COUNT.load(Ordering::SeqCst), 1);
    assert!(Rc::ptr_eq(&from_room, &from_registry));

    let from_gate = hermet::cached_app!(ws_path_site::manifest::app);
    assert_eq!(ws_path_site::manifest::COUNT.load(Ordering::SeqCst), 1);
    assert!(Rc::ptr_eq(&from_room, &from_gate));

    // Simulate repeated woken room and registry Durable Object lookups.
    for _ in 0..50 {
        let next_room = ws_path_site::room_app();
        let next_registry = ws_path_site::registry_app();
        assert!(Rc::ptr_eq(&from_gate, &next_room));
        assert!(Rc::ptr_eq(&from_gate, &next_registry));
    }
    assert_eq!(ws_path_site::manifest::COUNT.load(Ordering::SeqCst), 1);
}

#[cfg(feature = "locales")]
mod ws_localized_site {
    use std::rc::Rc;

    pub mod manifest {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use hermet::App;

        #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
        pub enum Lang {
            #[locale(default)]
            En,
            Ja,
        }

        pub static COUNT: AtomicUsize = AtomicUsize::new(0);

        pub fn app() -> App<Lang> {
            COUNT.fetch_add(1, Ordering::SeqCst);
            App::new(&crate::GENERATED).locales()
        }
    }

    #[allow(unexpected_cfgs, unused_imports)]
    mod public_expansion {
        use super::manifest;
        hermet::websocket_classes!(manifest::app());
    }

    mod worker_entry {
        use super::manifest;
        hermet::websocket_classes!(@test_loaders manifest::app());

        pub fn room_app() -> std::rc::Rc<hermet::App> {
            hermet_websocket_classes::room_app()
        }

        pub fn registry_app() -> std::rc::Rc<hermet::App> {
            hermet_revocation_record::registry_app()
        }
    }

    pub fn room_app() -> Rc<hermet::App> {
        worker_entry::room_app()
    }

    pub fn registry_app() -> Rc<hermet::App> {
        worker_entry::registry_app()
    }
}

#[cfg(feature = "locales")]
#[test]
fn websocket_classes_localized_path_call_shares_cached_app_and_builds_once() {
    let from_gate = hermet::cached_app!(ws_localized_site::manifest::app);
    let from_room = ws_localized_site::room_app();
    let from_registry = ws_localized_site::registry_app();

    assert_eq!(ws_localized_site::manifest::COUNT.load(Ordering::SeqCst), 1);
    assert!(Rc::ptr_eq(&from_gate, &from_room));
    assert!(Rc::ptr_eq(&from_gate, &from_registry));
}

mod ws_fallback_expr_site {
    use std::rc::Rc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use hermet::App;

    pub static EXPR_COUNT: AtomicUsize = AtomicUsize::new(0);

    pub fn build_with_routes(route_count: usize) -> App {
        EXPR_COUNT.fetch_add(1, Ordering::SeqCst);
        crate::build_manifest(route_count)
    }

    #[allow(unexpected_cfgs, unused_imports)]
    mod public_expansion {
        use super::build_with_routes;
        hermet::websocket_classes!(build_with_routes(25));
    }

    mod worker_entry {
        use super::build_with_routes;
        hermet::websocket_classes!(@test_loaders build_with_routes(25));

        pub fn room_app() -> std::rc::Rc<hermet::App> {
            hermet_websocket_classes::room_app()
        }

        pub fn registry_app() -> std::rc::Rc<hermet::App> {
            hermet_revocation_record::registry_app()
        }
    }

    pub fn room_app() -> Rc<hermet::App> {
        worker_entry::room_app()
    }

    pub fn registry_app() -> Rc<hermet::App> {
        worker_entry::registry_app()
    }
}

#[test]
fn websocket_classes_fallback_expression_builds_once_per_isolate() {
    let first_room = ws_fallback_expr_site::room_app();
    assert_eq!(ws_fallback_expr_site::EXPR_COUNT.load(Ordering::SeqCst), 1);

    let first_registry = ws_fallback_expr_site::registry_app();
    assert_eq!(ws_fallback_expr_site::EXPR_COUNT.load(Ordering::SeqCst), 1);
    assert!(Rc::ptr_eq(&first_room, &first_registry));

    for _ in 0..50 {
        assert!(Rc::ptr_eq(&first_room, &ws_fallback_expr_site::room_app()));
        assert!(Rc::ptr_eq(&first_room, &ws_fallback_expr_site::registry_app()));
    }
    assert_eq!(ws_fallback_expr_site::EXPR_COUNT.load(Ordering::SeqCst), 1);
}

mod ws_turbofish_site {
    use std::rc::Rc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use hermet::App;

    pub static TURBO_COUNT: AtomicUsize = AtomicUsize::new(0);

    pub fn build_generic<T>() -> App {
        let _ = std::any::type_name::<T>();
        TURBO_COUNT.fetch_add(1, Ordering::SeqCst);
        crate::build_manifest(10)
    }

    #[allow(unexpected_cfgs, unused_imports)]
    mod public_expansion {
        use super::build_generic;
        hermet::websocket_classes!(build_generic::<()>());
    }

    mod worker_entry {
        use super::build_generic;
        hermet::websocket_classes!(@test_loaders build_generic::<()>());

        pub fn room_app() -> std::rc::Rc<hermet::App> {
            hermet_websocket_classes::room_app()
        }

        pub fn registry_app() -> std::rc::Rc<hermet::App> {
            hermet_revocation_record::registry_app()
        }
    }

    pub fn room_app() -> Rc<hermet::App> {
        worker_entry::room_app()
    }

    pub fn registry_app() -> Rc<hermet::App> {
        worker_entry::registry_app()
    }
}

#[test]
fn websocket_classes_turbofish_expression_builds_once_per_isolate() {
    let first_room = ws_turbofish_site::room_app();
    let first_registry = ws_turbofish_site::registry_app();
    assert_eq!(ws_turbofish_site::TURBO_COUNT.load(Ordering::SeqCst), 1);
    assert!(Rc::ptr_eq(&first_room, &first_registry));

    for _ in 0..20 {
        assert!(Rc::ptr_eq(&first_room, &ws_turbofish_site::room_app()));
        assert!(Rc::ptr_eq(&first_room, &ws_turbofish_site::registry_app()));
    }
    assert_eq!(ws_turbofish_site::TURBO_COUNT.load(Ordering::SeqCst), 1);
}

#[test]
#[ignore]
fn bench_manifest_rebuild_vs_cached_app() {
    for (label, build, rebuild_iters, cached_iters) in [
        ("25-route manifest", manifest_25 as fn() -> App, 2_000usize, 1_000_000usize),
        ("100-route manifest", manifest_100 as fn() -> App, 500usize, 1_000_000usize),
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
