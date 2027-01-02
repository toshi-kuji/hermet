//! The form's handler, which stores a photo, and the API that shows one.

use hermet::{
    context, File, FileKind, FormData, FormInput, InvalidPage, LocalUrl, Redirect, Reject, SentFile,
};

use crate::bindings::{DB, PHOTOS};
use crate::pages::home::{HomeView, ProblemField};

#[derive(FormInput)]
struct Photo {
    #[field(required, max = 100)]
    caption: String,
}

/// The kinds of picture this site takes, told by the bytes a file begins with: what the browser says is not used
fn picture(first: &[u8]) -> Option<FileKind> {
    match first {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some(FileKind::Png),
        [0xff, 0xd8, 0xff, ..] => Some(FileKind::Jpeg),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(FileKind::Webp),
        _ => None,
    }
}

/// `POST /`: the caption is checked first, then the file. A form that is refused shows the page again with what was
/// typed. The file has to be chosen again: a page cannot fill in a file field.
pub async fn add(ctx: context::Form, form: FormData, file: SentFile) -> Result<Redirect, Reject> {
    let refused = |field: ProblemField, why: &str| {
        Err(Reject::Invalid(InvalidPage::of(&HomeView::refused(
            form.get("caption").unwrap_or(""),
            field,
            why,
        ))))
    };
    let Ok(photo) = form.read::<Photo>()? else {
        return refused(
            ProblemField::Caption,
            "Write a caption of 1 to 100 characters.",
        );
    };
    let file = match file {
        SentFile::File(file) => file,
        SentFile::Nothing => return refused(ProblemField::Photo, "Choose a photo."),
        SentFile::TooLarge => {
            return refused(
                ProblemField::Photo,
                "The photo is too large: at most 10 MB.",
            );
        }
    };
    let Some(kind) = picture(file.first_bytes()) else {
        return refused(
            ProblemField::Photo,
            "The photo has to be a PNG, JPEG or WebP file.",
        );
    };

    let id = file.random_name()?;
    file.store(&format!("photos/{id}"), kind).await?;
    // If this fails, the answer is an Err, and Hermet deletes the stored file again
    ctx.bindings()
        .d1(DB)?
        .prepare("INSERT INTO photos (id, caption, type) VALUES (?1, ?2, ?3)")
        .bind(&[id.into(), photo.caption.into(), kind.content_type().into()])?
        .run()
        .await?;
    Ok(Redirect::to(LocalUrl::new("/").ok_or(Reject::BadRequest)?))
}

/// `GET /photos/{id}`: the file, as the kind it was stored with.
pub async fn show(ctx: context::SharedApiGet) -> hermet::Result<Option<File>> {
    let id = ctx.params().require("id")?;
    let row = ctx
        .shared()
        .first::<Stored>(DB, "SELECT type FROM photos WHERE id = ?1", &[id.into()])
        .await?;
    Ok(row
        .and_then(|row| FileKind::from_content_type(&row.kind))
        .map(|kind| File::r2(kind, PHOTOS, &format!("photos/{id}"))))
}

#[derive(serde::Deserialize)]
struct Stored {
    #[serde(rename = "type")]
    kind: String,
}
