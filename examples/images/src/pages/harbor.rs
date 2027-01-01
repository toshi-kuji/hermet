//! A page generated at build time, with a picture from assets/: the page is a file, and its images are made on request.

use hermet::{Srcset, Url};

use crate::images;

pub struct HarborView {
    harbor: Url,
    harbor_srcset: Srcset,
}
hermet::template!(HarborView, "pages/harbor.html");

pub async fn load() -> hermet::Result<HarborView> {
    let harbor = hermet::asset_url!("img/harbor.jpg");
    Ok(HarborView {
        harbor_srcset: images::PICTURES.srcset(&harbor)?,
        harbor: images::PICTURES.src(&harbor)?,
    })
}
