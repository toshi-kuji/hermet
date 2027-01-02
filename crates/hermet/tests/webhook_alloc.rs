use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

use hermet::{hmac_sha256, verify_stripe, WEBHOOK_BODY_LIMIT};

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

fn stripe_header(secret: &str, timestamp: u64, body: &[u8]) -> String {
    let mut signed = format!("{timestamp}.").into_bytes();
    signed.extend_from_slice(body);
    format!(
        "t={timestamp},v1={}",
        hermet_syntax::hex(&hmac_sha256(secret.as_bytes(), &signed))
    )
}

#[test]
fn webhook_hmac_and_verify_stripe_do_not_allocate_for_payload() {
    let small_body = b"small-payload";
    let large_body = vec![b'x'; WEBHOOK_BODY_LIMIT];
    let secret = "whsec_test_secret";
    let now = 1_800_000_000u64;

    // hmac_sha256 performs zero heap allocations regardless of payload or key size
    let (mac, allocs, bytes) = count_allocs(|| hmac_sha256(secret.as_bytes(), &large_body));
    assert_eq!(allocs, 0, "webhook::hmac_sha256 allocated {allocs} times");
    assert_eq!(bytes, 0);
    assert_eq!(
        mac,
        hermet_syntax::hmac_sha256(secret.as_bytes(), &large_body)
    );

    let long_secret = vec![0xaau8; 131];
    let (_, allocs, bytes) = count_allocs(|| hmac_sha256(&long_secret, &large_body));
    assert_eq!(
        allocs, 0,
        "webhook::hmac_sha256 (long key) allocated {allocs} times"
    );
    assert_eq!(bytes, 0);

    // verify_stripe allocates zero heap bytes proportional to the 1 MiB body
    let small_header = stripe_header(secret, now, small_body);
    let large_header = stripe_header(secret, now, &large_body);

    let (small_res, small_allocs, small_bytes) =
        count_allocs(|| verify_stripe(Some(&small_header), small_body, &[secret], now));
    assert_eq!(small_res, Ok(()));

    let (large_res, large_allocs, large_bytes) =
        count_allocs(|| verify_stripe(Some(&large_header), &large_body, &[secret], now));
    assert_eq!(large_res, Ok(()));

    assert_eq!(
        large_allocs, small_allocs,
        "verify_stripe performed extra allocations for 1 MiB body: small={small_allocs}, large={large_allocs}"
    );
    assert_eq!(
        large_bytes, small_bytes,
        "verify_stripe allocated heap memory for 1 MiB body: small={small_bytes} B, large={large_bytes} B"
    );
    assert!(
        large_bytes < 1024,
        "verify_stripe allocated unexpectedly large heap memory: {large_bytes} bytes"
    );
}
