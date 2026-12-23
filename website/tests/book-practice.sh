#!/usr/bin/env bash
# Section 2-7 in both editions uses this same starting site. The book is written
# for one released version, so this installs that version of the hermet command, as
# the book does, and the site builds with that version of Hermet. Nothing of this
# checkout but the practice files is used.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
# The version the book installs (docs/beginners-book). Change it together with the book.
version=0.13.0
cargo install hermet-cli --version "$version" --locked --root "$work/cli"
export PATH="$work/cli/bin:$PATH"
[[ $(hermet --version) == *"$version"* ]] || { echo "hermet on PATH is not $version: $(hermet --version)" >&2; exit 1; }
hermet new hidamari
cd hidamari
# Replace the directory, so a generated file cannot fill a gap in the book.
mv src ../hidamari-hello
cp -R "$repo/docs/beginners-book/practice/src" src

hermet check --full
hermet build
grep -Fq 'This page was rendered when the site was built.' .hermet/public/about.html || {
    echo 'Missing the practice text in the prerendered /about page' >&2
    exit 1
}

# Use the same build for both requests. The visit time changes on each request.
sh "$repo/scripts/with-hermet-dev.sh" 8816 / default bash -eu <<'REQUESTS'
for path in / /about; do
    status=$(curl -sS -o ../response -w '%{http_code}' "http://127.0.0.1:8816$path")
    if [[ $status != 200 ]]; then
        echo "GET $path returned $status, expected 200" >&2
        exit 1
    fi
    if [[ $path == / ]]; then
        for expected in '<h1>hidamari</h1>' 'Running on Hermet.' '<x-counter'; do
            if ! grep -Fq "$expected" ../response; then
                echo "GET / is missing $expected" >&2
                exit 1
            fi
        done
    else
        cmp .hermet/public/about.html ../response
    fi
done
REQUESTS

# An incomplete copy must fail and tell the reader which file is missing.
rm src/components/counter.html
if hermet check --full > ../missing.log 2>&1; then
    echo 'hermet check --full passed without components/counter.html' >&2
    exit 1
fi
grep -F 'components/counter.html' ../missing.log || { cat ../missing.log >&2; exit 1; }
