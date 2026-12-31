//! Sample login and logout. This is not real authentication (you only enter a name).
//! Hermet creates the session (an unguessable ID in the cookie, the contents in KV; plan 7.3, D9).

use hermet::{context, FormData, InvalidPage, LocalUrl, Redirect, Reject, User};

use crate::session::{member_for, valid_name};

/// `POST /login` (name, next, logout_others) → starts a session and returns 303 to the original page (next).
/// next can be tampered with from outside, so only same-site paths are accepted.
pub async fn login(ctx: context::Form, form: FormData) -> Result<Redirect, Reject> {
    let next_param = form.get("next").and_then(LocalUrl::new);
    let logout_others = form.get("logout_others") == Some("1");
    let raw_name = form.get("name").unwrap_or_default();
    let name = raw_name.trim();
    if !valid_name(name) {
        return Err(Reject::Invalid(InvalidPage::in_layout(
            crate::pages::login::LoginView::invalid(raw_name, next_param.as_ref(), logout_others),
            crate::components::layout,
        )));
    }
    let next = next_param.unwrap_or_else(|| LocalUrl::new("/members").expect("same-site path"));
    // The administrator is recognised by the secret name, and gets a fixed user ID: the name is not written anywhere
    // (src/api/admin.rs)
    let is_admin = crate::api::admin::admin_name(&ctx).is_some_and(|admin| admin == name);
    let user = User {
        id: if is_admin {
            crate::api::admin::ADMIN_ID.to_string()
        } else {
            name.to_string()
        },
    };
    // "Log out of other devices": revoke all of the user's sessions, then log in again (plan 7.3, D37).
    // Calling start right after revoke_user in the same handler does not revoke the new session (Hermet creates it with a time after the marker)
    if logout_others {
        ctx.sessions().revoke_user(&user).await?;
    }
    let cookie = ctx.sessions().start(user, member_for(name), &[]).await?;
    Ok(Redirect::to(next).set_cookie(cookie))
}

/// `POST /logout` → ends the session and returns 303 to the login page.
pub async fn logout(ctx: context::Form, _form: FormData) -> Result<Redirect, Reject> {
    let cookie = ctx.sessions().end().await?;
    Ok(Redirect::to(LocalUrl::new("/login").expect("same-site path")).set_cookie(cookie))
}
