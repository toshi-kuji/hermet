#!/usr/bin/env bash
# Runs the tests it is given by name, and fails unless each of them ran. `cargo test -- --exact <name>` alone succeeds
# with 0 tests when a test was renamed, and a test that needs a variable which is not set ends at once and counts as
# passed (it says "skipped: set …").
#
#   bash scripts/named-tests.sh <test>... -- <the arguments of cargo test, without --locked>
#
# One test at a time: parallel builds can take worker-build's wasm-bindgen from each other.
set -uo pipefail

names=()
while [ $# -gt 0 ] && [ "$1" != -- ]; do names+=("$1"); shift; done
if [ ${#names[@]} -eq 0 ] || [ $# -eq 0 ]; then
  echo "usage: named-tests.sh <test>... -- <arguments of cargo test>" >&2; exit 2
fi
shift
log=$(mktemp)
trap 'rm -f "$log"' EXIT

cargo test --locked "$@" -- --exact --nocapture --test-threads=1 "${names[@]}" 2>&1 | tee "$log" || exit 1

failed=0
for name in "${names[@]}"; do
  # What the test prints comes between its name and "ok"
  if ! grep -qF "test $name ... " "$log" || grep -qF "test $name ... ignored" "$log"; then
    echo "Did not run: $name" >&2; failed=1
  fi
done
if grep -qF "skipped: set " "$log"; then echo "A test was skipped (see \"skipped: set …\" above)." >&2; failed=1; fi
exit $failed
