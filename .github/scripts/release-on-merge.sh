#!/usr/bin/env bash
# Decides whether the commit CI has just passed on main is a release that has not been made, and if so starts the
# Release workflow for it. Run by .github/workflows/release-on-merge.yml from a checkout of that commit, with
# REPO (owner/name), SHA (the commit CI passed on) and GH_TOKEN set.
#
# It starts a release only when all of these hold; otherwise it says why not and ends without an error:
#   - SHA is still the head of main (a later merge is judged by its own CI run);
#   - the version in crates/hermet-cli/Cargo.toml has no tag vX.Y.Z yet (so an ordinary merge starts nothing: its
#     version was released before).
# The Release workflow checks everything else itself (every crate and the website at that version, the lock files,
# the token) and stops before the tag when something is off.
set -euo pipefail

: "${REPO:?}" "${SHA:?}"

head=$(gh api "repos/$REPO/branches/main" --jq '.commit.sha')
if [ "$head" != "$SHA" ]; then
  echo "main is at $head, not at $SHA: nothing started (the newer commit is judged by its own CI run)."
  exit 0
fi

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' crates/hermet-cli/Cargo.toml | head -1)
if ! [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "crates/hermet-cli/Cargo.toml has the version \"$version\", which is not X.Y.Z." >&2
  exit 1
fi

# The tag is looked up by its exact name. A failed look-up is an error, not "no tag": a release is not started on a guess
tags=$(gh api "repos/$REPO/git/matching-refs/tags/v$version" --jq '.[].ref')
if printf '%s\n' "$tags" | grep -q -x -F "refs/tags/v$version"; then
  echo "v$version is released already: nothing started."
  exit 0
fi

gh api -X POST "repos/$REPO/actions/workflows/release.yml/dispatches" -f ref=main -f "inputs[version]=v$version"
echo "Started the Release workflow for v$version on main ($SHA)."
