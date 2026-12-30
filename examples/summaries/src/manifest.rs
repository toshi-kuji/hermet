//! The manifest: one page, one form, and the consumers of the two queues.

use hermet::{App, Cache, Form, Limit, Page};

use crate::bindings::{BRAKE, GIVEN_UP, POSTS, SUMMARIZE};
use crate::{pages, summaries};

pub fn app() -> App {
    App::new(hermet::generated!())
        // The page reads the posts from here (Shared::all); the form and the consumers write them
        .shared_d1(POSTS)
        // A summary arrives after the form's response, so the page is checked with the Shared Renderer before every use
        .page(Page::at("/", pages::home::load).cache(Cache::None))
        // Counted per client (the connecting IP of a guest): one client that floods the form gets 429
        .form(Form::at("/", summaries::add).limit(Limit::brake(BRAKE).per_client()))
        .consumer(SUMMARIZE, summaries::summarize)
        .consumer(GIVEN_UP, summaries::give_up)
}
