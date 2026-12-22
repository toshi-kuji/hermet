//! The manifest: one page, one form, and the consumers of the two queues.

use hermet::{App, Cache, Form, Limit, Page};

use crate::bindings::{BRAKE, GIVEN_UP, LOG, RUN};
use crate::{jobs, pages};

pub fn app() -> App {
    App::new(hermet::generated!())
        // The page reads the jobs from here (Shared::all); the form and the consumers write them
        .shared_d1(LOG)
        // The jobs move on after the form's response, so the page is checked with the Shared Renderer before every use
        .page(Page::at("/", pages::home::load).cache(Cache::None))
        // The form posts to the page's own path. Hermet checks the Origin before calling the handler.
        // The brake is counted per client (the connecting IP of a guest): one client that floods the form gets 429
        .form(Form::at("/", jobs::enqueue).limit(Limit::brake(BRAKE).per_client()))
        // One call per message. The type of the message is the handler's first argument (jobs::Job)
        .consumer(RUN, jobs::run)
        .consumer(GIVEN_UP, jobs::give_up)
}
