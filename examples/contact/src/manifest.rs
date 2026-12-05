//! The manifest: two pages and one form.

use hermet::{App, Form, Page};

use crate::{contact, pages};

pub fn app() -> App {
    App::new(hermet::generated!())
        // The pages show only what is deployed with the code, so they stay cached until the next deploy
        .page(Page::at("/", pages::home::load).until_deploy())
        .page(Page::at("/thanks", pages::thanks::load).until_deploy())
        // The form posts to the page's own path. Hermet checks the Origin before calling the handler
        .form(Form::at("/", contact::receive))
}
