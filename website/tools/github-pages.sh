#!/bin/sh
# Copies the built site (.hermet/public) to a folder GitHub Pages can serve from a project address
# (https://<owner>.github.io/<repository>/), where the site is not at the root of its host.
#
# Hermet writes same-site addresses from the root (/assets/…, /static/…). At a project address those would point
# outside the site, so this turns them into addresses relative to the page: ./… on a page at the site's top level,
# ../… on a page one folder down (guide/first.html), and so on.
# _headers is left out: it is for Cloudflare Static Assets, and GitHub Pages does not read it (so the Content Security
# Policy Hermet writes there is not applied on GitHub Pages).
#
# Temporary: on its own host (hermet.app) the site is served from the root, by Cloudflare, with _headers applied, and
# this script is not needed.
#
# usage: tools/github-pages.sh [output folder]   (run in website/, after hermet build; default output: _site)
set -eu
src=.hermet/public
out=${1:-_site}
out=${out%/}   # "_site/" and "_site" are the same folder: the paths find prints below start with "$out/"

[ -f "$src/index.html" ] || { echo "github-pages: $src/index.html not found. Run hermet build first" >&2; exit 1; }

rm -rf "$out"
mkdir -p "$out"
cp -R "$src"/. "$out"/
rm -f "$out/_headers" "$out/_redirects"

find "$out" -name '*.html' | while read -r page; do
  # The way from this page up to the site's top: ./ at the top level, ../ per folder below it
  below=${page#"$out"/}
  up=$(printf '%s' "$below" | sed -e 's#[^/]*$##' -e 's#[^/]*/#../#g')
  up=${up:-./}
  sed -e 's#\(src\|href\)="/\([^/"]\)#\1="'"$up"'\2#g' -e 's#href="/"#href="'"$up"'"#g' -e 's#url("/\([^/"]\)#url("'"$up"'\1#g' "$page" > "$page.tmp"
  mv "$page.tmp" "$page"
done

# Any attribute whose value is an address from the root (action, content, poster, …), not only the ones rewritten above:
# such a page would be published with a link that points outside the site
left=$(find "$out" -name '*.html' -exec grep -n -o -E '[a-zA-Z-]+="/[^/"][^"]*"|[a-zA-Z-]+="/"|url\("/[^/]' {} + | head -n 5 || true)
[ -z "$left" ] || { echo "github-pages: an address from the root is left:" >&2; echo "$left" >&2; exit 1; }
echo "github-pages: wrote $out ($(find "$out" -type f | wc -l | tr -d ' ') files)"
