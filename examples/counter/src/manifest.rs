//! The manifest: one page and one form.

use hermet::{App, Form, Page};

use crate::{counter, pages};

pub fn app() -> App {
    App::new(hermet::generated!())
        // The page's HTML is the same for everyone and stays cached until the next deploy. The number is not in it:
        // the Server Island "count" (src/pages/home.rs) asks the object for it on every request
        .page(Page::at("/", pages::home::load).until_deploy())
        // The form posts to the page's own path. Hermet checks the Origin before calling the handler
        .form(Form::at("/", counter::add))
}
