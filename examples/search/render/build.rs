fn main() {
    // Build {hermet:head} and the CSP from the templates, the CSS and the Client Island's <script> of this package.
    // It is not a Worker: its JS is carried by the render program, which writes it with the pages
    hermet_build::run_static();
}
