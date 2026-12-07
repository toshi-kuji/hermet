#!/bin/bash
# check-action-pins.sh on files written here: what it accepts and what it refuses.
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
  out=$(bash "$here/check-action-pins.sh" "$rel" 2>&1)
  code=$?
  if [ "$code" != "$2" ] || { [ -n "$3" ] && ! printf '%s' "$out" | grep -q -- "$3"; }; then
    echo "NG  $1: exit $code, expected $2 | $out"
    fail=1
  else
    echo "OK  $1"
  fi
}
try "a commit with its version" 0 "1 uses" "      - uses: actions/checkout@$sha # v4.4.0"
try "this repository's own action" 0 "0 uses" "      - uses: ./.github/actions/hermet-tools"
try "a reusable workflow at a commit" 0 "1 uses" "    uses: owner/repo/.github/workflows/build.yml@$sha # v1.2.0"
try "a major version" 1 "not pinned" "      - uses: actions/checkout@v4"
try "a branch" 1 "not pinned" "      - uses: actions/checkout@main"
try "a short commit" 1 "not pinned" "      - uses: actions/checkout@11d5960 # v4.4.0"
try "a commit without its version" 1 "no version" "      - uses: actions/checkout@$sha"
try "a quoted tag" 1 "not pinned" "      - uses: \"actions/checkout@v4\""
try "no version at all" 1 "not pinned" "      - uses: actions/checkout"
[ $fail -eq 0 ] && echo "check-action-pins: all cases as expected"
exit $fail
