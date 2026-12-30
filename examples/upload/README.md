# Photo wall

A visitor sends a photo and a caption with an ordinary HTML form (`Form::upload`). The file goes to R2 as it arrives, the
caption to D1, and the page shows the photos. The form works without JavaScript.

- [src/manifest.rs](src/manifest.rs): the field with the file, the bucket and the limit of 10 MiB in one line. The lines
  after it let everyone see the photos: without them, nobody could
- [src/photos.rs](src/photos.rs): the handler. It checks the caption, then what kind of picture the file begins as, then
  stores the file under a random name, and then adds the row
- [src/pages/home.html](src/pages/home.html): the form. The file field comes last

```sh
hermet dev
```

`tests/local.py` sends forms to `hermet dev`: files that are stored and shown as they were sent, and forms that are refused
and leave nothing in R2.

```sh
hermet build
sh ../../scripts/with-hermet-dev.sh 8816 / default python3 tests/local.py 8816
```

The sample is not deployed. A site that takes files from everyone also has to decide who removes one.
