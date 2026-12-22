//! Members-only pages. The Gate decides whether to show them (only_for). There is one Shared Renderer, shared by everyone allowed in.
//! The Load does not know (is not given) who is viewing.

use hermet::{PageBody, Result, RouteParams, Shared};

use crate::components::{framed, PageView};

pub struct MembersView {
    title: &'static str,
    body: &'static str,
    rendered_at: String,
}
hermet::template!(MembersView, "pages/members.html");

impl PageView for MembersView {
    fn title(&self) -> String {
        self.title.to_string()
    }
}

/// Member news (REGULAR and VIP). The same Shared Renderer for everyone allowed in.
pub fn members_page() -> PageBody {
    framed(PageBody::new(members))
}

/// VIP news (VIP only).
pub fn vip_page() -> PageBody {
    framed(PageBody::new(vip))
}

pub async fn members(_shared: Shared, _params: RouteParams) -> Result<Option<MembersView>> {
    Ok(Some(MembersView {
        title: "Member news",
        body: "This month's roast is a light roast from Ethiopia. Any member can read this.",
        rendered_at: worker::Date::now().to_string(),
    }))
}

pub async fn vip(_shared: Shared, _params: RouteParams) -> Result<Option<MembersView>> {
    Ok(Some(MembersView {
        title: "VIP news",
        body: "An early look at next month's limited lot. Only VIP members can read this.",
        rendered_at: worker::Date::now().to_string(),
    }))
}
