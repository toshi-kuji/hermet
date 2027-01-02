# Images at several widths

One file for each picture, and each browser gets it at a width that fits its screen, in AVIF or WebP where it takes them
(`App::images`). Cloudflare Images makes each image when it is first asked for, and Workers Cache keeps it.

- [cloudflare.rs](cloudflare.rs): the Images binding, the bucket, and the site's public files as a binding
- [src/images.rs](src/images.rs): the two image routes, with their widths. `PHOTOS` is for what visitors send: the
  originals are in R2 and are not public. `PICTURES` is for a picture of the site itself, in `assets/`
- [src/manifest.rs](src/manifest.rs): serves both, and says which part of the bucket images may be made from
- [src/upload.rs](src/upload.rs): takes a photo and its caption with `Form::upload`, storing the file under `photos/` and
  the caption under `captions/` in R2: the widths come from the route
- [src/pages/home/photo.html](src/pages/home/photo.html): `src`, `srcset` and the `sizes` of this layout
- [src/pages/harbor.rs](src/pages/harbor.rs): a page generated at build time, with the same picture

```sh
hermet dev
```

**`hermet dev` does not resize.** Every width is the original. To see the widths, deploy the site under a name of your own.

`tests/local.mjs` checks the rest on `hermet dev`: the URLs, what is refused, the formats, and the answers when an image
cannot be made. The folder in `HERMET_TEST_IMAGES` has a file `error` with the number of the error the stand-in for
Cloudflare Images answers with.

```sh
hermet build
HERMET_TEST_IMAGES=$(mktemp -d) sh ../../scripts/with-hermet-dev.sh 8817 / default node tests/local.mjs 8817
```

The sample is not deployed. A site that takes photos from everyone also has to decide who removes one.
