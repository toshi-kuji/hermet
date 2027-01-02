#!/bin/sh
# Runs the checks that write (posting, review and publishing) against this sample served by hermet dev, with local
# storage only: nothing reaches Cloudflare, and nothing is written to the public demo. hermet dev needs neither Node.js
# nor Wrangler: it runs the build on workerd, with local stand-ins for D1, KV and the Shared Renderer's cache and purge.
# (The checks need Node.js; tests/posting-browser.mjs, in the default run, needs Playwright too.)
# Usage, in examples/knowledge-base after `hermet build`:
#   sh tests/local.sh            # tests/posting.mjs, tests/publishing.mjs, tests/posting-browser.mjs
#   sh tests/local.sh <command>  # another command; it gets the base URL in KB_BASE and the editor's name in KB_EDITOR
#   KB_MODE=local-checks sh tests/local.sh node tests/only-for.mjs   # the checks build (after hermet build --mode local-checks)
# Each run starts from empty local storage with the tables and sample rows of db/migrations/DB. The editor's name is a
# local value in .dev.vars (hermet dev reads it; the file is not committed). A .dev.vars with other content is left
# alone and the script stops: the checks need that name.
set -eu
port=8790
vars="EDITOR_NAME=local-editor"
if [ -f .dev.vars ] && [ "$(cat .dev.vars)" != "$vars" ]; then
  echo ".dev.vars is there with other content; these checks need it to be exactly: $vars"
  exit 1
fi
echo "$vars" > .dev.vars
export KB_BASE="http://127.0.0.1:$port" KB_EDITOR=local-editor
# Only this --fresh default run may seed the publishing checks' full queue.
if [ "${KB_MODE:-default}" = default ]; then
  export KB_FRESH_BASE="$KB_BASE"
fi
if [ "$#" -eq 0 ]; then
  # $1 is expanded by the inner sh -c, not this shell.
  # shellcheck disable=SC2016
  set -- sh -c 'node tests/posting.mjs "$1" && node tests/publishing.mjs "$1" && node tests/posting-browser.mjs "$1"' _ "$KB_BASE"
fi
exec sh ../../scripts/with-hermet-dev.sh "$port" / "${KB_MODE:-default}" "$@"
