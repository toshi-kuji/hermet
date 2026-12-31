//! Allocation-counting regression tests for integer formatting, `Markup::each`, and template rendering.

use hermet::{AttrValue, Markup, Template, TextValue, Url};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct CountingAlloc;

static COUNTING: AtomicBool = AtomicBool::new(false);
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static REALLOCS: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            REALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

fn count_allocs<R>(f: impl FnOnce() -> R) -> (R, usize, usize) {
    ALLOCS.store(0, Ordering::SeqCst);
    REALLOCS.store(0, Ordering::SeqCst);
    COUNTING.store(true, Ordering::SeqCst);
    let result = f();
    COUNTING.store(false, Ordering::SeqCst);
    (
        result,
        ALLOCS.load(Ordering::SeqCst),
        REALLOCS.load(Ordering::SeqCst),
    )
}

struct Row {
    label: &'static str,
    count: u32,
}
hermet::template!(Row, "testdata/Row.html");

struct Card {
    kind: String,
    id: u32,
    title: String,
    link: Url,
    rows: Markup,
}
hermet::template!(Card, "testdata/Card.html");

fn assert_int_zero_alloc<T: TextValue + AttrValue + std::fmt::Display>(value: T) {
    let expected = value.to_string();
    let mut text_out = String::with_capacity(64);
    let mut attr_out = String::with_capacity(64);
    let ((), allocs, reallocs) = count_allocs(|| {
        value.write_text(&mut text_out);
        value.write_attr(&mut attr_out);
    });
    assert_eq!(text_out, expected);
    assert_eq!(attr_out, expected);
    assert_eq!(allocs, 0, "formatting {expected} allocated {allocs} times");
    assert_eq!(
        reallocs, 0,
        "formatting {expected} reallocated {reallocs} times"
    );
}

// Single test entry point so no concurrent test threads perturb the global allocator counters.
#[test]
fn template_rendering_allocations() {
    // 1. All 10 integer types format identically into `out` without allocating an intermediate String.
    assert_int_zero_alloc(0u8);
    assert_int_zero_alloc(u8::MAX);
    assert_int_zero_alloc(0u16);
    assert_int_zero_alloc(u16::MAX);
    assert_int_zero_alloc(0u32);
    assert_int_zero_alloc(u32::MAX);
    assert_int_zero_alloc(0u64);
    assert_int_zero_alloc(u64::MAX);
    assert_int_zero_alloc(0usize);
    assert_int_zero_alloc(usize::MAX);
    assert_int_zero_alloc(i8::MIN);
    assert_int_zero_alloc(i8::MAX);
    assert_int_zero_alloc(i16::MIN);
    assert_int_zero_alloc(i16::MAX);
    assert_int_zero_alloc(i32::MIN);
    assert_int_zero_alloc(i32::MAX);
    assert_int_zero_alloc(i64::MIN);
    assert_int_zero_alloc(i64::MAX);
    assert_int_zero_alloc(isize::MIN);
    assert_int_zero_alloc(isize::MAX);

    // 2. Empty `Markup::each` performs zero heap allocations.
    let (empty, allocs, reallocs) = count_allocs(|| Markup::each::<Row>([]));
    assert_eq!(allocs, 0, "empty Markup::each should not allocate");
    assert_eq!(reallocs, 0, "empty Markup::each should not reallocate");
    assert_eq!(empty.to_html(), "");

    // 3. Rendering a 100-row template uses preallocated buffers and stays well under 10 allocations.
    let rows: Vec<Row> = (0..100u32)
        .map(|i| Row {
            label: "item & <row>",
            count: i,
        })
        .collect();
    let kind = "featured".to_string();
    let title = "Inventory <2026>".to_string();
    let link = Url::local("/items?page=1&sort=asc").unwrap();

    let (html, allocs, reallocs) = count_allocs(|| {
        let card = Card {
            kind,
            id: 42,
            title,
            link,
            rows: Markup::each(&rows),
        };
        card.to_html()
    });

    assert!(
        allocs < 10,
        "expected < 10 allocations for 100-row render, got {allocs} (reallocs={reallocs})"
    );
    assert!(html.contains("<li>item &amp; &lt;row&gt;: 0</li>"));
    assert!(html.contains("<li>item &amp; &lt;row&gt;: 99</li>"));
    assert!(html.contains(r#"data-id="42""#));
    assert!(html.contains(r#"<a href="/items?page=1&amp;sort=asc">"#));
}
