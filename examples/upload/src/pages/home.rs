//! The page: the form, and the photos. The photos are a Server Island: a new one is there at once.

use hermet::{context, Markup};

use crate::bindings::DB;

pub struct HomeView {
    caption: String,
    problem: Markup,
}
hermet::template!(HomeView, "pages/home.html", islands { "photos": crate::pages::home::photos });

struct Problem {
    why: String,
}
hermet::template!(Problem, "pages/home/problem.html");

struct Photos {
    photos: Markup,
}
hermet::template!(Photos, "pages/home/photos.html");

#[derive(serde::Deserialize)]
struct Photo {
    id: String,
    caption: String,
}
struct PhotoView {
    src: hermet::Url,
    caption: String,
}
hermet::template!(PhotoView, "pages/home/photo.html");

impl HomeView {
    /// The page for a form that was refused: the caption as it was typed, and the reason
    pub fn refused(caption: &str, why: &str) -> Self {
        HomeView {
            caption: caption.to_string(),
            problem: Markup::of(&Problem {
                why: why.to_string(),
            }),
        }
    }
}

pub async fn load() -> hermet::Result<HomeView> {
    Ok(HomeView {
        caption: String::new(),
        problem: Markup::empty(),
    })
}

pub async fn photos(ctx: context::ServerIsland) -> hermet::Result<Markup> {
    let rows = ctx
        .bindings()
        .d1(DB)?
        .prepare("SELECT id, caption FROM photos ORDER BY added DESC, id LIMIT 30")
        .all()
        .await?
        .results::<Photo>()?;
    let photos = rows.into_iter().filter_map(|p| {
        Some(PhotoView {
            src: hermet::Url::local(&format!("/photos/{}", p.id))?,
            caption: p.caption,
        })
    });
    Ok(Markup::of(&Photos {
        photos: Markup::each(photos),
    }))
}
