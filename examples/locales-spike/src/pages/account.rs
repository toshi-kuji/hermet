use hermet::{context, Result};

use crate::lang::Lang;

pub struct AccountView {
    lang: &'static str,
    dir: &'static str,
    hello: &'static str,
    member: &'static str,
}
hermet::template!(AccountView, "pages/account.html");

pub async fn load(ctx: context::MemberPage<Lang>) -> Result<AccountView> {
    let lang = ctx.locale();
    Ok(AccountView { lang: lang.tag(), dir: lang.dir().as_str(), hello: lang.hello(), member: ctx.member().name() })
}
