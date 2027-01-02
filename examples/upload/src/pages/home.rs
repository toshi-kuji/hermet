//! The page: the form, and the photos. The photos are a Server Island: a new one is there at once.

use hermet::{context, Markup};

use crate::bindings::DB;

const CAPTION_ERROR_ID: &str = "caption-error";
const PHOTO_ERROR_ID: &str = "photo-error";

#[derive(Clone, Copy)]
pub enum ProblemField {
    Caption,
    Photo,
}

impl ProblemField {
    fn error_id(self) -> &'static str {
        match self {
            ProblemField::Caption => CAPTION_ERROR_ID,
            ProblemField::Photo => PHOTO_ERROR_ID,
        }
    }
}

pub struct HomeView {
    caption: String,
    caption_invalid: &'static str,
    caption_described_by: &'static str,
    photo_invalid: &'static str,
    photo_described_by: &'static str,
    problem: Markup,
}
hermet::template!(HomeView, "pages/home.html", islands { "photos": crate::pages::home::photos });

struct Problem {
    id: &'static str,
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
    /// The initial page with an empty form and no problem.
    pub fn fresh() -> Self {
        HomeView {
            caption: String::new(),
            caption_invalid: "false",
            caption_described_by: "",
            photo_invalid: "false",
            photo_described_by: "",
            problem: Markup::empty(),
        }
    }

    /// The page for a form that was refused: the caption as it was typed, which field failed, and the reason
    pub fn refused(caption: &str, field: ProblemField, why: &str) -> Self {
        let error_id = field.error_id();
        let (caption_invalid, caption_described_by, photo_invalid, photo_described_by) = match field
        {
            ProblemField::Caption => ("true", error_id, "false", ""),
            ProblemField::Photo => ("false", "", "true", error_id),
        };
        HomeView {
            caption: caption.to_string(),
            caption_invalid,
            caption_described_by,
            photo_invalid,
            photo_described_by,
            problem: Markup::of(&Problem {
                id: error_id,
                why: why.to_string(),
            }),
        }
    }
}

pub async fn load() -> hermet::Result<HomeView> {
    Ok(HomeView::fresh())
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

#[cfg(test)]
mod tests {
    use hermet::Template;

    use super::{HomeView, ProblemField};

    #[test]
    fn fresh_and_refused_views_render_accessible_error_state() {
        let fresh = HomeView::fresh().to_html();
        assert!(
            fresh.contains(
                r#"<input id="caption" name="caption" value="" required maxlength="100" aria-invalid="false" aria-describedby="">"#
            ),
            "{fresh}"
        );
        assert!(
            fresh.contains(
                r#"<input id="photo" type="file" name="photo" accept="image/png,image/jpeg,image/webp" required aria-invalid="false" aria-describedby="">"#
            ),
            "{fresh}"
        );
        assert!(!fresh.contains(r#"role="alert""#), "{fresh}");

        let caption_refused = HomeView::refused(
            "<b>too long</b>",
            ProblemField::Caption,
            "Write a caption of 1 to 100 characters.",
        )
        .to_html();
        assert!(
            caption_refused.contains(
                r#"<p class="problem" id="caption-error" role="alert">Write a caption of 1 to 100 characters.</p>"#
            ),
            "{caption_refused}"
        );
        assert!(
            caption_refused.contains(
                r#"<input id="caption" name="caption" value="&lt;b&gt;too long&lt;/b&gt;" required maxlength="100" aria-invalid="true" aria-describedby="caption-error">"#
            ),
            "{caption_refused}"
        );
        assert!(
            caption_refused.contains(
                r#"<input id="photo" type="file" name="photo" accept="image/png,image/jpeg,image/webp" required aria-invalid="false" aria-describedby="">"#
            ),
            "{caption_refused}"
        );

        let photo_refused =
            HomeView::refused("kept", ProblemField::Photo, "Choose a photo.").to_html();
        assert!(
            photo_refused.contains(
                r#"<p class="problem" id="photo-error" role="alert">Choose a photo.</p>"#
            ),
            "{photo_refused}"
        );
        assert!(
            photo_refused.contains(
                r#"<input id="caption" name="caption" value="kept" required maxlength="100" aria-invalid="false" aria-describedby="">"#
            ),
            "{photo_refused}"
        );
        assert!(
            photo_refused.contains(
                r#"<input id="photo" type="file" name="photo" accept="image/png,image/jpeg,image/webp" required aria-invalid="true" aria-describedby="photo-error">"#
            ),
            "{photo_refused}"
        );
    }
}
