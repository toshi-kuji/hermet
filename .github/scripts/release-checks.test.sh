#!/usr/bin/env bash
# Tests release-checks.sh on copies of the files that name the version: the repository as it is passes, and each place
# left at another version is found and named. Also reads the two workflows for the checks they run. Builds nothing and
# asks no server (`locks`, `package` and `tag` are run by the workflows themselves; cloudflare-baseline.test.mjs has the cases of `baseline`). Needs bash, sed, grep and Node.js.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0
checks="$here/release-checks.sh"

# The files `version` and `places` read, as they are in the repository
places="README.md website/README.md website/Cargo.toml website/src/components/start_commands.html
website/src/components/guide/chapters/setup.html website/src/components/guide/chapters/about.html"
for manifest in "$repo"/crates/*/Cargo.toml; do places="$places ${manifest#"$repo"/}"; done
copy() {
  rm -rf "$work/site"
  for file in $places; do
    mkdir -p "$work/site/$(dirname "$file")"
    cp "$repo/$file" "$work/site/$file"
  done
}

copy
version=$(ROOT="$work/site" bash "$checks" version 2>&1); rc=$?
if [ "$rc" = 0 ] && [[ "$version" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "ok    the version is read from crates/hermet-cli/Cargo.toml ($version)"
else
  echo "FAIL  version: exit $rc: $version"; failed=1; version=v0.0.0
fi
number=${version#v}
# A version that no file of the repository has
other=9.9.9

out=$(ROOT="$work/site" bash "$checks" version "$version" 2>&1); rc=$?
[ "$rc" = 0 ] && [ "$out" = "$version" ] && echo "ok    the same version, given, is accepted" || { echo "FAIL  version given: exit $rc: $out"; failed=1; }
out=$(ROOT="$work/site" bash "$checks" version "v$other" 2>&1); rc=$?
[ "$rc" != 0 ] && grep -q -F "The version given is v$other" <<< "$out" && echo "ok    another version, given, is refused" || { echo "FAIL  another version given: exit $rc: $out"; failed=1; }
out=$(ROOT="$work/site" bash "$checks" version "$number" 2>&1); rc=$?
[ "$rc" != 0 ] && grep -q -F "must look like v1.2.3" <<< "$out" && echo "ok    a version without the v is refused" || { echo "FAIL  version without v: exit $rc: $out"; failed=1; }

out=$(ROOT="$work/site" bash "$checks" places "$version" 2>&1); rc=$?
[ "$rc" = 0 ] && echo "ok    every place of the repository names $number" || { echo "FAIL  places, the repository as it is: exit $rc: $out"; failed=1; }

# One place at a time is left at another version: the check stops and names the file
# $1: what the case is, $2: the file, $3: the sed script that changes it, $4: a part of the message
left_behind() {
  copy
  sed -i "$3" "$work/site/$2"
  if cmp -s "$repo/$2" "$work/site/$2"; then
    echo "FAIL  $1: the case changed nothing in $2"; failed=1; return
  fi
  out=$(ROOT="$work/site" bash "$checks" places "$version" 2>&1); rc=$?
  if [ "$rc" != 0 ] && grep -q -F "$4" <<< "$out"; then
    echo "ok    $1"
  else
    echo "FAIL  $1: exit $rc: $out"; failed=1
  fi
}
quoted=${number//./\\.}
for manifest in "$repo"/crates/*/Cargo.toml "$repo/website/Cargo.toml"; do
  file=${manifest#"$repo"/}
  left_behind "a crate at another version: $file" "$file" "0,/^version = \"$quoted\"\$/s//version = \"$other\"/" "$file is version $other"
done
for file in crates/hermet-build/Cargo.toml crates/hermet-cli/Cargo.toml; do
  left_behind "a crate named at another version in $file" "$file" "0,/version = \"=$quoted\"/s//version = \"=$other\"/" "$file names another Hermet crate"
done
for file in README.md website/README.md website/src/components/start_commands.html; do
  left_behind "the install line of $file" "$file" "s/--version $quoted --locked/--version $other --locked/" "$file does not have the install line"
done
guide=website/src/components/guide/chapters
left_behind "the guide's install line" "$guide/setup.html" "s/>$quoted</>$other</" "$guide/setup.html does not name $number"
left_behind "the guide's output of hermet --version" "$guide/setup.html" "s/<code>hermet $quoted<\/code>/<code>hermet $other<\/code>/" "$guide/setup.html does not name $number"
left_behind "(version …) in $guide/about.html" "$guide/about.html" "s/(version $quoted)/(version $other)/" "$guide/about.html does not say (version $number)"

# The other checks stop before they do anything when they are called wrongly
out=$(bash "$checks" tag "$number" 2>&1); rc=$?
[ "$rc" != 0 ] && grep -q -F "must look like v1.2.3" <<< "$out" && echo "ok    tag refuses a version without the v" || { echo "FAIL  tag: exit $rc: $out"; failed=1; }
out=$(ROOT="$work/site" bash "$checks" baseline "$version" 2>&1); rc=$?
[ "$rc" != 0 ] && grep -q -F ".github/cloudflare-baseline.json is missing" <<< "$out" && echo "ok    a release without its Cloudflare versions is refused" || { echo "FAIL  baseline: exit $rc: $out"; failed=1; }
out=$(CARGO_REGISTRY_TOKEN=a-token bash "$checks" package 2>&1); rc=$?
[ "$rc" != 0 ] && grep -q -F "packaged without the token" <<< "$out" && echo "ok    package refuses to run with the crates.io token" || { echo "FAIL  package with the token: exit $rc: $out"; failed=1; }
out=$(bash "$checks" 2>&1); rc=$?
[ "$rc" != 0 ] && grep -q -F "Usage:" <<< "$out" && echo "ok    no check named: the usage" || { echo "FAIL  no check named: exit $rc: $out"; failed=1; }

# Both workflows run the same checks, from this one script: the release all of them before the tag, the pull request
# the same ones
calls() { sed -n 's/^.*bash \.github\/scripts\/release-checks\.sh \([a-z]*\).*$/\1/p' "$1" | sort -u | tr '\n' ' '; }
want="baseline locks package places tag version "
for workflow in release.yml release-checks.yml; do
  got=$(calls "$here/../workflows/$workflow")
  [ "$got" = "$want" ] && echo "ok    $workflow runs version, places, baseline, tag, locks and package" || { echo "FAIL  the checks $workflow runs: $got"; failed=1; }
done
# In the Release workflow they come before the tag and draft release are made, and finalization publishes the draft later
release="$here/../workflows/release.yml"
last_check=$(grep -n 'release-checks\.sh' "$release" | tail -1 | cut -d: -f1)
tag_made=$(grep -n 'gh release create "\$VERSION" --draft' "$release" | head -1 | cut -d: -f1)
finalized=$(grep -n 'gh release edit "\$VERSION" --draft=false' "$release" | head -1 | cut -d: -f1)
if [ -n "$last_check" ] && [ -n "$tag_made" ] && [ "$last_check" -lt "$tag_made" ]; then
  echo "ok    the Release workflow runs the checks before it makes the tag and draft release"
else
  echo "FAIL  the checks (line ${last_check:-none}) are not before the draft release (line ${tag_made:-none}) in release.yml"; failed=1
fi
if [ -n "$tag_made" ] && [ -n "$finalized" ] && [ "$tag_made" -lt "$finalized" ]; then
  echo "ok    the Release workflow publishes the draft release after creating it"
else
  echo "FAIL  draft release (line ${tag_made:-none}) is not published later (line ${finalized:-none}) in release.yml"; failed=1
fi
concurrency=$(awk '/^concurrency:$/ {show=1; print; next} /^[^ ]/ {show=0} show {print}' "$release")
if grep -Fxq 'concurrency:' <<< "$concurrency" && grep -Fxq '  cancel-in-progress: false' <<< "$concurrency"; then
  echo "ok    the Release workflow serializes runs with cancel-in-progress: false"
else
  echo "FAIL  release.yml is missing a top-level concurrency block with cancel-in-progress: false"; failed=1
fi
# The pull request's workflow has no secret and makes nothing
checks_workflow="$here/../workflows/release-checks.yml"
if grep -q -E 'secrets\.|gh release|cargo publish|publish-crates\.sh' "$checks_workflow"; then
  echo "FAIL  release-checks.yml names a secret or a step that publishes"; failed=1
else
  echo "ok    release-checks.yml uses no secret and publishes nothing"
fi

exit "$failed"
