use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    hint::black_box,
    time::Instant,
};

use hermet_syntax::{hex, hmac_sha256, sha256, sha256_reader, Sha256};

struct ThreadCountingAlloc;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
    static ALLOC_BYTES: Cell<usize> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for ThreadCountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = COUNTING.try_with(|c| {
            if c.get() {
                let _ = ALLOC_COUNT.try_with(|n| n.set(n.get() + 1));
                let _ = ALLOC_BYTES.try_with(|b| b.set(b.get() + layout.size()));
            }
        });
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = COUNTING.try_with(|c| {
            if c.get() {
                let _ = ALLOC_COUNT.try_with(|n| n.set(n.get() + 1));
                let _ = ALLOC_BYTES.try_with(|b| b.set(b.get() + new_size));
            }
        });
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: ThreadCountingAlloc = ThreadCountingAlloc;

fn count_allocs<R>(f: impl FnOnce() -> R) -> (R, usize, usize) {
    ALLOC_COUNT.with(|n| n.set(0));
    ALLOC_BYTES.with(|b| b.set(0));
    COUNTING.with(|c| c.set(true));
    let res = f();
    COUNTING.with(|c| c.set(false));
    let count = ALLOC_COUNT.with(|n| n.get());
    let bytes = ALLOC_BYTES.with(|b| b.get());
    (res, count, bytes)
}

#[test]
fn sha256_and_hmac_perform_zero_heap_allocations() {
    let payload = vec![0x5au8; 1024 * 1024];
    let long_key = vec![0xaau8; 131];

    let (digest, allocs, bytes) = count_allocs(|| sha256(&payload));
    assert_eq!(
        allocs, 0,
        "sha256 allocated {allocs} times ({bytes} bytes) on 1 MiB input"
    );
    assert_eq!(bytes, 0);
    assert_eq!(
        hex(&digest),
        "bf63d8a95fcc2e64619813aae35fdcbe871fdd9264caa3f365eb3aed0f679129"
    );

    let (stream_digest, allocs, bytes) = count_allocs(|| {
        let mut hasher = Sha256::new();
        for chunk in payload.chunks(4093) {
            hasher.update(chunk);
        }
        hasher.finalize()
    });
    assert_eq!(
        allocs, 0,
        "Sha256::update/finalize allocated {allocs} times"
    );
    assert_eq!(bytes, 0);
    assert_eq!(stream_digest, digest);

    let (reader_digest, allocs, bytes) = count_allocs(|| sha256_reader(&payload[..]).unwrap());
    assert_eq!(allocs, 0, "sha256_reader allocated {allocs} times");
    assert_eq!(bytes, 0);
    assert_eq!(reader_digest, digest);

    let (mac_short, allocs, bytes) = count_allocs(|| hmac_sha256(b"secret-key", &payload));
    assert_eq!(
        allocs, 0,
        "hmac_sha256 (short key) allocated {allocs} times ({bytes} bytes)"
    );
    assert_eq!(bytes, 0);

    let (mac_long, allocs, bytes) = count_allocs(|| hmac_sha256(&long_key, &payload));
    assert_eq!(
        allocs, 0,
        "hmac_sha256 (long key) allocated {allocs} times ({bytes} bytes)"
    );
    assert_eq!(bytes, 0);
    assert_ne!(mac_short, mac_long);
}

#[test]
#[ignore]
fn sha256_benchmark_1mib_and_48mib() {
    for (label, len, iters, expected) in [
        (
            "1 MiB",
            1024 * 1024,
            9,
            "bf63d8a95fcc2e64619813aae35fdcbe871fdd9264caa3f365eb3aed0f679129",
        ),
        (
            "48 MiB",
            48 * 1024 * 1024,
            5,
            "231f9f1142c8b428b225b4d55b804541dd2b49bbf81c9dc06d58316571db5d9c",
        ),
    ] {
        let data = vec![0x5au8; len];
        let _ = black_box(sha256(black_box(&data)));

        let (digest, allocs, bytes) = count_allocs(|| black_box(sha256(black_box(&data))));
        assert_eq!(allocs, 0);
        assert_eq!(bytes, 0);
        assert_eq!(hex(&digest), expected);

        let mut times_ms = Vec::with_capacity(iters);
        for _ in 0..iters {
            let start = Instant::now();
            let d = black_box(sha256(black_box(&data)));
            assert_eq!(d, digest);
            times_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        times_ms.sort_by(|a, b| a.total_cmp(b));
        let median = times_ms[times_ms.len() / 2];
        eprintln!(
            "BENCH {label}: median={median:.3} ms, allocs={allocs}, alloc_bytes={bytes}, digest={}",
            hex(&digest)
        );
    }
}
