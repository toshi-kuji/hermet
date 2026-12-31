use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    ops::ControlFlow,
};

use hermet_syntax::prerender::{decode_refs_cow, scan_elements, scan_filtered};

struct ThreadCountingAlloc;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for ThreadCountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = COUNTING.try_with(|c| {
            if c.get() {
                let _ = ALLOC_COUNT.try_with(|n| n.set(n.get() + 1));
            }
        });
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = COUNTING.try_with(|c| {
            if c.get() {
                let _ = ALLOC_COUNT.try_with(|n| n.set(n.get() + 1));
            }
        });
        System.realloc(ptr, layout, new_size)
    }
}

#[global_allocator]
static GLOBAL: ThreadCountingAlloc = ThreadCountingAlloc;

fn count_allocs<R>(f: impl FnOnce() -> R) -> (R, usize) {
    ALLOC_COUNT.with(|n| n.set(0));
    COUNTING.with(|c| c.set(true));
    let res = f();
    COUNTING.with(|c| c.set(false));
    let count = ALLOC_COUNT.with(|n| n.get());
    (res, count)
}

#[test]
fn scan_filtered_performs_zero_heap_allocations_on_large_non_matching_page() {
    let mut html = String::with_capacity(64 * 1024);
    html.push_str("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">");
    html.push_str("<title>Large Non-Matching Page <script>not a tag</script></title>");
    html.push_str("</head><body><!-- <link rel=\"canonical\" href=\"/fake\"> -->");
    for i in 0..150 {
        html.push_str(&format!(
            "<article class=\"card\" id=\"post-{i}\" data-idx=\"{i}\">\
             <div class=\"hd\"><h2><span class=\"tag\">#{i}</span> Heading {i}</h2></div>\
             <div class=\"bd\"><p>Body paragraph with <a href=\"/p/{i}\" title=\"a &amp; b\">link</a></p>\
             <textarea><img src=\"/inside-textarea.png\"></textarea></div></article>"
        ));
    }
    html.push_str("</body></html>");
    assert!(
        html.len() > 40_000,
        "page should be large: {} bytes",
        html.len()
    );

    let mut matched = 0usize;
    let (flow, allocs) = count_allocs(|| {
        scan_filtered(&html, &["script", "style", "img", "source", "link"], |_| {
            matched += 1;
            ControlFlow::<()>::Continue(())
        })
    });
    assert!(flow.is_continue());
    assert_eq!(matched, 0);
    assert_eq!(
        allocs, 0,
        "expected zero heap allocations while scanning large non-matching page, got {allocs}"
    );
}

#[test]
fn scan_filtered_borrows_plain_attrs_and_raw_text_without_allocating() {
    let html = concat!(
        "<!doctype html><html><head>",
        "<LINK REL=\"stylesheet\" HREF=\"/static/app.css\">",
        "<STYLE>body { color: black; }</STYLE>",
        "</head><body>",
        "<IMG SRC=\"/static/a.png\" SRCSET=\"/static/a.png 1x, /static/b.png 2x\">",
        "<SCRIPT TYPE=\"module\" SRC=\"/static/app.js\"></SCRIPT>",
        "</body></html>"
    );

    let mut seen_tags = 0usize;
    let mut seen_attr_bytes = 0usize;
    let mut seen_content_bytes = 0usize;
    let (_, allocs) = count_allocs(|| {
        scan_filtered(html, &["link", "style", "img", "script"], |el| {
            seen_tags += 1;
            if let Some(v) = el.attr("href").or_else(|| el.attr("src")) {
                seen_attr_bytes += v.len();
            }
            if let Some(c) = el.content {
                seen_content_bytes += c.len();
            }
            ControlFlow::<()>::Continue(())
        })
    });
    assert_eq!(seen_tags, 4);
    assert!(seen_attr_bytes > 0);
    assert!(seen_content_bytes > 0);
    assert_eq!(allocs, 0, "expected zero heap allocations when borrowing plain attributes and RAW_TEXT content, got {allocs}");
}

#[test]
fn scan_elements_performs_zero_heap_allocations_on_plain_html() {
    let html = concat!(
        "<!doctype html><html><head>",
        "<LINK REL=\"stylesheet\" HREF=\"/static/app.css\">",
        "<STYLE>body { color: black; }</STYLE>",
        "</head><body>",
        "<div class=\"card\"><a href=\"/docs/\">Docs</a>",
        "<IMG SRC=\"/static/a.png\" SRCSET=\"/static/a.png 1x, /static/b.png 2x\">",
        "<SCRIPT TYPE=\"module\" SRC=\"/static/app.js\"></SCRIPT></div>",
        "</body></html>"
    );

    let mut seen_tags = 0usize;
    let mut seen_attr_bytes = 0usize;
    let (_, allocs) = count_allocs(|| {
        scan_elements(html, |el| {
            seen_tags += 1;
            for (_, raw) in el.raw_attrs() {
                seen_attr_bytes += decode_refs_cow(raw).len();
            }
            ControlFlow::<()>::Continue(())
        })
    });
    assert_eq!(seen_tags, 9);
    assert!(seen_attr_bytes > 0);
    assert_eq!(
        allocs, 0,
        "expected zero heap allocations in scan_elements + decode_refs_cow, got {allocs}"
    );
}
