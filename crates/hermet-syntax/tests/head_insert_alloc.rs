use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::time::Instant;

struct CountingAlloc;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
    static ALLOC_BYTES: Cell<usize> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING.get() {
            ALLOC_COUNT.set(ALLOC_COUNT.get() + 1);
            ALLOC_BYTES.set(ALLOC_BYTES.get() + layout.size());
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if COUNTING.get() {
            ALLOC_COUNT.set(ALLOC_COUNT.get() + 1);
            ALLOC_BYTES.set(ALLOC_BYTES.get() + new_size);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

struct CountingGuard;

impl Drop for CountingGuard {
    fn drop(&mut self) {
        COUNTING.set(false);
    }
}

fn measure_allocs<T>(f: impl FnOnce() -> T) -> (T, usize, usize) {
    ALLOC_COUNT.set(0);
    ALLOC_BYTES.set(0);
    COUNTING.set(true);
    let _guard = CountingGuard;
    let result = f();
    drop(_guard);
    (result, ALLOC_COUNT.get(), ALLOC_BYTES.get())
}

fn build_page(target_bytes: usize, head_extra: &str) -> String {
    let mut out = String::with_capacity(target_bytes + 512);
    out.push_str("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Bench Page</title><link rel=\"stylesheet\" href=\"/app.css\">");
    out.push_str(head_extra);
    out.push_str("</head><body><main>");
    let section = "<section class=\"article\"><h2>Heading</h2><p>Paragraph with <strong>inline</strong> markup and <a href=\"/items/42\">links</a>.</p><!-- comment with </head> <link rel=\"canonical\"> --></section>\n";
    while out.len() + section.len() + 32 < target_bytes {
        out.push_str(section);
    }
    out.push_str("</main></body></html>");
    out
}

#[test]
fn insert_canonical_single_allocation_and_zero_doc_buffers_on_err() {
    let page = build_page(100_000, "");
    let url = "https://example.com/en/page";

    // Insertion allocates at most 1 output buffer (~1.0x page size).
    let (res, allocs, bytes) = measure_allocs(|| hermet_syntax::insert_canonical(&page, url));
    let out = res.expect("insert_canonical should succeed");
    assert!(out.contains("<link rel=\"canonical\" href=\"https://example.com/en/page\"></head>"));
    assert_eq!(allocs, 1, "expected exactly 1 allocation on insert_canonical, got {allocs} ({bytes} B)");
    assert!(
        bytes <= page.len() + 256,
        "expected ~1.0x page size allocation, got {bytes} B for {} B page",
        page.len()
    );

    // Duplicate canonical returns Err with 0 document buffers (only the small error String).
    let dup_page = build_page(100_000, "<link rel=\"canonical\" href=\"https://example.com/own\">");
    let (res, allocs, bytes) = measure_allocs(|| hermet_syntax::insert_canonical(&dup_page, url));
    assert!(res.is_err());
    assert!(allocs <= 1, "expected at most 1 small error allocation, got {allocs} ({bytes} B)");
    assert!(bytes < 512, "expected 0 document buffers on duplicate Err, got {bytes} B");

    // Missing <head> returns Err with 0 document buffers (only the small error String).
    let no_head = format!("<!doctype html><html><body>{}</body></html>", "x".repeat(100_000));
    let (res, allocs, bytes) = measure_allocs(|| hermet_syntax::insert_canonical(&no_head, url));
    assert!(res.is_err());
    assert!(allocs <= 1, "expected at most 1 small error allocation, got {allocs} ({bytes} B)");
    assert!(bytes < 512, "expected 0 document buffers on missing-head Err, got {bytes} B");
}

#[test]
fn insert_alternates_single_allocation_and_zero_on_skip() {
    let page = build_page(100_000, "");
    let links = [
        ("en", "https://example.com/en/page"),
        ("fr", "https://example.com/fr/page"),
        ("ja", "https://example.com/ja/page"),
        ("x-default", "https://example.com/en/page"),
    ];

    // Insertion allocates at most 1 output buffer (~1.0x page size).
    let (res, allocs, bytes) = measure_allocs(|| hermet_syntax::insert_alternates(&page, &links));
    let out = res.expect("insert_alternates should succeed").expect("should insert alternates");
    assert!(out.contains("<link rel=\"alternate\" hreflang=\"en\" href=\"https://example.com/en/page\">"));
    assert_eq!(allocs, 1, "expected exactly 1 allocation on insert_alternates, got {allocs} ({bytes} B)");
    assert!(
        bytes <= page.len() + 512,
        "expected ~1.0x page size allocation, got {bytes} B for {} B page",
        page.len()
    );

    // Existing alternate hreflang returns Ok(None) with 0 heap allocations.
    let skip_page = build_page(100_000, "<link rel=\"alternate\" hreflang=\"en\" href=\"/en\">");
    let (res, allocs, bytes) = measure_allocs(|| hermet_syntax::insert_alternates(&skip_page, &links));
    assert_eq!(res, Ok(None));
    assert_eq!(allocs, 0, "expected 0 allocations on Ok(None) skip, got {allocs} ({bytes} B)");
    assert_eq!(bytes, 0, "expected 0 bytes allocated on Ok(None) skip, got {bytes} B");

    // Missing <head> returns Err with 0 document buffers (only the small error String).
    let no_head = format!("<!doctype html><html><body>{}</body></html>", "x".repeat(100_000));
    let (res, allocs, bytes) = measure_allocs(|| hermet_syntax::insert_alternates(&no_head, &links));
    assert!(res.is_err());
    assert!(allocs <= 1, "expected at most 1 small error allocation, got {allocs} ({bytes} B)");
    assert!(bytes < 512, "expected 0 document buffers on missing-head Err, got {bytes} B");
}

#[test]
fn postprocess_with_alternates_single_allocation_and_zero_on_skip() {
    let page = build_page(100_000, "");
    let url = "https://example.com/en/page";
    let links = [
        ("en", "https://example.com/en/page"),
        ("fr", "https://example.com/fr/page"),
        ("ja", "https://example.com/ja/page"),
        ("x-default", "https://example.com/en/page"),
    ];

    // Combined canonical + alternate insertion allocates at most 1 full-document output buffer (~1.0x page size).
    let (res, allocs, bytes) = measure_allocs(|| {
        hermet_syntax::postprocess_rendered_html_with_alternates(&page, &[], "", &[], &[], None, Some(url), &links)
    });
    let out = res.expect("postprocess_rendered_html_with_alternates should succeed");
    assert!(out.html.contains(
        "<link rel=\"canonical\" href=\"https://example.com/en/page\"><link rel=\"alternate\" hreflang=\"en\" href=\"https://example.com/en/page\">"
    ));
    assert_eq!(allocs, 1, "expected exactly 1 allocation for combined canonical + alternates, got {allocs} ({bytes} B)");
    assert!(
        bytes <= page.len() + 512,
        "expected ~1.0x page size allocation, got {bytes} B for {} B page",
        page.len()
    );

    // Skipping existing alternates with no other edits returns Cow::Borrowed with 0 heap allocations.
    let skip_page = build_page(100_000, "<link rel=\"alternate\" hreflang=\"en\" href=\"/en\">");
    let (res, allocs, bytes) = measure_allocs(|| {
        hermet_syntax::postprocess_rendered_html_with_alternates(&skip_page, &[], "", &[], &[], None, None, &links)
    });
    let out = res.expect("postprocess_rendered_html_with_alternates should succeed on skip");
    assert!(matches!(out.html, std::borrow::Cow::Borrowed(_)), "expected Cow::Borrowed when skipping existing alternates");
    assert_eq!(allocs, 0, "expected 0 allocations when skipping existing alternates, got {allocs} ({bytes} B)");
    assert_eq!(bytes, 0, "expected 0 bytes allocated when skipping existing alternates, got {bytes} B");

    // Missing <head> returns Err with 0 document buffers.
    let no_head = format!("<!doctype html><html><body>{}</body></html>", "x".repeat(100_000));
    let (res, allocs, bytes) = measure_allocs(|| {
        hermet_syntax::postprocess_rendered_html_with_alternates(&no_head, &[], "", &[], &[], None, None, &links)
    });
    assert!(res.is_err());
    assert!(allocs <= 1, "expected at most 1 small error allocation, got {allocs} ({bytes} B)");
    assert!(bytes < 512, "expected 0 document buffers on missing-head Err, got {bytes} B");
}

#[test]
#[ignore]
fn head_insert_bench() {
    let url = "https://example.com/en/page";
    let links = [
        ("en", "https://example.com/en/page"),
        ("fr", "https://example.com/fr/page"),
        ("ja", "https://example.com/ja/page"),
        ("x-default", "https://example.com/en/page"),
    ];
    let iters = 2000;

    for target in [10_000, 50_000, 100_000] {
        let page = build_page(target, "");
        let skip_alt = build_page(target, "<link rel=\"alternate\" hreflang=\"en\" href=\"/en\">");
        let dup_canon = build_page(target, "<link rel=\"canonical\" href=\"https://example.com/own\">");

        let (_, alt_allocs, alt_bytes) = measure_allocs(|| hermet_syntax::insert_alternates(&page, &links).unwrap());
        let (_, alt_skip_allocs, alt_skip_bytes) = measure_allocs(|| hermet_syntax::insert_alternates(&skip_alt, &links).unwrap());
        let (_, can_allocs, can_bytes) = measure_allocs(|| hermet_syntax::insert_canonical(&page, url).unwrap());
        let (_, can_err_allocs, can_err_bytes) = measure_allocs(|| hermet_syntax::insert_canonical(&dup_canon, url).unwrap_err());
        let (_, two_pass_allocs, two_pass_bytes) = measure_allocs(|| {
            let out = hermet_syntax::postprocess_rendered_html_with_lazy(&page, &[], "", &[], &[], None, Some(url)).unwrap();
            hermet_syntax::insert_alternates(&out.html, &links).unwrap().unwrap()
        });
        let (_, one_pass_allocs, one_pass_bytes) = measure_allocs(|| {
            hermet_syntax::postprocess_rendered_html_with_alternates(&page, &[], "", &[], &[], None, Some(url), &links).unwrap()
        });

        let t0 = Instant::now();
        for _ in 0..iters {
            std::hint::black_box(hermet_syntax::insert_alternates(&page, &links).unwrap());
        }
        let alt_us = t0.elapsed().as_secs_f64() * 1e6 / iters as f64;

        let t1 = Instant::now();
        for _ in 0..iters {
            std::hint::black_box(hermet_syntax::insert_alternates(&skip_alt, &links).unwrap());
        }
        let alt_skip_us = t1.elapsed().as_secs_f64() * 1e6 / iters as f64;

        let t2 = Instant::now();
        for _ in 0..iters {
            std::hint::black_box(hermet_syntax::insert_canonical(&page, url).unwrap());
        }
        let can_us = t2.elapsed().as_secs_f64() * 1e6 / iters as f64;

        let t3 = Instant::now();
        for _ in 0..iters {
            std::hint::black_box(hermet_syntax::insert_canonical(&dup_canon, url).unwrap_err());
        }
        let can_err_us = t3.elapsed().as_secs_f64() * 1e6 / iters as f64;

        let t4 = Instant::now();
        for _ in 0..iters {
            let out = hermet_syntax::postprocess_rendered_html_with_lazy(&page, &[], "", &[], &[], None, Some(url)).unwrap();
            std::hint::black_box(hermet_syntax::insert_alternates(&out.html, &links).unwrap().unwrap());
        }
        let two_pass_us = t4.elapsed().as_secs_f64() * 1e6 / iters as f64;

        let t5 = Instant::now();
        for _ in 0..iters {
            std::hint::black_box(
                hermet_syntax::postprocess_rendered_html_with_alternates(&page, &[], "", &[], &[], None, Some(url), &links).unwrap(),
            );
        }
        let one_pass_us = t5.elapsed().as_secs_f64() * 1e6 / iters as f64;

        println!(
            "{} KB (len={}): insert_alternates={alt_us:.2} us ({alt_allocs} alloc, {alt_bytes} B) | skip={alt_skip_us:.2} us ({alt_skip_allocs} alloc, {alt_skip_bytes} B) | insert_canonical={can_us:.2} us ({can_allocs} alloc, {can_bytes} B) | dup_err={can_err_us:.2} us ({can_err_allocs} alloc, {can_err_bytes} B)",
            target / 1000,
            page.len()
        );
        println!(
            "  localized postprocess: two_pass={two_pass_us:.2} us ({two_pass_allocs} alloc, {two_pass_bytes} B) -> single_pass={one_pass_us:.2} us ({one_pass_allocs} alloc, {one_pass_bytes} B)"
        );
    }
}
