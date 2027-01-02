//! The page: a picture from assets/, the form, and the photos. The photos are a Server Island: a new one is there at once.

use hermet::{context, Markup, Srcset, Url};

use crate::{bindings, images};

pub struct HomeView {
    harbor: Url,
    harbor_srcset: Srcset,
}
hermet::template!(HomeView, "pages/home.html", islands { "photos": crate::pages::home::photos });

struct Photos {
    photos: Markup,
}
hermet::template!(Photos, "pages/home/photos.html");

struct PhotoView {
    photo: Url,
    photo_srcset: Srcset,
}
hermet::template!(PhotoView, "pages/home/photo.html");

pub async fn load() -> hermet::Result<HomeView> {
    let harbor = hermet::asset_url!("img/harbor.jpg");
    Ok(HomeView {
        harbor_srcset: images::PICTURES.srcset(&harbor)?,
        harbor: images::PICTURES.src(&harbor)?,
    })
}

pub async fn photos(ctx: context::ServerIsland) -> hermet::Result<Markup> {
    let stored = ctx
        .bindings()
        .r2(bindings::PHOTOS)?
        .list()
        .prefix("photos/")
        .limit(30)
        .execute()
        .await?;
    let mut photos = Vec::new();
    for object in stored.objects() {
        let key = object.key();
        photos.push(PhotoView {
            photo: images::PHOTOS.src(&key)?,
            photo_srcset: images::PHOTOS.srcset(&key)?,
        });
    }
    Ok(Markup::of(&Photos {
        photos: Markup::each(photos),
    }))
}
