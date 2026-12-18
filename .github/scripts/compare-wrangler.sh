#!/usr/bin/env bash
# Run from the repository root with WRANGLER and HERMET_WORKERD_BIN set to absolute paths.
set -euo pipefail
: "${WRANGLER:?}" "${HERMET_WORKERD_BIN:?}"
export WRANGLER_SEND_METRICS=false
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
failed=0
for suite in front d1 r2 kv; do
  original="crates/hermet-cli/tests/$suite"
  copy="$scratch/$suite"
  cp -R "$original" "$copy"
  rm "$copy/expected.txt"
  echo "Recording Wrangler's $suite answers"
  if ! timeout -k 10s 180s bash "$copy/run.sh" record || ! test -s "$copy/expected.txt"; then
    echo "Wrangler failed to record $suite"
    failed=1
  elif ! diff -u "$original/expected.txt" "$copy/expected.txt"; then
    echo "Wrangler's $suite answers changed"
    failed=1
  fi
  echo "Checking Hermet's $suite answers on the proposed runtime"
  timeout -k 10s 180s bash "$original/run.sh" || failed=1
done
exit "$failed"
