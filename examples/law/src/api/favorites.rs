//! Favorite articles. This is user data, a table of the site's one database, read and written from `Deps` (plan chapter 13, D27).
use hermet::{context, login_location, Bindings, FormData, LocalUrl, Redirect, Reject, Url};
use serde::{Deserialize, Serialize};

/// Name of the D1 binding for user data.
pub const DB: hermet::D1 = crate::bindings::DB;

#[derive(Deserialize)]
struct Num {
    num: String,
}

/// Whether the user has the article in their favorites.
pub async fn is_favorite(
    bindings: &Bindings,
    user: &str,
    slug: &str,
    num: &str,
) -> worker::Result<bool> {
    let row: Option<Num> = bindings
        .d1(DB)?
        .prepare("SELECT num FROM favorites WHERE user_id = ? AND slug = ? AND num = ?")
        .bind(&[user.into(), slug.into(), num.into()])?
        .first(None)
        .await?;
    Ok(row.is_some())
}

/// The article numbers the user has in their favorites for the statute.
pub async fn nums(bindings: &Bindings, user: &str, slug: &str) -> worker::Result<Vec<String>> {
    let rows: Vec<Num> = bindings
        .d1(DB)?
        .prepare("SELECT num FROM favorites WHERE user_id = ? AND slug = ? ORDER BY added_at")
        .bind(&[user.into(), slug.into()])?
        .all()
        .await?
        .results()?;
    Ok(rows.into_iter().map(|r| r.num).collect())
}

/// Form: `POST /favorites/toggle` (slug, num) → adds or removes the favorite and redirects 303 to the article page. Guests go to the login page.
/// 400 if the article does not exist (checked against the statute tables, which this handler only reads).
pub async fn toggle(ctx: context::Form, form: FormData) -> Result<Redirect, Reject> {
    let slug = form.get("slug").ok_or(Reject::BadRequest)?;
    let num = form.get("num").ok_or(Reject::BadRequest)?;
    if !crate::laws::exists(ctx.shared(), slug, num).await? {
        return Err(Reject::BadRequest);
    }
    let back = LocalUrl::new(&format!("/law/{slug}/{num}")).ok_or(Reject::BadRequest)?;
    let Some(s) = ctx.session() else {
        let login = Url::local("/login").expect("a same-site path");
        return Ok(Redirect::to(
            LocalUrl::new(&login_location(&login, back.as_str())).ok_or(Reject::BadRequest)?,
        ));
    };
    let db = ctx.bindings().d1(DB)?;
    let user = s.user.id.as_str();
    if is_favorite(ctx.bindings(), user, slug, num).await? {
        db.prepare("DELETE FROM favorites WHERE user_id = ? AND slug = ? AND num = ?")
            .bind(&[user.into(), slug.into(), num.into()])?
            .run()
            .await?;
    } else {
        db.prepare(
            "INSERT OR IGNORE INTO favorites (user_id, slug, num, added_at) VALUES (?, ?, ?, ?)",
        )
        .bind(&[
            user.into(),
            slug.into(),
            num.into(),
            (worker::Date::now().as_millis() as f64).into(),
        ])?
        .run()
        .await?;
    }
    Ok(Redirect::to(back))
}

/// Response of the GET API.
#[derive(Serialize)]
pub struct Favorites {
    slug: String,
    nums: Vec<String>,
}

/// GET API: `GET /api/favorites?slug=kenpo` → the article numbers the user has in their favorites for the statute (plan 12.1, D32 stage 1).
/// An example of returning on-open data (9.1) from a read-only GET. Guests get 401; 400 without slug. It only reads; it writes nothing.
pub async fn list(ctx: context::ApiGet) -> Result<Favorites, Reject> {
    let slug = ctx
        .query()
        .get("slug")
        .filter(|s| !s.is_empty())
        .ok_or(Reject::BadRequest)?;
    let s = ctx.session().ok_or(Reject::Login)?;
    let nums = nums(ctx.bindings(), &s.user.id, slug).await?;
    Ok(Favorites {
        slug: slug.to_string(),
        nums,
    })
}
