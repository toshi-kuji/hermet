//! User settings (plan 5.7, D28, D30). Settings are stored in the session, and the Gate's `redirect_with` reads them.

use hermet::{Deps, FormData, Redirect, Reject, Session, LocalUrl};

use crate::pages::product_list::LIST_SETTING;

/// `POST /settings/list` (list=in-stock or all) → saves the setting and returns 303 to `/products`.
/// The Gate then routes `/products` according to the saved setting. Users who are not signed in go to the login page.
pub async fn list(deps: Deps, _session: Option<Session>, form: FormData) -> Result<Redirect, Reject> {
    let value = form.get("list").filter(|v| matches!(*v, "in-stock" | "all")).ok_or(Reject::BadRequest)?;
    deps.sessions().set(LIST_SETTING, value).await?;
    Ok(Redirect::to(LocalUrl::new("/products").expect("same-site path")))
}
