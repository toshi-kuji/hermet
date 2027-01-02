#!/usr/bin/env bash
# Publishes the four crates behind the hermet command on crates.io. Run by publish-crate.yml at the
# released commit, from the root of the repository, with VERSION (vX.Y.Z) set, one crate at a time, in the
# order the crates need each other (hermet-syntax, hermet-config, hermet-build, hermet-cli):
#
#   publish-crates.sh verify <crate>    without CARGO_REGISTRY_TOKEN
#   publish-crates.sh publish <crate>   with CARGO_REGISTRY_TOKEN
#
# Verification runs dependency code on its own runner. Only a SHA-256 digest crosses to a fresh checkout.
# Before cargo publish, package the same sources without building and require a match. Cargo repackages
# during upload, so check the index checksum as well before continuing to the next crate.
#
# For each crate:
#   - its version is already listed on crates.io: passed over by both (a run that stopped half way is finished by
#     running again). It is not built again, but a crate that needs it is verified against it as it is there;
#   - it is listed and yanked: the script stops. A yanked version cannot be published again and does not install;
#   - it is not listed: `verify` builds its package, and `publish` uploads it. If cargo says the version already
#     exists (the index read here was behind), that is taken for published.
# After an upload, `publish` waits until the index lists the exact version, not yanked, and stops after a bounded
# time if it does not. `cargo publish` itself can come back successful while it is
# still waiting for the index, so its exit status alone does not say that the next crate, or `cargo install`, will
# find the version.
#
# `publish-crates.test.sh` runs the steps against a local stand-in for the index and for cargo.
set -euo pipefail

# Keep the token out of subprocesses, including curl and the comparison package.
# Only the cargo publish invocation below gets it back in its environment.
export -n CARGO_REGISTRY_TOKEN

version=${VERSION#v}
index=${CRATES_INDEX:-https://index.crates.io}
tries=${INDEX_WAIT_TRIES:-60}      # times the index is read while waiting for a version
pause=${INDEX_WAIT_SECONDS:-10}    # seconds between two reads

# What is read from the index and what cargo prints are kept in one folder, removed when the script ends, however
# it ends. The folder is made here and not where a file is needed: `state` runs inside $(…), a shell of its own,
# and a file made there could not be remembered for removal here
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# The workspace and the standalone CLI would otherwise write to different target directories.
export CARGO_TARGET_DIR="$tmp/target"

checksum() {
  sha256sum "$CARGO_TARGET_DIR/package/$1-$version.crate" | cut -d ' ' -f 1
}

write_checksum() {
  if [ -n "${GITHUB_OUTPUT:-}" ]; then
    echo "checksum=$1" >> "$GITHUB_OUTPUT"
  fi
}

index_checksum() {
  local line cksum
  line=$(grep -F "\"vers\":\"$version\"" "$tmp/index-$1" || true)
  cksum=$(sed -n 's/.*"cksum":"\([0-9a-f]\{64\}\)".*/\1/p' <<< "$line" | head -1)
  if [[ ! "$cksum" =~ ^[0-9a-f]{64}$ ]]; then
    echo "The crates.io index entry for $1 $version has no valid SHA-256 checksum." >&2
    return 1
  fi
  echo "$cksum"
}

# The address of a crate's file in the index (names of four characters or more: ab/cd/abcdef)
index_url() {
  [ "${#1}" -ge 4 ] || { echo "The index address of a name shorter than four characters ($1) is not written here." >&2; return 1; }
  echo "$index/${1:0:2}/${1:2:2}/$1"
}

# Prints `listed`, `mismatch`, `yanked` or `absent` for this version of a crate. A crate the index does not know (404) is
# `absent`. Anything else that is not an answer (the index cannot be reached, another status) is a failure, not `absent`.
state() {
  local url body code line
  url=$(index_url "$1") || return 1
  body=$tmp/index-$1
  # Bounded in time: an index that does not answer (packets dropped, not refused) would otherwise hold one read for as
  # long as curl's defaults allow, and the wait below repeats the read. At most about 80 seconds for one read
  if ! code=$(curl -s --connect-timeout 10 --max-time 20 --retry 3 --retry-max-time 60 -o "$body" -w '%{http_code}' "$url"); then
    echo "Could not reach the crates.io index for $1." >&2; return 1
  fi
  case "$code" in
    200)
      line=$(grep -F "\"vers\":\"$version\"" "$body" || true)
      if [ -z "$line" ]; then echo absent
      elif grep -q -F '"yanked":false' <<< "$line"; then
        if [ -n "${VERIFIED_SHA256:-}" ] && ! grep -q -F "\"cksum\":\"$VERIFIED_SHA256\"" <<< "$line"; then
          echo mismatch
        else
          echo listed
        fi
      else echo yanked
      fi ;;
    404) echo absent ;;
    *) echo "The crates.io index answered $code for $1." >&2; return 1 ;;
  esac
}

wait_until_listed() {
  local i s failed=0
  for ((i = 1; i <= tries; i++)); do
    # A read that fails here (the index cannot be reached, or answers something else) is "not listed yet", not the end:
    # the version is uploaded by now, and stopping would leave the crates after it unpublished for one bad answer
    s=$(state "$1") || { s=unread; failed=$((failed + 1)); }
    case "$s" in
      mismatch) echo "The crates.io checksum for $1 $version differs from the verified package." >&2; return 1 ;;
      listed) echo "$1 $version is listed on crates.io."; return 0 ;;
      yanked) echo "$1 $version is on crates.io and yanked: it cannot be installed. Release a new version." >&2; return 1 ;;
    esac
    [ "$i" -lt "$tries" ] && sleep "$pause"
  done
  if [ "$failed" -gt 0 ]; then
    echo "$1 $version was uploaded, and the crates.io index did not show it listed in $tries reads, $failed of which failed (the index could not be read). Run this job again later: it passes over what is listed." >&2
  else
    echo "$1 $version was uploaded, and the crates.io index did not list it after $tries reads. Run this job again later: it passes over what is listed." >&2
  fi
  return 1
}

# The arguments of cargo that name a crate. hermet-cli is a package of its own, with its own lock file
cargo_args() {
  case "$1" in
    hermet-syntax|hermet-config|hermet-build) echo "-p $1" ;;
    hermet-cli) echo "--manifest-path crates/hermet-cli/Cargo.toml" ;;
    *) echo "Not one of the four crates: $1" >&2; return 1 ;;
  esac
}

verify() {
  local crate=$1 s args digest
  args=$(cargo_args "$crate")
  if [ -n "${CARGO_REGISTRY_TOKEN:-}" ]; then
    echo "verify builds the crate, which runs code of its dependencies: it does not run with CARGO_REGISTRY_TOKEN set. Give the token to the publish steps only." >&2
    return 1
  fi
  s=$(state "$crate")
  case "$s" in
    listed)
      digest=$(index_checksum "$crate")
      write_checksum "$digest"
      echo "$crate $version is already on crates.io: nothing to verify."
      return 0 ;;
    yanked) echo "$crate $version is on crates.io and yanked: it cannot be published again or installed. Release a new version." >&2; return 1 ;;
  esac
  # shellcheck disable=SC2086
  cargo package --locked $args
  digest=$(checksum "$crate")
  write_checksum "$digest"
  echo "$crate $version builds from its package, against the crates on crates.io."
}

publish() {
  local crate=$1 s args log rc digest
  args=$(cargo_args "$crate")
  s=$(state "$crate")
  case "$s" in
    mismatch) echo "The crates.io checksum for $crate $version differs from the verified package." >&2; return 1 ;;
    listed)
      digest=$(index_checksum "$crate")
      write_checksum "$digest"
      echo "$crate $version is already on crates.io: passed over."
      return 0 ;;
    yanked) echo "$crate $version is on crates.io and yanked: it cannot be published again or installed. Release a new version." >&2; return 1 ;;
  esac
  # If verification skipped a listed version but this runner cannot see it, do not upload.
  if [[ ! ${VERIFIED_SHA256:-} =~ ^[0-9a-f]{64}$ ]]; then
    echo "No verified package checksum for $crate $version." >&2
    return 1
  fi
  # shellcheck disable=SC2086
  cargo package --locked --no-verify $args
  if [ "$(checksum "$crate")" != "$VERIFIED_SHA256" ]; then
    echo "The package of $crate $version differs from the verified package. Nothing uploaded." >&2
    return 1
  fi
  log=$tmp/publish-$crate.log
  rc=0
  # --no-verify: the package was built on a different runner.
  # shellcheck disable=SC2086
  CARGO_REGISTRY_TOKEN="${CARGO_REGISTRY_TOKEN:?missing crates.io token}" cargo publish --locked --no-verify $args 2>&1 | tee "$log" || rc=$?
  if [ "$rc" -ne 0 ]; then
    if grep -q -E 'already exists|already uploaded' "$log"; then
      echo "$crate $version is already on crates.io (the index read before was behind): passed over."
    else
      return "$rc"
    fi
  fi
  wait_until_listed "$crate"
  write_checksum "$VERIFIED_SHA256"
}

case "${1:-}" in
  verify|publish) [ $# -eq 2 ] || { echo "usage: publish-crates.sh verify|publish <crate>" >&2; exit 2; }; "$1" "$2" ;;
  *) echo "usage: publish-crates.sh verify|publish <crate>" >&2; exit 2 ;;
esac
