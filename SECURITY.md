# Security policy

Hermet is an early prototype. It has had no independent security audit, and it is provided as is, without warranty
(see [LICENSE](LICENSE)). What it enforces (which data may reach HTML that is cached for everyone, what a GET may do,
the Content-Security-Policy it writes, and so on) is described in the [README](README.md) and checked by its own tests.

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
