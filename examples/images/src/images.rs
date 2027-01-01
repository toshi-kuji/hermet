//! The image routes, each written once: the manifest serves them, and the pages take their URLs from them.

use hermet::{Cache, ImageRoute, Url};

use crate::bindings;

/// The visitors' photos, by their key in R2. Only what is made from them is public.
pub const PHOTOS: ImageRoute = ImageRoute::r2("/photos", bindings::IMAGES, bindings::PHOTOS)
    .widths(&[400, 800, 1600])
    .cache(Cache::Ttl(86400));

/// The pictures of the site itself, in assets/. They are public as they are, so when Cloudflare Images cannot make one, the
/// original may be sent.
pub const PICTURES: ImageRoute<Url> =
    ImageRoute::assets("/pictures", bindings::IMAGES, bindings::ASSETS)
        .widths(&[640, 1280])
        .cache(Cache::Ttl(86400))
        .fallback_to_original();
