//! Member offers: one Shared Renderer per member type (plan 7.3, P6 in 5.7).
//! The Load reads the member type (`ctx.member()`) and renders different HTML per type. There is one cache entry per member type.
//! It does not take the User (who it is). Everyone of the same type gets the same HTML.

use hermet::{context, Markup, MemberPageBody, PageBody, Result};

use crate::{
    components::{framed, PageView},
    members::VIP,
};

pub struct OffersView {
    title: &'static str,
    list: Markup,
    member: &'static str,
    rendered_at: String,
}
hermet::template!(OffersView, "pages/offers.html");

pub struct VipOffers;
hermet::template!(VipOffers, "pages/offers/vip.html");

pub struct RegularOffers;
hermet::template!(RegularOffers, "pages/offers/regular.html");

impl PageView for OffersView {
    fn title(&self) -> String {
        self.title.to_string()
    }
}

/// The page body. It is per_member, so the manifest adds only_for.
pub fn page() -> MemberPageBody {
    framed(PageBody::per_member(load))
}

pub async fn load(ctx: context::MemberPage) -> Result<Option<OffersView>> {
    let list = match ctx.member() {
        m if m == VIP => Markup::of(&VipOffers),
        _ => Markup::of(&RegularOffers),
    };
    let view = OffersView {
        title: "Member offers",
        list,
        member: ctx.member().name(),
        rendered_at: worker::Date::now().to_string(),
    };
    Ok(Some(view))
}
