//! The App manifest (plan 5.4): where each page is rendered, and the shared data.

use hermet::{App, Cache, Page};

use crate::bindings::{NOTICES, STATUS_DB};
use crate::{job, pages};

/// The tag of the cached status page: the job purges by it
pub const STATUS_TAG: &str = "status";

pub fn app() -> App {
    App::new(hermet::generated!())
        // Shared data: the states in D1 (Shared::all), the incident texts in KV (Shared::kv_json). Pages only read them
        .shared_d1(STATUS_DB)
        .shared_kv(NOTICES)
        // A purge the job asks for goes into a queue in the shared-data D1; the same scheduled run processes it
        .purge_queue(STATUS_DB)
        .cron(job::take_snapshot)
        // At build time: finished HTML in Static Assets. A URL that was not generated is a 404 without calling Load
        .page(Page::at("/help/{topic}", pages::help::load).prerender_each(pages::help::paths))
        // On request, the same until the next deploy (it reads no data)
        .page(Page::at("/", pages::home::load).until_deploy())
        // On request, cached for a day, or until the weekly job purges the tag
        .page(
            Page::at("/status", pages::status::load)
                .cache(Cache::Ttl(86_400))
                .tags(|_| vec![STATUS_TAG.to_string()]),
        )
        // On request, never served stale: stored, but checked with the Shared Renderer before every use
        .page(Page::at("/status/live", pages::status::load_live).cache(Cache::None))
}
