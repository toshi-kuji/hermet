#!/bin/bash
# check-action-pins.rb on files written here: what it accepts and what it refuses.
#   bash .github/scripts/check-action-pins.test.sh
set -u
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "$here/../../.pins-test.XXXXXX")
trap 'rm -rf "$work"' EXIT
rel=${work#"$here/../../"}
sha=11d5960a326750d5838078e36cf38b85af677262
fail=0
try() { # <name> <expected exit> <expected text or ""> <file content>
  printf '%s\n' "$4" > "$work/w.yml"
  out=$(ruby "$here/check-action-pins.rb" "$rel" 2>&1)
  code=$?
  if [ "$code" != "$2" ] || { [ -n "$3" ] && ! printf '%s' "$out" | grep -q -- "$3"; }; then
    echo "NG  $1: exit $code, expected $2 | $out"
    fail=1
  else
    echo "OK  $1"
  fi
}
job() { # a workflow with one job whose steps are the lines given
  printf 'on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n%s\n' "$1"
}
try "a commit with its version" 0 "1 uses" "$(job "      - uses: actions/checkout@$sha # v4.4.0")"
try "this repository's own action" 0 "0 uses" "$(job "      - uses: ./.github/actions/hermet-tools")"
try "a reusable workflow at a commit" 0 "1 uses" "jobs:
  build:
    uses: owner/repo/.github/workflows/build.yml@$sha # v1.2.0"
try "a composite action's steps" 1 "not pinned" "runs:
  using: composite
  steps:
    - uses: actions/cache@v4"
try "a major version" 1 "not pinned" "$(job "      - uses: actions/checkout@v4")"
try "a branch" 1 "not pinned" "$(job "      - uses: actions/checkout@main")"
try "a short commit" 1 "not pinned" "$(job "      - uses: actions/checkout@11d5960 # v4.4.0")"
try "a commit without its version" 1 "no version" "$(job "      - uses: actions/checkout@$sha")"
try "a quoted tag" 1 "not pinned" "$(job "      - uses: \"actions/checkout@v4\"")"
try "no version at all" 1 "not pinned" "$(job "      - uses: actions/checkout")"
# Spellings a search for lines that start with uses: does not see
try "a quoted key" 1 "not pinned" "$(job "      - \"uses\": actions/checkout@v4")"
try "a step written inline" 1 "not pinned" "$(job "      - { uses: actions/checkout@v4 }")"
try "a step written inline, pinned" 0 "1 uses" "$(job "      - { uses: actions/checkout@$sha } # v4.4.0")"
try "steps written inline" 1 "not pinned" "jobs: { build: { runs-on: ubuntu-latest, steps: [ { uses: actions/checkout@v4 } ] } }"
try "a reusable workflow under a quoted key" 1 "not pinned" "jobs:
  build:
    'uses': owner/repo/.github/workflows/build.yml@main"
try "a key after other keys of the step" 1 "not pinned" "$(job "      - name: Checkout
        with: { fetch-depth: 0 }
        uses: actions/checkout@v4")"
try "a step kept under an anchor and used again" 1 "w.yml:7: actions/checkout@v4" "$(job "      - &checkout
        uses: actions/checkout@v4
      - *checkout")"
try "a value over two lines" 1 "not pinned" "$(job "      - uses: >-
          actions/checkout@v4")"
try "an input named uses is not a step's uses" 0 "1 uses" "$(job "      - uses: actions/checkout@$sha # v4.4.0
        with:
          uses: v4")"
try "a file that is not YAML" 1 "not read as YAML" "jobs: [ {"
try "a file that is neither a workflow nor an action" 1 "neither a workflow" "name: something else"
[ $fail -eq 0 ] && echo "check-action-pins: all cases as expected"
exit $fail
