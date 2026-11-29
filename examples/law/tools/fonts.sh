#!/bin/sh
# Puts the serif typeface for the body text (Noto Serif JP, 400) into static/fonts/ (plan 11.2). Uses neither Node.js nor npm
# (since 2026-11-22; before that, tools/fonts.cjs copied the files from npm's node_modules).
#   - Fetches the @fontsource/noto-serif-jp tarball from the npm registry and checks its SHA-512 (same value as the integrity in the old package-lock.json)
#   - Extracts into static/fonts/ only the woff2 files referenced by the @font-face rules in src/global.css (/* fonts:begin */ … /* fonts:end */)
# The fonts are under the SIL Open Font License 1.1. They are not committed (static/fonts/ is in .gitignore).
# To upgrade, change FONT_VERSION and FONT_SHA512, and regenerate the @font-face rules in global.css from that version's 400.css.
# Usage (in examples/law): sh tools/fonts.sh [where to keep the tarball; defaults to a temp directory; CI passes a cached location]
# Requires: curl, tar, sha512sum (shasum on macOS), grep, sed.
set -eu
FONT_VERSION=5.3.1
FONT_SHA512=7b0315157986d48a79bb53e8d44d4cdeaaa6f21b05aa36b4ff6eaf92868dca53d75bda67984701444a97c69f85b34df0a66848084eaac9804dd9b6df36db11f5
URL="https://registry.npmjs.org/@fontsource/noto-serif-jp/-/noto-serif-jp-$FONT_VERSION.tgz"

cd "$(dirname "$0")/.."
TMP=$(mktemp -d); trap 'rm -rf "$TMP"' EXIT
TGZ=${1:-$TMP/fonts.tgz}

sum() { if command -v sha512sum >/dev/null 2>&1; then sha512sum "$1"; else shasum -a 512 "$1"; fi | cut -d' ' -f1; }
if [ ! -f "$TGZ" ] || [ "$(sum "$TGZ")" != "$FONT_SHA512" ]; then
  mkdir -p "$(dirname "$TGZ")"
  curl -fsSL --retry 3 -o "$TGZ" "$URL"
fi
if [ "$(sum "$TGZ")" != "$FONT_SHA512" ]; then
  echo "SHA-512 of the font tarball does not match ($URL)" >&2
  exit 1
fi

# Files referenced by global.css (fonts/<name>.woff2)
grep -o 'url("fonts/[^"]*\.woff2")' src/global.css | sed 's#url("fonts/##; s#")##' | sort -u > "$TMP/want"
n=$(wc -l < "$TMP/want" | tr -d ' ')
if [ "$n" -eq 0 ]; then echo "no @font-face fonts in src/global.css" >&2; exit 1; fi

rm -rf static/fonts
mkdir -p static/fonts "$TMP/x"
sed 's#^#package/files/#' "$TMP/want" > "$TMP/members"
tar -xzf "$TGZ" -C "$TMP/x" -T "$TMP/members"
while read -r f; do
  mv "$TMP/x/package/files/$f" static/fonts/
done < "$TMP/want"
echo "static/fonts/: $n files (@fontsource/noto-serif-jp $FONT_VERSION)"
