//! The manifest: one page, the handler of incoming email, and the consumer of the queue.

use hermet::{App, Cache, Page};

use crate::bindings::{DB, READ};
use crate::{inbox, pages};

pub fn app() -> App {
    App::new(hermet::generated!())
        // The page reads the table from here; the handler and the consumer write it
        .shared_d1(DB)
        .page(Page::at("/", pages::home::load).cache(Cache::None))
        // One handler for every address that brings email here
        .incoming_email(inbox::receive)
        .consumer(READ, inbox::read)
}
