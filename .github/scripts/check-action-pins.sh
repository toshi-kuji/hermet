#!/bin/bash
# Every action and reusable workflow from outside is named by a full commit SHA (40 hex digits), with its version in a
# comment beside it: `uses: actions/checkout@<sha> # v4.4.0`. A tag or a branch can be moved to other code by whoever
# owns that repository; a commit cannot. `./.github/…` (this repository's own) stays as it is.
#   bash .github/scripts/check-action-pins.sh [folder …]   exit 1 and one line for each `uses:` that is not pinned
# Looks at .github/workflows, .github/actions and docs/ci-examples unless folders are given (the test gives its own).
# To move a pin: `git ls-remote https://github.com/<owner>/<repo> 'refs/tags/v4*'`, take the commit of the release
# (the line that ends in ^{} for an annotated tag), and write it with the version in the comment.
set -u
cd "$(dirname "$0")/../.."
[ $# -gt 0 ] || set -- .github/workflows .github/actions docs/ci-examples
bad=0
count=0
while IFS= read -r line; do
  file=${line%%:*}
  rest=${line#*:}
  number=${rest%%:*}
  text=${rest#*:}
  # What follows `uses:`, without quotes and without the comment
  target=$(printf '%s' "$text" | sed -E 's/^[[:space:]-]*uses:[[:space:]]*//; s/[[:space:]]+#.*$//; s/^["'"'"']//; s/["'"'"']$//')
  case "$target" in
    ./*) continue ;;
  esac
  count=$((count + 1))
  if ! printf '%s' "$target" | grep -Eq '^[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+@[0-9a-f]{40}$'; then
    echo "$file:$number: $target is not pinned to a full commit SHA"
    bad=1
  elif ! printf '%s' "$text" | grep -Eq '#[[:space:]]*v[0-9]+(\.[0-9]+)*'; then
    echo "$file:$number: $target has no version in a comment beside it (# v4.4.0)"
    bad=1
  fi
done < <(grep -rnE '^[[:space:]-]*uses:' "$@" --include='*.yml' --include='*.yaml')
[ $bad -eq 0 ] && echo "action pins: $count uses of an action from outside, all pinned to a commit"
exit $bad
