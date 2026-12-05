//! The manifest: two pages and one form.

use hermet::{App, Form, Limit, Page};

use crate::{bindings::BRAKE, contact, pages};

pub fn app() -> App {
    App::new(hermet::generated!())
        // The pages show only what is deployed with the code, so they stay cached until the next deploy
        .page(Page::at("/", pages::home::load).until_deploy())
        .page(Page::at("/thanks", pages::thanks::load).until_deploy())
        // The form posts to the page's own path. Hermet checks the Origin before calling the handler.
        // The brake is counted per client (the connecting IP of a guest): one client that floods the form gets 429
        // before the body is read. The number of emails is held by the count in D1, in the handler
        .form(Form::at("/", contact::receive).limit(Limit::brake(BRAKE).per_client()))
}
