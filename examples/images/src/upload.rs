//! The form's handler: it stores the photo as it was sent, and does nothing to it.

use hermet::{context, FileKind, FormData, LocalUrl, Redirect, Reject, SentFile};

/// The kinds of picture this site takes, told by the bytes a file begins with: what the browser says is not used
fn picture(first: &[u8]) -> Option<FileKind> {
    match first {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some(FileKind::Png),
        [0xff, 0xd8, 0xff, ..] => Some(FileKind::Jpeg),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(FileKind::Webp),
        _ => None,
    }
}

/// `POST /`. The key is the name of the photo on the page: there is no database.
pub async fn add(_: context::Form, _: FormData, file: SentFile) -> Result<Redirect, Reject> {
    let SentFile::File(file) = file else {
        return Err(Reject::BadRequest);
    };
    let kind = picture(file.first_bytes()).ok_or(Reject::BadRequest)?;
    // A new name for each photo: the images made from one never stand for another
    let key = format!("photos/{}", file.random_name()?);
    file.store(&key, kind).await?;
    Ok(Redirect::to(LocalUrl::new("/").ok_or(Reject::BadRequest)?))
}
