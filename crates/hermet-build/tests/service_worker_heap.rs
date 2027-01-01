//! A separate test executable keeps the process-wide heap counter independent
//! of concurrent hermet-build unit tests. Keep this file to a single test.
use hermet_build::{
    service_worker::{apply, Applied},
    target::ServiceWorker,
};
use hermet_syntax::{hex, sha256};
use std::fs;

const CSP: &str = "default-src 'none'; script-src 'none'; require-trusted-types-for 'script'; trusted-types 'none'";

struct TrackingAllocator;

static LIVE_BYTES: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static PEAK_BYTES: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

#[global_allocator]
static TEST_ALLOCATOR: TrackingAllocator = TrackingAllocator;

fn track_add(n: usize) {
    let cur = LIVE_BYTES.fetch_add(n as isize, std::sync::atomic::Ordering::Relaxed) + n as isize;
    PEAK_BYTES.fetch_max(cur, std::sync::atomic::Ordering::Relaxed);
}

fn track_sub(n: usize) {
    LIVE_BYTES.fetch_sub(n as isize, std::sync::atomic::Ordering::Relaxed);
}

unsafe impl std::alloc::GlobalAlloc for TrackingAllocator {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        let ptr = std::alloc::System.alloc(layout);
        if !ptr.is_null() {
            track_add(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        let ptr = std::alloc::System.alloc_zeroed(layout);
        if !ptr.is_null() {
            track_add(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        std::alloc::System.dealloc(ptr, layout);
        track_sub(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: std::alloc::Layout, new_size: usize) -> *mut u8 {
        let ptr = std::alloc::System.realloc(ptr, layout, new_size);
        if !ptr.is_null() {
            if new_size >= layout.size() {
                track_add(new_size - layout.size());
            } else {
                track_sub(layout.size() - new_size);
            }
        }
        ptr
    }
}

#[test]
fn apply_bounds_peak_live_heap_below_total_site_bytes() {
    let root = std::env::temp_dir().join(format!("hermet-sw-heap-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (out, public) = (root.join("out"), root.join("public"));
    fs::create_dir_all(public.join("static/img")).unwrap();
    fs::write(
        public.join("_headers"),
        "/static/*\n  Cache-Control: public, max-age=31536000, immutable\n",
    )
    .unwrap();

    // 24 assets * 512 KB = 12 MB
    let asset_count = 24usize;
    let asset_size = 512 * 1024;
    let mut total_site_bytes = 0u64;
    let mut img_tags = String::new();
    for a in 0..asset_count {
        let mut data = vec![b'a' + (a % 26) as u8; asset_size];
        let tag = format!("{a:06}");
        data[..tag.len()].copy_from_slice(tag.as_bytes());
        let sum = &hex(&sha256(&data))[..16];
        let rel = format!("static/img/a{a:02}.{sum}.png");
        fs::write(public.join(&rel), &data).unwrap();
        total_site_bytes += data.len() as u64;
        img_tags.push_str(&format!("<img src=\"/{rel}\">"));
    }

    // 48 in-scope pages (~128 KB each) + 48 out-of-scope pages (~128 KB each) = ~12 MB HTML
    let pad_chunk =
        "<p>Lorem ipsum dolor sit amet, consectetur adipiscing elit. Sed do eiusmod tempor.</p>\n";
    let pad = pad_chunk.repeat((128 * 1024) / pad_chunk.len());
    let mut headers = String::new();
    for i in 0..48usize {
        let dir = out.join(format!("docs/p{i:03}"));
        fs::create_dir_all(&dir).unwrap();
        let html = format!("<!doctype html><html><head><title>Doc {i}</title></head><body>{img_tags}{pad}</body></html>");
        total_site_bytes += html.len() as u64;
        fs::write(dir.join("index.html"), html).unwrap();
        headers.push_str(&format!(
            "/docs/p{i:03}/\n  content-security-policy: {CSP}\n"
        ));
    }
    for i in 0..48usize {
        let dir = out.join(format!("blog/b{i:03}"));
        fs::create_dir_all(&dir).unwrap();
        let html = format!(
            "<!doctype html><html><head><title>Blog {i}</title></head><body>{pad}</body></html>"
        );
        total_site_bytes += html.len() as u64;
        fs::write(dir.join("index.html"), html).unwrap();
        headers.push_str(&format!(
            "/blog/b{i:03}/\n  content-security-policy: {CSP}\n"
        ));
    }
    fs::write(out.join("_headers"), headers).unwrap();

    let base = LIVE_BYTES.load(std::sync::atomic::Ordering::SeqCst);
    PEAK_BYTES.store(base, std::sync::atomic::Ordering::SeqCst);

    let applied = apply(
        &out,
        &public,
        &ServiceWorker::Scope("/docs/".to_string()),
        "",
    )
    .unwrap();

    let peak = PEAK_BYTES.load(std::sync::atomic::Ordering::SeqCst);
    let peak_delta = (peak - base).max(0) as u64;

    let Applied::Stores {
        pages,
        files,
        bytes,
        ..
    } = applied
    else {
        panic!("expected Stores")
    };
    assert_eq!(pages, 48);
    assert_eq!(files, asset_count);
    assert!(bytes > (asset_count * asset_size) as u64);
    // Peak live heap delta should stay well below total site HTML + asset bytes (~24 MB)
    assert!(
        peak_delta < total_site_bytes / 3,
        "peak live heap delta ({peak_delta} bytes) was too high relative to total site size ({total_site_bytes} bytes)"
    );

    let _ = fs::remove_dir_all(&root);
}
