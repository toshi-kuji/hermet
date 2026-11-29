fn main() {
    // Build {hermet:head} and the CSP from the templates and CSS (this is not a Worker, so no Cloudflare configuration is read)
    hermet_build::run_static();
}
