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
    caption: String,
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
    let bucket = ctx.bindings().r2(bindings::PHOTOS)?;
    let stored = bucket.list().prefix("photos/").limit(30).execute().await?;
    let mut photos = Vec::new();
    for object in stored.objects() {
        let key = object.key();
        let caption = match key.strip_prefix("photos/") {
            Some(id) => match bucket.get(format!("captions/{id}")).execute().await? {
                Some(sidecar) => match sidecar.body() {
                    Some(body) => body.text().await?,
                    None => String::new(),
                },
                None => String::new(),
            },
            None => String::new(),
        };
        photos.push(PhotoView {
            photo: images::PHOTOS.src(&key)?,
            photo_srcset: images::PHOTOS.srcset(&key)?,
            caption,
        });
    }
    Ok(Markup::of(&Photos {
        photos: Markup::each(photos),
    }))
}
