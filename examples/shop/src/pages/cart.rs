//! The cart page. The contents differ per user, so the Shared Renderer is only the frame; a Server Island (cart-detail) streams the contents.
//! This is a "page where the personal part is the main content" in plan 3.2.

use hermet::{context, BundledPageBody, PageBody, Result};

use crate::components::{framed, PageView};

pub struct CartView;
// The Server Island (cart-detail) is wired to its placeholder in cart.html; `framed` (.layout) brings it with the view
hermet::template!(CartView, "pages/cart.html", islands { "cart-detail": crate::components::cart_detail::render });

impl PageView for CartView {
    fn title(&self) -> String {
        "Cart".to_string()
    }
}

/// The page body: the Load, put in the common frame (plan 5.4). The Server Island comes with `CartView` (its `islands { … }`).
pub fn page() -> BundledPageBody {
    framed(PageBody::bundled(load))
}

pub async fn load(_ctx: context::BundledPage) -> Result<Option<CartView>> {
    Ok(Some(CartView))
}
