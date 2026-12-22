# Security policy

Hermet is under active development. We welcome responsible disclosure of security issues.

The [README](README.md) describes Hermet's security protections, including shared cache isolation, restrictions on GET
requests, and Content Security Policy generation. Automated tests check these protections. Some have also been tested
manually on Cloudflare. Hermet has not undergone an independent security audit.

## Supported versions

Only the newest tagged version gets fixes. There are no maintained older versions.

## Reporting a vulnerability

Please do not open a public issue for a vulnerability.

Report it in private through GitHub: on this repository's **Security** tab, choose **Report a vulnerability**
(GitHub's private vulnerability reporting). Say what you found, how to reproduce it, and which version or commit it
is in.

This is a personal project, so there is no promised response time. A confirmed report is answered in that private
thread, fixed in the newest version, and credited in the fix unless you ask not to be.

## What counts

- Hermet letting one visitor's data into HTML that is cached for everyone, or serving a members-only page or file to
  someone who may not see it.
- A way around the checks the build makes (templates, the Content-Security-Policy and its hashes, Trusted Types).
- A problem in the `hermet` command that exposes credentials or writes somewhere it should not.

Not covered here: a site's own code, Cloudflare itself, and `hermet dev`'s local stand-ins being less strict than
Cloudflare's services (they are for development on your own machine and listen on 127.0.0.1 only).
