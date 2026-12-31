//! Read-aloud audio for articles (per-user files; plan 12.1, D32 stage 3). Only members can get it.
//! The audio lives in the R2 `AUDIO` under the name `{slug}/{num}.mp3` (put there by the admin; in this sample only Article 1 of the Constitution of Japan).
//! On every Range request, Hermet checks the normal session and only_for before calling this.
use hermet::{context, File, FileKind, Reject, Result};

/// Entry point for checks (tests/audio.mjs): `/checks/private-default`. A `logged_in(…)` route, for any member type.
/// Returns a small CSV to logged-in users. For guests, Hermet returns 401 without calling this (login is required by default).
pub async fn private_default(
    ctx: context::LoggedInApiGet,
) -> std::result::Result<Option<File>, Reject> {
    Ok(Some(
        File::bytes(
            FileKind::Csv,
            format!("user\n{}\n", ctx.session().user.id).into_bytes(),
        )
        .download_as("me.csv"),
    ))
}

/// `GET /audio-shared/{slug}/{num}`: the same read-aloud for everyone (`Api::get(shared(…), …)`; cached by the Shared Renderer, which also handles Range).
/// Reads the public audio (`shared/{slug}/{num}.mp3`), separate from the members-only audio (`{slug}/{num}.mp3`). 404 for articles that do not exist.
pub async fn shared(ctx: context::SharedApiGet) -> Result<Option<File>> {
    let slug = ctx.params().require("slug")?;
    let num = ctx.params().require("num")?;
    if !crate::laws::exists(ctx.shared(), slug, num).await? {
        return Ok(None);
    }
    Ok(Some(File::r2(
        FileKind::Mpeg,
        BUCKET,
        &format!("{SHARED_PREFIX}{slug}/{num}.mp3"),
    )))
}

/// Name of the R2 binding for audio.
pub const BUCKET: hermet::R2 = crate::bindings::AUDIO;

/// Key prefix of the files everyone may read (`App::shared_r2` in manifest.rs).
pub const SHARED_PREFIX: &str = "shared/";

/// `GET /checks/audio-outside`: for checks. A wrong public entry point that returns a key outside the location declared with `App::shared_r2`.
/// Hermet returns 500 without reading it. The key does not exist (outside/check.mp3), so if the protection were gone the result would be 404,
/// and members-only audio would never be served.
pub async fn outside(_ctx: context::SharedApiGet) -> Result<Option<File>> {
    Ok(Some(File::r2(FileKind::Mpeg, BUCKET, "outside/check.mp3")))
}

/// `GET /audio/{slug}/{num}`: the read-aloud for the article. 404 for articles that do not exist (checked against the shared data). If there is no audio yet, Hermet returns 404.
pub async fn article(ctx: context::LoggedInApiGet) -> std::result::Result<Option<File>, Reject> {
    let slug = ctx.params().require("slug")?;
    let num = ctx.params().require("num")?;
    if !crate::laws::exists(ctx.shared(), slug, num).await? {
        return Ok(None);
    }
    Ok(Some(File::r2(
        FileKind::Mpeg,
        BUCKET,
        &format!("{slug}/{num}.mp3"),
    )))
}
