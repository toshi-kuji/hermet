//! Opt-in layout for standalone images in a custom Markdown page.
use std::fmt::Write;

use hermet_syntax::base_path::{public_url, trusted_html};

/// The intrinsic size of an image and optional settings for its HTML.
/// The fallback source, alt text and title come from the Markdown.
#[derive(Clone, Debug)]
pub struct Image {
    size: (u32, u32),
    small: Option<(u32, String, u32, u32)>,
    lazy: bool,
    region: Option<String>,
}

impl Image {
    /// Intrinsic dimensions in pixels. Zero dimensions are rejected at render time.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            size: (width, height),
            small: None,
            lazy: false,
            region: None,
        }
    }

    /// Use a second image up to and including this viewport width (CSS pixels).
    /// Supply one root-relative path, without raw commas or whitespace.
    pub fn small(
        mut self,
        max_width: u32,
        path: impl Into<String>,
        width: u32,
        height: u32,
    ) -> Self {
        self.small = Some((max_width, path.into(), width, height));
        self
    }

    /// Ask the browser to defer loading and decode asynchronously.
    pub fn lazy(mut self) -> Self {
        self.lazy = true;
        self
    }

    /// Make the container a labelled, keyboard-focusable region. The site sets overflow in CSS.
    pub fn scrollable(mut self, label: impl Into<String>) -> Self {
        self.region = Some(label.into());
        self
    }

    /// `original` is the start of the image's tag, with the paths of the site as the page shows them (`base` before them).
    fn write(self, base: &str, original: &str, out: &mut String) -> Result<(), String> {
        let (width, height) = self.size;
        if width == 0 || height == 0 {
            return Err("image dimensions must be positive".into());
        }
        if let Some(label) = self.region {
            if label.trim().is_empty() {
                return Err("a scrollable image needs a label".into());
            }
            out.push_str("<div role=\"region\" aria-label=\"");
            crate::escape_attr(&label, out);
            out.push_str("\" tabindex=\"0\">");
        } else {
            out.push_str("<div>");
        }
        let picture = self.small.is_some();
        if let Some((max, path, w, h)) = self.small {
            let src = path.replace('&', "&amp;");
            if !src.starts_with('/') || src.contains(',') || !hermet_syntax::trusted_href_ok(&src) {
                return Err("a small image needs one same-site path".into());
            }
            if max == 0 || w == 0 || h == 0 {
                return Err("image dimensions and breakpoint must be positive".into());
            }
            let src = public_url(base, &src);
            write!(
                out,
                r#"<picture><source media="(max-width: {max}px)" srcset="{src}" width="{w}" height="{h}">"#
            )
            .unwrap();
        }
        write!(out, r#"{original} width="{width}" height="{height}""#).unwrap();
        if self.lazy {
            out.push_str(r#" loading="lazy" decoding="async""#);
        }
        out.push('>');
        if picture {
            out.push_str("</picture>");
        }
        out.push_str("</div>");
        Ok(())
    }
}

// Only the Markdown writer emits tags in this checked fragment. Text and attribute
// values are escaped. Never run this on arbitrary HTML or the finished document.
// The result is shown as it is, so the site's base path goes into its paths here, as it does where a page shows a
// TrustedHtml. `select` is given the site's own path.
pub(crate) fn render(
    body: &crate::TrustedHtml,
    mut select: impl FnMut(&str) -> Option<Image>,
) -> Result<String, String> {
    let html = body.as_str();
    let base = crate::__base_path();
    let mut out = String::with_capacity(html.len());
    let mut cursor = 0;
    const START: &str = "<p><img src=\"";
    for (at, tail) in html.match_indices(START) {
        let attrs = &html[at + tail.len()..];
        let Some((src, _)) = attrs.split_once('"') else {
            continue;
        };
        let Some(end) = attrs.find('>') else { continue };
        let end = at + START.len() + end;
        if !html[end..].starts_with("></p>") {
            continue;
        }
        if let Some(image) = select(&src.replace("&amp;", "&")) {
            out.push_str(&trusted_html(base, &html[cursor..at]));
            image
                .write(
                    base,
                    &trusted_html(base, &html[at + "<p>".len()..end]),
                    &mut out,
                )
                .map_err(|e| format!("{src}: {e}"))?;
            cursor = end + "></p>".len();
        }
    }
    out.push_str(&trusted_html(base, &html[cursor..]));
    Ok(out)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn article_images_are_opt_in() {
        let text =
            "# Article\n\n![A & B](/lake.jpg \"Landscape\")\n\n![Map](/map.png)\n\ninline ![icon](/icon.png)\n\n`![code](/code.jpg)`";
        let html = super::super::read::convert_for_test("post.md", text, &[]).unwrap();
        let body = crate::TrustedHtml::checked(html.clone()).unwrap();
        assert_eq!(render(&body, |_| None).unwrap(), html);
        let rendered = render(&body, |src| match src {
            "/lake.jpg" => Some(Image::new(960, 480).small(420, "/crop.jpg?a=1&b=2", 300, 300)),
            "/map.png" => Some(Image::new(840, 300).lazy().scrollable("A \"map\" <&>")),
            _ => panic!("unexpected image {src}"),
        })
        .unwrap();
        assert!(rendered.contains(r#"<picture><source media="(max-width: 420px)" srcset="/crop.jpg?a=1&amp;b=2" width="300" height="300"><img src="/lake.jpg" alt="A &amp; B" title="Landscape" width="960" height="480"></picture>"#));
        assert!(rendered.contains(r#"aria-label="A &quot;map&quot; &lt;&amp;&gt;" tabindex="0""#));
        assert_eq!(rendered.matches("loading=\"lazy\"").count(), 1);
        assert!(rendered.contains("inline <img src=\"/icon.png\""));
        assert!(crate::TrustedHtml::checked(rendered).is_err());
    }

    /// Every path of the site in the body gets the base path, whether the page chose a layout for the image or not
    #[test]
    fn a_body_with_images_has_the_base_path() {
        let text = "# A\n\n[link](/docs/) and ![icon](/icon.svg)\n\n![Map](/map.svg)\n\n![Plain](/plain.svg)\n\n[other](https://example.org/a)";
        let html = super::super::read::convert_for_test("post.md", text, &[]).unwrap();
        let body = crate::TrustedHtml::checked(html).unwrap();
        crate::with_base_path("/docs", || {
            let mut asked = Vec::new();
            let rendered = render(&body, |src| {
                asked.push(src.to_string());
                (src == "/map.svg").then(|| Image::new(8, 4).small(640, "/map-small.svg", 4, 2))
            })
            .unwrap();
            assert_eq!(asked, ["/map.svg", "/plain.svg"]);
            for part in [
                r#"<a href="/docs/docs/">"#,
                r#"<img src="/docs/icon.svg""#,
                r#"srcset="/docs/map-small.svg""#,
                r#"<img src="/docs/map.svg""#,
                r#"<p><img src="/docs/plain.svg""#,
                r#"<a href="https://example.org/a">"#,
            ] {
                assert!(rendered.contains(part), "{part}: {rendered}");
            }
            assert_eq!(rendered.matches("\"/").count(), 5, "{rendered}");
        });
    }

    #[test]
    fn variants_are_one_local_path_and_dimensions_are_positive() {
        let body = crate::TrustedHtml::checked("<p><img src=\"/a\" alt=\"\"></p>".into()).unwrap();
        for bad in [
            "//example.org/a",
            "https://example.org/a",
            "data:x",
            "/a,/b",
            "/a 2x",
            "/x\"y",
            "/\\host",
            "/a\nb",
        ] {
            assert!(
                render(&body, |_| Some(Image::new(1, 1).small(300, bad, 1, 1))).is_err(),
                "{bad}"
            );
        }
        for bad in [
            Image::new(0, 1),
            Image::new(1, 1).small(0, "/a", 1, 1),
            Image::new(1, 1).small(1, "/a", 0, 1),
            Image::new(1, 1).scrollable(" "),
        ] {
            assert!(render(&body, |_| Some(bad.clone())).is_err());
        }
    }
}
