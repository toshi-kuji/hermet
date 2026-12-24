#!/usr/bin/env bash
# Section 2-7 and Chapter 33 in both editions use these same practice files. This builds
# them with the hermet on PATH and the crates of this checkout (as the book does), so a
# change to Hermet that breaks the practice files fails in the same pull request.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"

# Chapter 33: the manual, copied next to the hermet folder
ln -s "$repo" hermet
cp -R "$repo/docs/beginners-book/practice/manual" manual
(cd manual && hermet build) 2>&1 | tee manual.log
grep -Fq 'stores 3 generated pages and 6 files they need' manual.log || {
    echo 'The Service Worker of the manual does not store 3 pages and 6 files' >&2
    exit 1
}

# Section 2-7
hermet new hidamari --hermet-path "$repo"
cd hidamari
# Replace the directory, so a generated file cannot fill a gap in the book.
mv src ../hidamari-hello
cp -R "$repo/docs/beginners-book/practice/src" src

hermet check --full
hermet build
for expected in '<title>About | hidamari</title>' 'This page was rendered when the site was built.'; do
    grep -Fq "$expected" .hermet/public/about.html || {
        echo "Missing $expected in the prerendered /about page" >&2
        exit 1
    }
done

# Use the same build for both requests. The visit time changes on each request.
sh "$repo/scripts/with-hermet-dev.sh" 8816 / default bash -eu <<'REQUESTS'
for path in / /about; do
    status=$(curl -sS -o ../response -w '%{http_code}' "http://127.0.0.1:8816$path")
    if [[ $status != 200 ]]; then
        echo "GET $path returned $status, expected 200" >&2
        exit 1
    fi
    if [[ $path == / ]]; then
        for expected in '<title>hidamari</title>' '<h1>hidamari</h1>' 'Running on Hermet.' '<x-counter'; do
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
