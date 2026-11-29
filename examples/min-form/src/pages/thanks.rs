//! Where the form sends the browser after a message was accepted (303).

pub struct ThanksView;
hermet::template!(ThanksView, "pages/thanks.html");

#[cfg(target_arch = "wasm32")]
pub async fn load() -> hermet::Result<ThanksView> {
    Ok(ThanksView)
}
