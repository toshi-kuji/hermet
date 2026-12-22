#!/usr/bin/env bash
# The checks of a release that need no token and publish nothing. One set, run in two places, so that they cannot
# disagree:
#   - the Release workflow (release.yml), before it makes the tag;
#   - the Release checks workflow (release-checks.yml), on a pull request that changes the version.
#
# Run from the root of the repository, one check at a time:
#   release-checks.sh version [vX.Y.Z]   prints the version of the release, vX.Y.Z: the one in crates/hermet-cli/Cargo.toml.
#                                        A version that is given must be that one
#   release-checks.sh places vX.Y.Z      every place that names the version names this one (the list is at the top of
#                                        release.yml)
#   release-checks.sh baseline vX.Y.Z    the Cloudflare versions of this release are recorded, compared and reviewed, and
#                                        agree with the repository (cloudflare-baseline.md; asks no server)
#   release-checks.sh tag vX.Y.Z         the tag does not exist yet (asks the repository, GITHUB_REPOSITORY)
#   release-checks.sh locks              the three lock files match the crates
#   release-checks.sh package            the crates can be packaged (builds them; no token must be in the environment)
#
# ROOT is the folder the files are read from (the test gives a copy); the current folder when it is not set.
set -euo pipefail
root=${ROOT:-.}

fail() { echo "$1" >&2; exit 1; }

# The first `version = "…"` line of a manifest: the package's own
version_of() { sed -n 's/^version = "\(.*\)"$/\1/p' "$1" | head -1; }

well_formed() {
  [[ "$1" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "The version must look like v1.2.3 (got \"$1\")."
}

case "${1:-}" in
  version)
    found=$(version_of "$root/crates/hermet-cli/Cargo.toml")
    [ -n "$found" ] || fail "crates/hermet-cli/Cargo.toml has no version."
    version="v$found"
    well_formed "$version"
    given=${2:-}
    if [ -n "$given" ]; then
      well_formed "$given"
      [ "$given" = "$version" ] || fail "The version given is $given, and crates/hermet-cli/Cargo.toml is version $found: set the version in the crates first, or run without a version."
    fi
    echo "$version"
    ;;

  places)
    version=${2:-}
    well_formed "$version"
    number=${version#v}
    # Every crate, and the website that goes out with them, has the version being released
    for manifest in "$root"/crates/*/Cargo.toml "$root/website/Cargo.toml"; do
      found=$(version_of "$manifest")
      [ "v$found" = "$version" ] || fail "${manifest#"$root"/} is version $found, not $number: set the version in the crates first."
    done
    # Where one crate names another for crates.io (version = "=X.Y.Z" beside its path), it is this version
    for manifest in crates/hermet-build/Cargo.toml crates/hermet-cli/Cargo.toml; do
      if grep -E 'version = "=[0-9]' "$root/$manifest" | grep -v -F "version = \"=$number\"" | grep -q .; then
        fail "$manifest names another Hermet crate at a version that is not $number: set it there first."
      fi
    done
    # The install lines name the version being released (the README's, the website's README, and the one the
    # website shows). They install from crates.io, where the Release workflow publishes this version
    for file in README.md website/README.md website/src/components/start_commands.html; do
      grep -q -- "cargo install hermet-cli --version $number --locked" "$root/$file" \
        || fail "$file does not have the install line with --version $number: change the version there first."
    done
    # The guide on the website names the version too: in its install line (the code is highlighted there, so the
    # version stands between two tags), in the output of hermet --version, and where it says what it was written for
    guide=website/src/components/guide/chapters
    if ! grep -q -F -- ">$number<" "$root/$guide/setup.html" || ! grep -q -F "<code>hermet $number</code>" "$root/$guide/setup.html"; then
      fail "$guide/setup.html does not name $number in its install line and in the output of hermet --version: change them first."
    fi
    for file in "$guide/about.html" website/src/pages/guide/index.html website/src/pages/guide/chapter.html; do
      grep -q -F "(version $number)" "$root/$file" || fail "$file does not say (version $number): change the version there first."
    done
    echo "Every place names $number."
    ;;

  baseline)
    version=${2:-}
    well_formed "$version"
    here=$(cd "$(dirname "$0")" && pwd)
    (cd "$root" && python3 "$here/cloudflare-baseline.py" check "${version#v}")
    ;;

  tag)
    version=${2:-}
    well_formed "$version"
    [ -n "${GITHUB_REPOSITORY:-}" ] || fail "GITHUB_REPOSITORY is not set: which repository to ask for the tag."
    # A failure to ask is not "no such tag": the check stops
    found=$(git ls-remote --tags "https://github.com/$GITHUB_REPOSITORY" "refs/tags/$version") \
      || fail "Could not ask $GITHUB_REPOSITORY for the tag $version."
    [ -z "$found" ] || fail "The tag $version already exists; choose another version."
    echo "There is no tag $version yet."
    ;;

  locks)
    cargo metadata --locked --format-version 1 --manifest-path "$root/Cargo.toml" > /dev/null
    cargo metadata --locked --format-version 1 --manifest-path "$root/crates/hermet-cli/Cargo.toml" > /dev/null
    cargo metadata --locked --format-version 1 --manifest-path "$root/website/Cargo.toml" > /dev/null
    echo "The three lock files match the crates."
    ;;

  package)
    # Build scripts of dependencies run in these builds: the crates.io token is never given to them
    [ -z "${CARGO_REGISTRY_TOKEN:-}" ] || fail "CARGO_REGISTRY_TOKEN is set: the crates are packaged without the token."
    here=$(cd "$root" && pwd)
    # The three of the workspace, built from their packages as crates.io would hold them (the two that
    # hermet-build needs come from this same run, not from crates.io, where this version is not yet)
    cargo package --locked --manifest-path "$here/Cargo.toml" -p hermet-syntax -p hermet-config -p hermet-build
    # hermet-cli has its own lock file, and its three Hermet crates are not on crates.io at this version yet:
    # they are taken from this checkout in their place, so that its package is made and built here too
    # (what is only in the package shows: a file the code includes that is left out, a manifest crates.io refuses)
    cargo package --locked --manifest-path "$here/crates/hermet-cli/Cargo.toml" \
      --config "patch.crates-io.hermet-syntax.path=\"$here/crates/hermet-syntax\"" \
      --config "patch.crates-io.hermet-config.path=\"$here/crates/hermet-config\"" \
      --config "patch.crates-io.hermet-build.path=\"$here/crates/hermet-build\""
    ;;

  *)
    fail "Usage: release-checks.sh version [vX.Y.Z] | places vX.Y.Z | baseline vX.Y.Z | tag vX.Y.Z | locks | package"
    ;;
esac
