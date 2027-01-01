//! Images in several sizes (Issue #708): an original in R2 or among the public files, sent at the widths and in the format
//! a browser asks for. Cloudflare Images does the work, through a binding, and the results go into Workers Cache.
//!
//! - The Gate reads the width and the original from the URL (`/photos/800/photos/abc.jpg`) and the format from `Accept`,
//!   and asks the Shared Renderer for that one image. Only a declared width is an image: no one can ask for another one.
//! - The Shared Renderer reads the original, has it resized, and returns it with the cache the route chose.
//!
//! What runs for an image is reached through [`ImageHooks`], which only `App::images` names: the Worker of a site without
//! image routes has none of it.

use crate::{
    cache_tag_header, runtime::*, App, Cache, FileKind, Images, Pattern, Purge, Srcset, Url, R2,
};
use futures_util::future::LocalBoxFuture;
use hermet_syntax::base_path::public_url;
use wasm_bindgen::prelude::*;
use worker::{
    console_error, console_warn, js_sys, web_sys, Context, Env, Error, Headers, Request, Response,
};

/// The largest original the binding takes, in bytes. Far above it, it does not say "too large" but fails as if the connection
/// had, so the size is looked at first.
const ORIGINAL_MAX: f64 = 20_000_000.0;
/// The quality of AVIF, WebP and JPEG. Without one, WebP is made without loss and is several times as large.
const QUALITY: u32 = 80;
/// How long "there is no such original" is kept (seconds), as for a file of `Api::get`.
const NOT_FOUND_TTL: u32 = 60;

/// Images sent at several widths, each in a format the browser takes: where they are served, where the originals are, and
/// which widths there are. Written once, as a constant, and named in two places: [`App::images`] in the manifest, and the
/// pages that show the images.
///
/// ```
/// use hermet::{Cache, ImageRoute, Url};
/// # mod bindings {
/// #     pub const IMAGES: hermet::Images = hermet::Images::binding("IMAGES");
/// #     pub const ASSETS: hermet::Assets = hermet::Assets::binding("ASSETS");
/// #     pub const PHOTOS: hermet::R2 = hermet::R2::binding("PHOTOS");
/// # }
/// // Originals in R2, by their key
/// pub const PHOTOS: ImageRoute = ImageRoute::r2("/photos", bindings::IMAGES, bindings::PHOTOS)
///     .widths(&[400, 800, 1600])
///     .cache(Cache::Ttl(86400));
/// // Originals in assets/, by what asset_url! returns
/// pub const PICTURES: ImageRoute<Url> = ImageRoute::assets("/pictures", bindings::IMAGES, bindings::ASSETS)
///     .widths(&[640, 1280])
///     .cache(Cache::Ttl(86400));
/// # fn main() -> hermet::Result<()> {
/// # let key = "photos/abc.jpg";
/// assert_eq!(PHOTOS.src(key)?.as_str(), "/photos/1600/photos/abc.jpg");
/// # Ok(()) }
/// ```
///
/// ```html
/// <img src="{photo}" srcset="{photo_srcset}" sizes="(max-width: 600px) 100vw, 600px" alt="{caption}">
/// ```
///
/// - **Every width is made as declared.** The height follows the original's proportions. An original that is narrower than a
///   declared width is enlarged to it.
/// - AVIF or WebP for a browser whose `Accept` names it; for the others JPEG when the original is stored as JPEG, and PNG
///   otherwise (JPEG has no transparency). An animated original gives a still image. The image is turned the way EXIF
///   says. Of what else is in the file's EXIF only the copyright is kept, and not where a photo was taken.
/// - `404`: no such original, one outside [`App::shared_r2`], or a width that is not declared. `406`: the browser takes none of the formats. `500`: the
///   original is not an image Cloudflare can read, or is larger than 20 MB, or the image is too tall for its format. `503`: the month's free quota of Cloudflare
///   Images is used up. `502`: Cloudflare Images does not answer. The reason is in the log.
/// - Needs `.env(IMAGES, bindings::images())` in `cloudflare.rs`. `hermet dev` does not resize: it answers with the original.
///
/// The widths must be there, in ascending order. A constant without them does not compile:
///
/// ```compile_fail,E0080
/// use hermet::{Cache, ImageRoute, Images, R2};
/// const PHOTOS: ImageRoute = ImageRoute::r2("/photos", Images::binding("IMAGES"), R2::binding("PHOTOS")).cache(Cache::Ttl(60));
/// let _ = PHOTOS;
/// ```
///
/// So must the cache (`App::images` takes no route without one):
///
/// ```compile_fail,E0308
/// use hermet::{ImageRoute, Images, R2};
/// const PHOTOS: ImageRoute = ImageRoute::r2("/photos", Images::binding("IMAGES"), R2::binding("PHOTOS")).widths(&[400]);
/// ```
pub struct ImageRoute<K: ?Sized = str> {
    spec: ImageSpec,
    original: std::marker::PhantomData<fn(&K)>,
}

/// An [`ImageRoute`] whose widths or cache have not been chosen yet.
#[must_use = "choose the widths with `.widths(&[…])` and then the cache with `.cache(…)`"]
pub struct ImageRouteAt<K: ?Sized = str>(ImageRoute<K>);

/// What an image route says, without the type of what names an original.
#[derive(Clone, Copy)]
pub(crate) struct ImageSpec {
    at: &'static str,
    images: &'static str,
    from: Originals,
    widths: &'static [u32],
    cache: Cache,
    fallback: bool,
}

/// Where the originals are: the binding's name.
#[derive(Clone, Copy)]
enum Originals {
    R2(&'static str),
    Assets(&'static str),
}

impl ImageSpec {
    /// Where the images are, one line for each width (`/photos/400/`): for the check of the pages generated at build time
    /// ([`hermet_syntax::PRERENDER_IMAGES_ENV`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn folders(&self) -> String {
        self.widths
            .iter()
            .map(|width| format!("{}/{width}/\n", self.at))
            .collect()
    }
}

impl<K: ?Sized> Clone for ImageRoute<K> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<K: ?Sized> Copy for ImageRoute<K> {}

const fn route_at<K: ?Sized>(at: &'static str, images: Images, from: Originals) -> ImageRouteAt<K> {
    ImageRouteAt(ImageRoute {
        spec: ImageSpec {
            at,
            images: images.name(),
            from,
            widths: &[],
            cache: Cache::None,
            fallback: false,
        },
        original: std::marker::PhantomData,
    })
}

impl ImageRoute<str> {
    /// Images at `at` (`/photos`) whose originals are in the R2 bucket `bucket`, named by their key: the whole key, as it
    /// was given to `store`. The bucket is not public; the images made from it are, for every key under a location
    /// declared with [`App::shared_r2`]. The manifest stops when the bucket has no such location.
    ///
    /// Give each upload a key of its own. What a browser or the cache holds under a key stays there for a while when the
    /// object is replaced; [`ImageRoute::purge`] removes it from the cache.
    pub const fn r2(at: &'static str, images: Images, bucket: R2) -> ImageRouteAt<str> {
        route_at(at, images, Originals::R2(bucket.name()))
    }

    /// What to purge when an original is replaced or deleted: the images of this key at every width and in every format.
    pub fn purge(&self, key: &str) -> Result<Purge> {
        Ok(Purge::Page(Url::from_site_path(
            self.spec.original_path(&self.spec.encoded(key)?),
        )))
    }
}

impl ImageRoute<Url> {
    /// Images at `at` (`/pictures`) whose originals are public files of the site, named by their URL
    /// (`hermet::asset_url!("img/harbor.jpg")`): `.jpg`, `.jpeg`, `.png`, `.webp` and `.gif`.
    ///
    /// The original stays public at its own URL, with everything in the file. Remove what should not be public (EXIF, such
    /// as where a photo was taken) before you put a file in `assets/`.
    pub const fn assets(
        at: &'static str,
        images: Images,
        assets: crate::Assets,
    ) -> ImageRouteAt<Url> {
        route_at(at, images, Originals::Assets(assets.name()))
    }
}

impl<K: ?Sized> ImageRouteAt<K> {
    /// The widths in pixels, in ascending order (`&[400, 800, 1600]`). They are the widths of `srcset`, and no other width
    /// is answered.
    pub const fn widths(mut self, widths: &'static [u32]) -> Self {
        self.0.spec.widths = widths;
        self
    }

    /// How long an image is kept in Workers Cache, as for a page. A deploy starts with an empty cache.
    ///
    /// Cloudflare Images counts each combination of an original and a width once a month, whatever the format and however
    /// often it is made: a short time costs waiting, not quota.
    pub const fn cache(mut self, cache: Cache) -> ImageRoute<K> {
        let widths = self.0.spec.widths;
        assert!(!widths.is_empty(), "an image route needs its widths, before the cache: .widths(&[400, 800, 1600]).cache(…)");
        let mut i = 0;
        while i < widths.len() {
            assert!(
                widths[i] > 0 && widths[i] <= WIDTH_MAX,
                "a width of an image route is from 1 to 12000 pixels"
            );
            assert!(
                i == 0 || widths[i - 1] < widths[i],
                "the widths of an image route are in ascending order, each once"
            );
            i += 1;
        }
        self.0.spec.cache = cache;
        self.0
    }
}

/// The largest width Cloudflare Images makes.
const WIDTH_MAX: u32 = 12_000;

impl<K: ?Sized> ImageRoute<K> {
    /// Sends the original as it is when Cloudflare Images cannot make the image for a reason that is not the original's: the
    /// month's free quota is used up, or Cloudflare does not answer. Without this the answer is `503` or `502`.
    ///
    /// **The original is then public**, with its full size and everything in the file: what a camera wrote into it, such as
    /// where a photo was taken, too. Write this only where every original of the route may be seen by anyone. It is not kept
    /// in the cache. An original that is missing, is too large or is not an image is an error with this as well.
    pub const fn fallback_to_original(mut self) -> Self {
        self.spec.fallback = true;
        self
    }

    pub(crate) fn spec(&self) -> ImageSpec {
        self.spec
    }
}

/// What names an original: an R2 key, or the URL of a public file.
pub trait OriginalName {
    #[doc(hidden)]
    fn original_name(&self) -> &str;
}
impl OriginalName for str {
    fn original_name(&self) -> &str {
        self
    }
}
impl OriginalName for Url {
    fn original_name(&self) -> &str {
        self.as_str()
    }
}

impl<K: OriginalName + ?Sized> ImageRoute<K> {
    /// The URL of the image at the largest width, for `src`: what a browser that does not read `srcset` shows.
    ///
    /// `Err` when `original` cannot be in a URL of this route: an empty key, one of more than 1,024 bytes, one with a control character, or
    /// with an empty part, `.` or `..` between its `/`; for a public file, a URL of another site or of a file that is not an image.
    pub fn src(&self, original: &K) -> Result<Url> {
        let encoded = self.spec.encoded(original.original_name())?;
        let largest = self.spec.widths.last().copied().unwrap_or_default();
        Ok(Url::from_site_path(self.spec.image_path(largest, &encoded)))
    }

    /// The image at every declared width, for `srcset`. The browser chooses one from `sizes`, which the site writes.
    /// `Err` as [`ImageRoute::src`].
    pub fn srcset(&self, original: &K) -> Result<Srcset> {
        let encoded = self.spec.encoded(original.original_name())?;
        Ok(Srcset::of_widths(
            self.spec
                .widths
                .iter()
                .map(|&width| {
                    (
                        Url::from_site_path(self.spec.image_path(width, &encoded)),
                        width,
                    )
                })
                .collect(),
        ))
    }
}

/// A key as the path of a URL: each part between its `/` percent-encoded but for letters, digits and `-._~`. One spelling
/// for one key, so the cache holds an image once. `None` for a key that cannot be told back from its URL.
fn encode_key(key: &str) -> Option<String> {
    if key.len() > 1024 || key.chars().any(char::is_control) {
        return None;
    }
    let mut out = String::with_capacity(key.len());
    for (i, part) in key.split('/').enumerate() {
        if matches!(part, "" | "." | "..") {
            return None;
        }
        if i > 0 {
            out.push('/');
        }
        crate::value::query_encode(part, &mut out);
    }
    Some(out)
}

/// The text a percent-encoded path stands for. `None` if that is not text.
fn decoded(path: &str) -> Option<String> {
    let b = path.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(path.get(i + 1..i + 3)?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Whether the name of a public file says it is an image that can be resized.
fn named_as_image(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| {
        ["jpg", "jpeg", "png", "webp", "gif"]
            .iter()
            .any(|known| ext.eq_ignore_ascii_case(known))
    })
}

impl ImageSpec {
    /// What stands for an original in the URLs of this route.
    fn encoded(&self, name: &str) -> Result<String> {
        let refused = |why: &str| Error::RustError(format!("image route {}: {why}", self.at));
        match self.from {
            Originals::R2(_) => encode_key(name).ok_or_else(|| {
                refused(&format!("the R2 key {name:?} cannot be in a URL of the route (it is empty, has more than 1,024 bytes or a control character, or has an empty part, \".\" or \"..\" between its \"/\")"))
            }),
            Originals::Assets(_) => name
                .strip_prefix('/')
                .filter(|path| named_as_image(path))
                // Already a path of a URL: brought to the one spelling
                .and_then(decoded)
                .and_then(|path| encode_key(&path))
                .ok_or_else(|| {
                    refused(&format!("{name:?} is not the URL of an image among the site's public files (.jpg, .jpeg, .png, .webp or .gif; an SVG is shown as it is)"))
                }),
        }
    }

    fn image_path(&self, width: u32, encoded: &str) -> String {
        format!("{}/{width}/{encoded}", self.at)
    }

    /// The path that stands for one original at every width: its cache tag is that of this path.
    fn original_path(&self, encoded: &str) -> String {
        format!("{}/{encoded}", self.at)
    }
}

/// One image a request asks for.
struct Asked<'a> {
    spec: &'a ImageSpec,
    width: u32,
    /// The original's part of the path, as [`encode_key`] writes it
    encoded: &'a str,
    /// The R2 key, or the path of the public file without its first `/`
    key: String,
}

/// What a path under an image route's widths is.
enum Found<'a> {
    Image(Asked<'a>),
    /// A declared width, and then not the spelling of an original: no other route is there either ([`check`])
    Nothing,
}

/// The image at `path`. `None` when the path is not under a declared width of an image route.
fn find<'a>(images: &'a [ImageSpec], path: &'a str) -> Option<Found<'a>> {
    images.iter().find_map(|spec| {
        let (width, encoded) = path
            .strip_prefix(spec.at)?
            .strip_prefix('/')?
            .split_once('/')?;
        let width = *spec.widths.iter().find(|w| w.to_string() == width)?;
        // One spelling for one original, so that the cache holds an image once
        let key = decoded(encoded).filter(|key| {
            encode_key(key).as_deref() == Some(encoded)
                && (matches!(spec.from, Originals::R2(_)) || named_as_image(key))
        });
        Some(match key {
            Some(key) => Found::Image(Asked {
                spec,
                width,
                encoded,
                key,
            }),
            None => Found::Nothing,
        })
    })
}

/// How much a browser wants `kind` (`image/webp`), from its `Accept`: the most specific range that covers it decides, also
/// when that says 0. Without the header, everything is taken.
fn wanted(accept: &str, kind: &str) -> f32 {
    if accept.trim().is_empty() {
        return 1.0;
    }
    [kind, "image/*", "*/*"]
        .iter()
        .find_map(|range| named(accept, range))
        .unwrap_or(0.0)
}

/// The `q` of a range that is in `Accept` as it is.
fn named(accept: &str, range: &str) -> Option<f32> {
    accept.split(',').find_map(|part| {
        let mut part = part.split(';').map(str::trim);
        part.next()?.eq_ignore_ascii_case(range).then(|| {
            part.filter_map(|p| p.split_once('='))
                .find(|(name, _)| name.trim().eq_ignore_ascii_case("q"))
                .map_or(1.0, |(_, q)| q.trim().parse().unwrap_or(0.0))
        })
    })
}

/// The formats to ask for, the best first. Each is the last part of the Shared Renderer's path, so each is cached by
/// itself. `old` is JPEG or PNG, as the original is.
fn formats(accept: &str) -> Vec<&'static str> {
    let (jpeg, png) = (wanted(accept, "image/jpeg"), wanted(accept, "image/png"));
    // AVIF and WebP have to be named: a browser without them says */* too
    let mut all = vec![
        ("avif", named(accept, "image/avif").unwrap_or(0.0)),
        ("webp", named(accept, "image/webp").unwrap_or(0.0)),
    ];
    if jpeg == png {
        all.push(("old", jpeg));
    } else {
        all.extend([("jpeg", jpeg), ("png", png)]);
    }
    all.retain(|(_, q)| *q > 0.0);
    // Stable: as good a q, and the smaller format comes first
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    all.into_iter().map(|(format, _)| format).collect()
}

/// What `App::images` puts into the manifest: the code that runs for an image, and nothing of it otherwise.
pub(crate) struct ImageHooks {
    /// The Gate's answer. `None` when the path is not an image's
    pub(crate) answer: for<'a> fn(
        &'a App,
        &'a Request,
        &'a Env,
        &'a Context,
        &'a str,
    ) -> Option<LocalBoxFuture<'a, Result<Response>>>,
    /// The Shared Renderer's answer. `None` when the path is not an image's
    pub(crate) render:
        for<'a> fn(&'a App, &'a Env, &'a str) -> Option<LocalBoxFuture<'a, Result<Response>>>,
    /// Stops a manifest whose image routes cannot work, once it is complete
    pub(crate) check: fn(&App),
    /// The paths, as routes
    pub(crate) paths: fn(&[ImageSpec]) -> Vec<String>,
}

pub(crate) static IMAGE_HOOKS: ImageHooks = ImageHooks {
    answer: |app, req, env, ctx, path| {
        let found = find(app.image_specs(), path)?;
        Some(Box::pin(async move {
            match found {
                Found::Image(_) => answer(app, req, env, ctx, path).await,
                Found::Nothing => plain(404, "Not Found"),
            }
        }))
    },
    render: |app, env, path| {
        let (image, format) = path.rsplit_once('/')?;
        match find(app.image_specs(), image)? {
            Found::Image(asked) => Some(Box::pin(render(app, env, path, asked, format))),
            Found::Nothing => None,
        }
    },
    check,
    paths: |images| {
        images
            .iter()
            .flat_map(|spec| {
                spec.widths
                    .iter()
                    .map(move |width| format!("{}/{width}/{{image}}", spec.at))
            })
            .collect()
    },
};

fn check(app: &App) {
    let images = app.image_specs();
    for (i, spec) in images.iter().enumerate() {
        // Stops for a path that is not one, as for any route
        let own = Pattern::parse(&format!("{}/{{width}}/{{image}}", spec.at));
        assert!(
            !own.reserved() && !spec.at.contains(['{', '}']),
            "image route {} is under a path reserved by Hermet (/assets/, /static/, /__hermet/) or has a {{name}}. Use a fixed path of its own",
            spec.at
        );
        if let Originals::R2(bucket) = spec.from {
            assert!(
                app.shares_r2(bucket),
                "image route {} reads originals from the R2 bucket {bucket}, and the manifest shares nothing of it: images are public, so say which keys may be (App::shared_r2(bindings::{bucket}, \"photos/\"))",
                spec.at
            );
        }
        let others = images[..i]
            .iter()
            .chain(&images[i + 1..])
            .map(|other| Pattern::parse(&format!("{}/{{width}}/{{image}}", other.at)));
        for pattern in app.get_patterns().chain(others) {
            assert!(
                !pattern.meets_under(spec.at, spec.widths),
                "{} can be the path of an image of the image route {} (a width, and then the original). Put one of them at another path",
                pattern.source(),
                spec.at
            );
        }
    }
}

/// The Gate: the formats the browser takes, the best first, until one is made that it takes. Cloudflare Images may answer a
/// request for AVIF with WebP or JPEG (a large image), which a browser that refuses those does not get.
async fn answer(
    app: &App,
    req: &Request,
    env: &Env,
    ctx: &Context,
    path: &str,
) -> Result<Response> {
    let accept = req.headers().get("accept")?.unwrap_or_default();
    for format in formats(&accept) {
        let res = public_file(app, req, env, ctx, &format!("{path}/{format}")).await?;
        let made = res.headers().get("content-type")?.unwrap_or_default();
        if !made.starts_with("image/") || wanted(&accept, &made) > 0.0 {
            res.headers().set("vary", "Accept")?;
            return Ok(res);
        }
    }
    let res = plain(406, "Not Acceptable")?;
    res.headers().set("vary", "Accept")?;
    Ok(res)
}

/// Why an image was not made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotMade {
    /// There is no such original
    Missing,
    /// The free quota of the month is used up
    Quota,
    /// Cloudflare does not answer: another request may get the image
    Temporary,
    /// The original, or what was asked for
    Refused,
}

/// Why, from the message of the binding's error (`IMAGES_TRANSFORM_ERROR 9516: …`).
/// https://developers.cloudflare.com/images/reference/troubleshooting/
fn not_made(message: &str) -> NotMade {
    let code = message
        .split_once("ERROR ")
        .and_then(|(_, rest)| rest.get(..4))
        .and_then(|code| code.parse::<u32>().ok());
    match code {
        Some(9422) => NotMade::Quota,
        Some(9424 | 9502 | 9517 | 9518 | 9522 | 9529) => NotMade::Temporary,
        // The service itself failed, and gave no code
        None if message.contains("Unexpected error response 5") => NotMade::Temporary,
        _ => NotMade::Refused,
    }
}

/// The Shared Renderer: makes the image, or says why not. Only an image Cloudflare made, and "there is no such original",
/// are cached.
async fn render(
    app: &App,
    env: &Env,
    path: &str,
    asked: Asked<'_>,
    format: &str,
) -> Result<Response> {
    let spec = asked.spec;
    let tags = cache_tag_header(&spec.original_path(asked.encoded), &[]);
    let failed = |status: u16, text: &str| {
        shared_renderer_typed_response(
            status,
            "no-store",
            "text/plain; charset=utf-8",
            text.into(),
            "",
        )
    };
    if let Originals::R2(bucket) = spec.from {
        // The same rule as a file at shared(…): a members-only file does not become public
        if !app.shares_r2_key(bucket, &asked.key) {
            console_warn!("image {path}: {:?} in R2 bucket {bucket} is outside the locations declared with App::shared_r2. Not returned", asked.key);
            return failed(404, "Not Found");
        }
    }
    let (made, original) = match make(env, &asked, format).await {
        Ok(Ok(made)) => (made, false),
        // Cloudflare's text, and what the original is, go to the log alone
        Ok(Err((why, text))) => {
            if why != NotMade::Missing {
                console_error!("image {path}: {text}");
            }
            let fallback = matches!(why, NotMade::Quota | NotMade::Temporary) && spec.fallback;
            match (
                why,
                if fallback {
                    as_it_is(env, &asked).await
                } else {
                    Ok(None)
                },
            ) {
                (_, Ok(Some(original))) => {
                    console_error!("image {path}: the original is sent as it is");
                    (original, true)
                }
                (_, Err(e)) => {
                    console_error!("image {path}: the original cannot be read: {e}");
                    return failed(500, "Internal Server Error");
                }
                (NotMade::Missing, _) => {
                    return shared_renderer_typed_response(
                        404,
                        &format!("public, max-age={NOT_FOUND_TTL}"),
                        "text/plain; charset=utf-8",
                        "Not Found".into(),
                        &tags,
                    )
                }
                (NotMade::Quota, _) => return failed(503, "Service Unavailable"),
                (NotMade::Temporary, _) => return failed(502, "Bad Gateway"),
                (NotMade::Refused, _) => return failed(500, "Internal Server Error"),
            }
        }
        Err(e) => {
            console_error!("image {path}: {e}");
            return failed(500, "Internal Server Error");
        }
    };
    // What was made, which is not always what was asked for
    let kind = made.headers().get("content-type")?.unwrap_or_default();
    let Some(kind) = FileKind::from_content_type(&kind).filter(|_| kind.starts_with("image/"))
    else {
        console_error!("image {path}: the answer is {kind:?}, which is not an image Hermet sends");
        return failed(500, "Internal Server Error");
    };
    let headers = Headers::new();
    headers.set("content-type", kind.content_type())?;
    headers.set("content-disposition", "inline")?;
    if let Some(length) = made.headers().get("content-length")? {
        headers.set("content-length", &length)?;
    }
    if original {
        headers.set("cache-control", "no-store")?;
    } else {
        headers.set("cache-control", &spec.cache_control())?;
        headers.set(SHARED_RENDERER_MADE_AT, &now_ms().to_string())?;
        headers.set("cache-tag", &tags)?;
    }
    Ok(Response::from(made).with_headers(headers))
}

impl ImageSpec {
    fn cache_control(&self) -> String {
        crate::CachePolicy::Chosen(self.cache).cache_control()
    }
}

fn get(on: &JsValue, name: &str) -> Result<JsValue> {
    Ok(js_sys::Reflect::get(on, &name.into())?)
}

/// Calls a method, and waits for its promise if it gives one. workers-rs has no binding for Cloudflare Images.
async fn call(on: &JsValue, name: &str, args: &[JsValue]) -> Result<JsValue> {
    let f: js_sys::Function = get(on, name)?.dyn_into()?;
    let got = f.apply(on, &args.iter().collect::<js_sys::Array>())?;
    // Only a real promise is awaited: an R2 object and a response are not one
    match got.dyn_ref::<js_sys::Promise>() {
        Some(promise) => Ok(wasm_bindgen_futures::JsFuture::from(promise.clone()).await?),
        None => Ok(got),
    }
}

/// The binding `name` of the Worker.
fn binding(env: &Env, name: &str) -> Result<JsValue> {
    let found = get(env.as_ref(), name)?;
    if found.is_undefined() {
        return Err(Error::RustError(format!(
            "the Worker has no binding {name}: add it to Worker::env in cloudflare.rs"
        )));
    }
    Ok(found)
}

/// An original, not read yet.
struct Source {
    /// The R2 object, or the response of Static Assets: `body` and `arrayBuffer()` are the same on both
    from: JsValue,
    size: Option<f64>,
    /// What the file was stored as. It decides only between JPEG and PNG for a browser without AVIF and WebP
    kind: String,
}

/// Asks for the original. `None` if there is none.
async fn source(env: &Env, asked: &Asked<'_>) -> Result<Option<Source>> {
    Ok(match asked.spec.from {
        Originals::R2(bucket) => {
            let object = call(
                &binding(env, bucket)?,
                "get",
                &[JsValue::from(asked.key.as_str())],
            )
            .await?;
            if object.is_null() {
                return Ok(None);
            }
            Some(Source {
                size: get(&object, "size")?.as_f64(),
                kind: get(&get(&object, "httpMetadata")?, "contentType")?
                    .as_string()
                    .unwrap_or_default(),
                from: object,
            })
        }
        Originals::Assets(assets) => {
            // Static Assets knows a file by its public path, with the base path of the site
            // and spells a path as encodeURIComponent does (another spelling is a redirect)
            let path: String = asked
                .key
                .split('/')
                .map(|part| format!("/{}", js_sys::encode_uri_component(part)))
                .collect();
            let url = format!(
                "https://assets.local{}",
                public_url(crate::__base_path(), &path)
            );
            let response: web_sys::Response = call(&binding(env, assets)?, "fetch", &[url.into()])
                .await?
                .dyn_into()?;
            if response.status() != 200 {
                return Ok(None);
            }
            let header = |name: &str| response.headers().get(name);
            Some(Source {
                size: header("content-length")?.and_then(|n| n.parse().ok()),
                kind: header("content-type")?.unwrap_or_default(),
                from: response.into(),
            })
        }
    })
}

/// Has Cloudflare Images make the image. The original is read once, as a stream that does not go through the Wasm memory.
async fn make(
    env: &Env,
    asked: &Asked<'_>,
    format: &str,
) -> Result<std::result::Result<web_sys::Response, (NotMade, String)>> {
    let Some(original) = source(env, asked).await? else {
        return Ok(Err((NotMade::Missing, String::new())));
    };
    if let Some(size) = original.size.filter(|size| *size > ORIGINAL_MAX) {
        // Not read: the runtime is told that nothing will be
        let body: web_sys::ReadableStream = get(&original.from, "body")?.dyn_into()?;
        let _ = body.cancel();
        return Ok(Err((NotMade::Refused, format!("the original has {size} bytes, and Cloudflare Images takes 20,000,000 at most. Make it smaller before it is stored"))));
    }
    let format = match format {
        "avif" => "image/avif",
        "webp" => "image/webp",
        "jpeg" => "image/jpeg",
        "png" => "image/png",
        // JPEG has no transparency
        _ if original.kind.starts_with("image/jpeg") => "image/jpeg",
        _ => "image/png",
    };
    let object = |pairs: &[(&str, JsValue)]| -> Result<JsValue> {
        let object = js_sys::Object::new();
        for (name, value) in pairs {
            js_sys::Reflect::set(&object, &(*name).into(), value)?;
        }
        Ok(object.into())
    };
    let images = binding(env, asked.spec.images)?;
    let made = async {
        let input = call(&images, "input", &[get(&original.from, "body")?]).await?;
        // The width as it is declared: "contain" enlarges a smaller original too, and keeps the proportions
        let size = object(&[("width", asked.width.into()), ("fit", "contain".into())])?;
        let sized = call(&input, "transform", &[size]).await?;
        let mut options = vec![("format", JsValue::from(format)), ("anim", false.into())];
        // PNG has no quality: with one, its colors would be reduced
        if format != "image/png" {
            options.push(("quality", QUALITY.into()));
        }
        let output = call(&sized, "output", &[object(&options)?]).await?;
        call(&output, "response", &[]).await
    }
    .await;
    Ok(match made {
        Ok(response) => Ok(response.dyn_into()?),
        Err(e) => {
            let text = e.to_string();
            Err((not_made(&text), text))
        }
    })
}

/// What the first bytes say an image is. What a file is stored as is not trusted: this one is sent as it is.
fn image_by_bytes(start: &[u8]) -> Option<FileKind> {
    Some(match start {
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => FileKind::Png,
        [0xff, 0xd8, 0xff, ..] => FileKind::Jpeg,
        [b'G', b'I', b'F', b'8', ..] => FileKind::Gif,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => FileKind::Webp,
        _ => return None,
    })
}

/// The original itself ([`ImageRoute::fallback_to_original`]). `None` if it is not an image a browser shows.
async fn as_it_is(env: &Env, asked: &Asked<'_>) -> Result<Option<web_sys::Response>> {
    // Once more: Cloudflare Images has read the first one
    let Some(original) = source(env, asked).await? else {
        return Ok(None);
    };
    // At most 20 MB (make), held by JavaScript: the Wasm memory gets the first bytes only
    let bytes = js_sys::Uint8Array::new(&call(&original.from, "arrayBuffer", &[]).await?);
    let Some(kind) = image_by_bytes(&bytes.slice(0, 16).to_vec()) else {
        return Ok(None);
    };
    let response = web_sys::Response::new_with_opt_js_u8_array(Some(&bytes))?;
    response
        .headers()
        .set("content-type", kind.content_type())?;
    response
        .headers()
        .set("content-length", &bytes.length().to_string())?;
    Ok(Some(response))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHOTOS: ImageRoute =
        ImageRoute::r2("/photos", Images::binding("IMAGES"), R2::binding("PHOTOS"))
            .widths(&[400, 800, 1600])
            .cache(Cache::Ttl(60));
    const PICTURES: ImageRoute<Url> = ImageRoute::assets(
        "/img/pictures",
        Images::binding("IMAGES"),
        crate::Assets::binding("ASSETS"),
    )
    .widths(&[640])
    .cache(Cache::None);

    fn html(value: &impl crate::SrcsetValue) -> String {
        let mut out = String::new();
        value.write_srcset(&mut out);
        out
    }

    #[test]
    fn a_page_names_every_declared_width() {
        let key = "photos/a b,c&d.jpg".to_string();
        assert_eq!(
            PHOTOS.src(&key).unwrap().as_str(),
            "/photos/1600/photos/a%20b%2Cc%26d.jpg"
        );
        let srcset = html(&PHOTOS.srcset(&key).unwrap());
        assert_eq!(
            srcset,
            "/photos/400/photos/a%20b%2Cc%26d.jpg 400w, /photos/800/photos/a%20b%2Cc%26d.jpg 800w, /photos/1600/photos/a%20b%2Cc%26d.jpg 1600w"
        );
        let file = Url::local("/assets/img/harbor.0123.jpg").unwrap();
        assert_eq!(
            PICTURES.src(&file).unwrap().as_str(),
            "/img/pictures/640/assets/img/harbor.0123.jpg"
        );
        for other in [
            Url::https("https://example.com/a.jpg"),
            Url::local("/assets/logo.svg"),
            Url::local("/about"),
        ] {
            assert!(PICTURES.src(&other.unwrap()).is_err());
        }
    }

    /// What the page writes is what the Gate reads, whatever the key
    #[test]
    fn a_key_is_read_back_from_its_url_and_has_one_spelling() {
        let images = [PHOTOS.spec(), PICTURES.spec()];
        let key_at = |path: &str| match find(&images, path) {
            Some(Found::Image(asked)) => Some((asked.width, asked.key)),
            _ => None,
        };
        for key in [
            "a",
            "photos/abc.jpg",
            "写真/1 2.jpg",
            "a%2Fb",
            "a+b?c#d",
            "...",
            "400/x",
        ] {
            let path = PHOTOS.src(key).unwrap();
            assert_eq!(key_at(path.as_str()), Some((1600, key.to_string())));
        }
        for key in [
            "", "/a", "a/", "a//b", ".", "a/../b", "a/./b", "a\nb", "a\u{0}",
        ] {
            assert!(PHOTOS.src(key).is_err(), "{key:?}");
            assert!(PHOTOS.srcset(key).is_err() && PHOTOS.purge(key).is_err());
        }
        assert!(PHOTOS.src(&"a".repeat(1024)).is_ok() && PHOTOS.src(&"a".repeat(1025)).is_err());
        // A declared width, and another spelling of a key or something that is not one: 404, and no second entry in the cache
        for path in [
            "/photos/400/%61",
            "/photos/400/a%2fb",
            "/photos/400/a+b",
            "/photos/400/a%2",
            "/photos/400/%FF",
            "/photos/400/",
            "/photos/400/a//b",
            "/photos/400/%2E%2E/a",
            "/photos/400/..%2Fa",
            "/img/pictures/640/_headers",
            "/img/pictures/640/assets/app.js",
        ] {
            let found = find(&images, path);
            let key = key_at(path);
            assert!(
                matches!(found, Some(Found::Nothing))
                    || path == "/photos/400/..%2Fa" && key.is_none(),
                "{path} {key:?}"
            );
        }
        // Not a declared width, or not under the route: for the other routes
        for path in [
            "/photos",
            "/photos/400",
            "/photos/401/a",
            "/photos/0400/a",
            "/photos/+400/a",
            "/photos/x/a",
            "/photosx/400/a",
            "/img/pictures/400/a.jpg",
        ] {
            assert!(find(&images, path).is_none(), "{path}");
        }
    }

    #[test]
    fn the_format_follows_accept() {
        for (accept, expected) in [
            // Chromium, Firefox, Safari 15, an old browser, curl, and none
            (
                "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
                &["avif", "webp", "old"][..],
            ),
            (
                "image/avif,image/webp,image/png,image/svg+xml,image/*;q=0.8,*/*;q=0.5",
                &["avif", "webp", "png", "jpeg"],
            ),
            (
                "image/webp,image/png,image/svg+xml,image/*;q=0.8",
                &["webp", "png", "jpeg"],
            ),
            ("image/png,image/*;q=0.8,*/*;q=0.5", &["png", "jpeg"]),
            ("*/*", &["old"]),
            ("", &["old"]),
            // What is said of a format by name goes before a wildcard, also when it is 0
            ("image/avif;q=0, image/webp, */*", &["webp", "old"]),
            ("image/jpeg;q=0, image/*", &["png"]),
            ("image/png;q=0, */*", &["jpeg"]),
            ("image/*;q=0, */*", &[]),
            ("image/webp;q=0.5, image/png", &["png", "webp"]),
            ("IMAGE/AVIF ; Q=0.9 , image/webp;q=0.9", &["avif", "webp"]),
            ("image/jpeg", &["jpeg"]),
            ("image/png", &["png"]),
            ("image/avif", &["avif"]),
            ("image/avif;q=nonsense", &[]),
            ("text/html", &[]),
        ] {
            assert_eq!(formats(accept), expected, "{accept}");
        }
        // The answer may be another format than the one asked for: it is looked at again
        assert_eq!(wanted("image/avif", "image/webp"), 0.0);
        assert_eq!(wanted("image/avif, image/webp;q=0, */*", "image/webp"), 0.0);
        assert_eq!(wanted("image/avif, */*;q=0.1", "image/jpeg"), 0.1);
    }

    #[test]
    fn an_error_says_whose_it_is() {
        for (message, why) in [
            ("Error: IMAGES_TRANSFORM_ERROR 9422: quota", NotMade::Quota),
            (
                "IMAGES_TRANSFORM_ERROR 9502: connection",
                NotMade::Temporary,
            ),
            ("IMAGES_TRANSFORM_ERROR 9517: internal", NotMade::Temporary),
            ("IMAGES_TRANSFORM_ERROR 9516: broken", NotMade::Refused),
            ("IMAGES_TRANSFORM_ERROR 9402: too large", NotMade::Refused),
            ("IMAGES_TRANSFORM_ERROR 9999: new", NotMade::Refused),
            ("Unexpected error response 503: down", NotMade::Temporary),
            ("Unexpected error response 400: no", NotMade::Refused),
            ("TypeError: x is not a function", NotMade::Refused),
        ] {
            assert_eq!(not_made(message), why, "{message}");
        }
    }

    #[test]
    fn the_first_bytes_say_what_an_original_is() {
        assert_eq!(image_by_bytes(b"\xff\xd8\xff\xe0"), Some(FileKind::Jpeg));
        assert_eq!(image_by_bytes(b"GIF89a"), Some(FileKind::Gif));
        assert_eq!(
            image_by_bytes(b"RIFF\0\0\0\0WEBPVP8 "),
            Some(FileKind::Webp)
        );
        for other in [
            &b"<svg xmlns"[..],
            b"<!doctype html>",
            b"",
            b"RIFF\0\0\0\0WAVE",
        ] {
            assert_eq!(image_by_bytes(other), None);
        }
    }

    /// The tag of every image of a key is the one its purge names
    #[test]
    fn a_purge_names_the_tag_of_the_images() {
        let key = "写真/a b.jpg";
        let encoded = encode_key(key).unwrap();
        let tags = cache_tag_header(&PHOTOS.spec().original_path(&encoded), &[]);
        let Purge::Page(url) = PHOTOS.purge(key).unwrap() else {
            panic!("a page's purge")
        };
        assert!(tags.contains(&crate::path_tag(url.as_str())), "{tags}");
        assert!(crate::purge_body(&[PHOTOS.purge(key).unwrap()]).is_some());
    }

    fn manifest(
        app: impl FnOnce(App) -> App + std::panic::UnwindSafe,
    ) -> std::result::Result<(), String> {
        std::panic::catch_unwind(move || {
            crate::__erase_app(app(App::new(&crate::runtime::tests::GENERATED)));
        })
        .map_err(|why| {
            why.downcast_ref::<String>()
                .cloned()
                .or_else(|| why.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default()
        })
    }

    #[test]
    fn a_manifest_whose_image_routes_cannot_work_is_refused() {
        use crate::{shared, Api, Text};
        let text = |path: &'static str| {
            Api::get(shared(path), |_| async { Ok(Text::plain("")) }).cache(Cache::Ttl(60))
        };
        const DEEP: ImageRoute = ImageRoute::r2(
            "/photos/400",
            Images::binding("IMAGES"),
            R2::binding("PHOTOS"),
        )
        .widths(&[10])
        .cache(Cache::None);
        const RESERVED: ImageRoute =
            ImageRoute::r2("/static", Images::binding("IMAGES"), R2::binding("PHOTOS"))
                .widths(&[10])
                .cache(Cache::None);
        let photos = move |app: App| app.images(PHOTOS).shared_r2("PHOTOS", "photos/");
        // Beside an image route: a page of one photo, and a path that is no declared width
        manifest(move |app| {
            photos(app)
                .api(text("/photos/{id}"))
                .api(text("/photos/401/{name}"))
                .images(PICTURES)
        })
        .unwrap();
        for (why, refused) in [
            (
                "the manifest shares nothing of it",
                manifest(|app| app.images(PHOTOS).shared_r2("OTHER", "")),
            ),
            (
                "/photos/{album}/{id} can be the path of an image",
                manifest(move |app| photos(app).api(text("/photos/{album}/{id}"))),
            ),
            (
                "/photos/800/{a}/{b} can be the path",
                manifest(move |app| photos(app.api(text("/photos/800/{a}/{b}")))),
            ),
            (
                "can be the path of an image of the image route /photos ",
                manifest(move |app| photos(app).images(DEEP)),
            ),
            (
                "can be the path of an image of the image route /photos ",
                manifest(move |app| photos(app).images(PHOTOS)),
            ),
            (
                "reserved by Hermet",
                manifest(|app| app.images(RESERVED).shared_r2("PHOTOS", "")),
            ),
        ] {
            let said = refused.expect_err(why);
            assert!(said.contains(why), "{why}: {said}");
        }
    }
}
