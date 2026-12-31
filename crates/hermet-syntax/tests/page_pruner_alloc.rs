use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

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

fn build_page(target_bytes: usize, head_extra: &str, body_extra: &str) -> String {
    let mut out = String::with_capacity(target_bytes + 1024);
    out.push_str("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Page</title>");
    out.push_str(head_extra);
    out.push_str("</head><body><main>");
    let section = "<section class=\"article\"><h2>Heading</h2><p class=\"lead\">Paragraph with <strong>inline</strong> markup and <a href=\"/items/42\">links</a>.</p></section>\n";
    while out.len() + section.len() + body_extra.len() + 32 < target_bytes {
        out.push_str(section);
    }
    out.push_str(body_extra);
    out.push_str("</main></body></html>");
    out
}

#[test]
fn page_pruner_single_allocation_on_modify_and_zero_on_unchanged() {
    use hermet_syntax::{
        page_scripts_list_with_lazy, page_styles_list, stylesheet_link, ElementScript, LazyHead, PagePruner, PageStyle,
    };

    let chart = ElementScript { elements: &["x-chart"], src: "/assets/chart.1.js", integrity: "CHART=" };
    let menu = ElementScript { elements: &["x-menu"], src: "/assets/menu.2.js", integrity: "MENU=" };
    let import_map = "<script type=\"importmap\">{\"imports\":{},\"integrity\":{\"/assets/stage.1.js\":\"sha256-STAGE=\"}}</script>";
    let loader = "<script>(()=>{/*loader*/})()</script>";
    let lazy = LazyHead {
        elements: &["x-stage"],
        loader_tag: loader,
        prunable_import_map_tag: Some(import_map),
    };
    let card_css = stylesheet_link("/assets/card.1.css", "CARD=");
    let hero_css = "<style>.hero_abcdef{color:red}</style>";

    let scripts_raw = page_scripts_list_with_lazy(&[chart, menu], Some(lazy));
    let styles_raw = page_styles_list(&[
        PageStyle { classes: &["card_123456"], tag: &card_css },
        PageStyle { classes: &["hero_abcdef"], tag: hero_css },
    ]);
    let pruner = PagePruner::read(Some(&scripts_raw), Some(&styles_raw));

    let head = format!("{import_map}{loader}{}{}{card_css}{hero_css}", chart.head_tag(), menu.head_tag());

    // 1. Modified page: drops unused scripts, lazy head, and styles in exactly 1 heap allocation.
    let modified_page = build_page(32_000, &head, "<p>plain</p>");
    let (res, allocs, bytes) = measure_allocs(|| pruner.drop_unused("index.html", &modified_page));
    let out = res.expect("should prune unused scripts, lazy head, and styles");
    assert!(!out.contains(&chart.head_tag()) && !out.contains(&menu.head_tag()));
    assert!(!out.contains(loader) && !out.contains(import_map));
    assert!(!out.contains(&card_css) && !out.contains(hero_css));
    assert_eq!(allocs, 1, "expected exactly 1 allocation on modified page, got {allocs} ({bytes} B)");
    assert_eq!(bytes, out.len(), "expected exact output String capacity allocation");

    // 2. Unchanged page (all scripts and styles used): 0 heap allocations.
    let all_used_page = build_page(
        32_000,
        &head,
        "<x-chart class=\"card_123456\"></x-chart><x-menu class=\"hero_abcdef\"></x-menu><x-stage></x-stage>",
    );
    let (res, allocs, bytes) = measure_allocs(|| pruner.drop_unused("index.html", &all_used_page));
    assert_eq!(res, None);
    assert_eq!(allocs, 0, "expected 0 allocations on unchanged page (all used), got {allocs} ({bytes} B)");
    assert_eq!(bytes, 0, "expected 0 bytes allocated on unchanged page (all used), got {bytes} B");

    // 3. Unchanged page (no listed tags present in HTML): 0 heap allocations.
    let no_tags_page = build_page(32_000, "", "<p>plain</p>");
    let (res, allocs, bytes) = measure_allocs(|| pruner.drop_unused("index.html", &no_tags_page));
    assert_eq!(res, None);
    assert_eq!(allocs, 0, "expected 0 allocations on unchanged page (no tags), got {allocs} ({bytes} B)");
    assert_eq!(bytes, 0, "expected 0 bytes allocated on unchanged page (no tags), got {bytes} B");
}
