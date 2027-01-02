//! The page: the form, and the photos. The photos are a Server Island: a new one is there at once.

use hermet::{context, FormState, Markup};

use crate::bindings::DB;

pub struct HomeView {
    caption: String,
    caption_invalid: &'static str,
    caption_described_by: String,
    photo_invalid: &'static str,
    photo_described_by: String,
    caption_error: Markup,
    photo_error: Markup,
}
hermet::template!(HomeView, "pages/home.html", islands { "photos": crate::pages::home::photos });

struct Problem {
    id: String,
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
    /// The page with the form as `state` has it: empty for `FormState::blank("")`, or with what was sent and the reason
    pub fn of(state: &FormState) -> Self {
        let problem = |id, why| Problem { id, why };
        HomeView {
            caption: state.value("caption"),
            caption_invalid: state.invalid("caption"),
            caption_described_by: state.described_by("caption", ""),
            photo_invalid: state.invalid("photo"),
            photo_described_by: state.described_by("photo", ""),
            caption_error: state.error("caption", problem),
            photo_error: state.error("photo", problem),
        }
    }
}

pub async fn load() -> hermet::Result<HomeView> {
    Ok(HomeView::of(&FormState::blank("")))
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
