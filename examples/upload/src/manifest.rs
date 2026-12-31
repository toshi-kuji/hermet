use hermet::{shared, Api, App, BodyLimit, Cache, Form, Limit, Page, Upload};

use crate::bindings::{BRAKE, DB, PHOTOS};
use crate::{pages, photos};

pub fn app() -> App {
    App::new(hermet::generated!())
        .page(Page::at("/", pages::home::load).until_deploy())
        // The file of the field "photo", up to 10 MiB, goes to the bucket PHOTOS
        .form(
            Form::upload(
                "/",
                Upload::to(PHOTOS, "photo", BodyLimit::mib(10)),
                photos::add,
            )
            .limit(Limit::brake(BRAKE).per_client()),
        )
        // An upload is not public by itself. These lines let everyone see what is under photos/
        .shared_d1(DB)
        .shared_r2(PHOTOS, "photos/")
        .api(Api::get(shared("/photos/{id}"), photos::show).cache(Cache::Ttl(3600)))
}
