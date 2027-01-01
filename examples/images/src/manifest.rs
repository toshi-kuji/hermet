use hermet::{App, BodyLimit, Form, Limit, Page, Upload};

use crate::bindings::{BRAKE, PHOTOS};
use crate::{images, pages, upload};

pub fn app() -> App {
    App::new(hermet::generated!())
        .page(Page::at("/", pages::home::load).until_deploy())
        .page(Page::at("/harbor", pages::harbor::load).prerender())
        .form(
            Form::upload(
                "/",
                Upload::to(PHOTOS, "photo", BodyLimit::mib(10)),
                upload::add,
            )
            .limit(Limit::brake(BRAKE).per_client()),
        )
        // Everyone may see what is made from the photos under photos/. Nothing else in the bucket is an image of the site
        .shared_r2(PHOTOS, "photos/")
        .images(images::PHOTOS)
        .images(images::PICTURES)
}
