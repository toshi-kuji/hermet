#!/bin/bash
# check-action-pins.mjs on files written here: what it accepts and what it refuses.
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
  out=$(node "$here/check-action-pins.mjs" "$rel" 2>&1)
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
try "a key written twice" 1 "not pinned" "$(job "      - uses: actions/checkout@v4
        uses: actions/checkout@$sha # v4.4.0")"
try "a line that ends in a carriage return alone" 1 "not a line feed" "$(job "      - name: Checkout # "$'\r'"        uses: actions/checkout@v4")"
try "a file that is not YAML" 1 "not read as YAML" "jobs: [ {"
try "a file that is neither a workflow nor an action" 1 "neither a workflow" "name: something else"
# The examples name the same commit and version as the workflows
other=0057852bfaa89a56745cba8c7296529d2fc39830
pair() { # <name> <expected exit> <expected text or ""> <the workflow's steps> <the example's steps>
  rm -rf "${work:?}"/*
  mkdir -p "$work/workflows" "$work/examples"
  job "$4" > "$work/workflows/w.yml"
  job "$5" > "$work/examples/e.yml"
  out=$(node "$here/check-action-pins.mjs" "--workflows=$rel/workflows" "--examples=$rel/examples" 2>&1)
  code=$?
  if [ "$code" != "$2" ] || { [ -n "$3" ] && ! printf '%s' "$out" | grep -q -- "$3"; }; then
    echo "NG  $1: exit $code, expected $2 | $out"
    fail=1
  else
    echo "OK  $1"
  fi
}
pair "an example at the workflows' commit" 0 "2 uses" "      - uses: actions/checkout@$sha # v4.4.0" "      - uses: actions/checkout@$sha # v4.4.0"
pair "an example left at an older commit" 1 "examples/e.yml:6: actions/checkout is at $other # v4.3.0 here and at $sha # v4.4.0" "      - uses: actions/checkout@$sha # v4.4.0" "      - uses: actions/checkout@$other # v4.3.0"
pair "an example with the commit moved and the version left" 1 "write the same in the example" "      - uses: actions/checkout@$sha # v4.4.0" "      - uses: actions/checkout@$sha # v4.3.0"
pair "an action only the example uses" 0 "2 uses" "      - uses: actions/checkout@$sha # v4.4.0" "      - uses: actions/cache@$other # v4.3.0"
pair "a workflow behind the example is the workflow's matter" 1 "examples/e.yml:6" "      - uses: actions/checkout@$other # v4.3.0" "      - uses: actions/checkout@$sha # v4.4.0"
both="      - uses: actions/checkout@$sha # v4.4.0
      - uses: actions/checkout@$other # v4.3.0"
pair "two commits in the workflows, the example at the older one" 1 "workflows/w.yml:7: actions/checkout is at $other # v4.3.0 here and at another" "$both" "      - uses: actions/checkout@$other # v4.3.0"
pair "two commits in the workflows, the example at the newer one" 1 "workflows/w.yml:6: actions/checkout is at $sha # v4.4.0 here and at another" "$both" "      - uses: actions/checkout@$sha # v4.4.0"
pair "two commits in the workflows for an action the example does not use" 0 "3 uses" "$both" "      - uses: actions/cache@$other # v4.3.0"
[ $fail -eq 0 ] && echo "check-action-pins: all cases as expected"
exit $fail
