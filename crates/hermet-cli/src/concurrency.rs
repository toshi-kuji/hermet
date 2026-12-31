//! Bounded concurrency for independent Cloudflare API requests.

use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Mutex,
};

/// Maximum number of independent Cloudflare API requests run concurrently in one batch.
pub(crate) const MAX_API_CONCURRENCY: usize = 4;

/// Runs `f` over `items` with at most [`MAX_API_CONCURRENCY`] scoped worker threads, preserving input order.
/// Skips thread spawning for 0 or 1 item, stops unstarted items on error, waits for in-flight items to finish,
/// and returns either all results in input order or `(lowest_index_error, completed_flags)` where
/// `completed_flags[i]` is `true` iff `items[i]` completed with `Ok`.
pub(crate) fn run_bounded_outcomes<'a, T, R, E, F>(items: &'a [T], f: F) -> Result<Vec<R>, (E, Vec<bool>)>
where
    T: Sync,
    R: Send,
    E: Send,
    F: Fn(&'a T) -> Result<R, E> + Sync,
{
    match items.len() {
        0 => return Ok(Vec::new()),
        1 => return f(&items[0]).map(|r| vec![r]).map_err(|err| (err, vec![false])),
        _ => {}
    }
    let workers = items.len().min(MAX_API_CONCURRENCY);
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let first_err: Mutex<Option<(usize, E)>> = Mutex::new(None);
    let results: Mutex<Vec<Option<R>>> = Mutex::new((0..items.len()).map(|_| None).collect());

    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    if failed.load(Ordering::Acquire) {
                        break;
                    }
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(idx) else {
                        break;
                    };
                    match f(item) {
                        Ok(val) => {
                            results.lock().unwrap()[idx] = Some(val);
                        }
                        Err(err) => {
                            failed.store(true, Ordering::Release);
                            keep_lowest(&mut first_err.lock().unwrap(), idx, err);
                            break;
                        }
                    }
                }
            });
        }
    });

    let results = results.into_inner().unwrap();
    if let Some((_, err)) = first_err.into_inner().unwrap() {
        let completed = results.into_iter().map(|r| r.is_some()).collect();
        return Err((err, completed));
    }
    Ok(results.into_iter().map(|r| r.expect("every item completed without error")).collect())
}

/// Runs `f` over `items` with at most [`MAX_API_CONCURRENCY`] scoped worker threads, preserving input order.
/// Skips thread spawning for 0 or 1 item, stops unstarted items on error, waits for in-flight items to finish,
/// and returns the lowest-index error deterministically when multiple in-flight items fail.
pub(crate) fn run_bounded<'a, T, R, E, F>(items: &'a [T], f: F) -> Result<Vec<R>, E>
where
    T: Sync,
    R: Send,
    E: Send,
    F: Fn(&'a T) -> Result<R, E> + Sync,
{
    run_bounded_outcomes(items, f).map_err(|(err, _)| err)
}

/// Keeps the error of the lowest index in `slot`, whichever order the errors come in.
pub(crate) fn keep_lowest<E>(slot: &mut Option<(usize, E)>, idx: usize, err: E) {
    if slot.as_ref().is_none_or(|(best, _)| idx < *best) {
        *slot = Some((idx, err));
    }
}
