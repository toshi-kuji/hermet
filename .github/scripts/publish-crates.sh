#!/usr/bin/env bash
# Publishes the four crates behind the hermet command on crates.io, in the order they need each other. Run by the
# Release workflow (job `crates`) at the released commit, from the root of the repository, with VERSION (vX.Y.Z) and
# CARGO_REGISTRY_TOKEN set. `publish-crates.test.sh` runs it against a local stand-in for the index and for cargo.
#
# For each crate:
#   - its version is already listed on crates.io: passed over (a run that stopped half way is finished by running again);
#   - it is listed and yanked: the script stops. A yanked version cannot be published again and does not install;
#   - it is not listed: `cargo publish`. If cargo says the version already exists (the index read here was behind),
#     that is taken for published.
# Then, in every case, the script waits until the index lists the exact version, not yanked, and stops after a
# bounded time if it does not. `cargo publish` itself can come back successful while it is still waiting for the
# index, so its exit status alone does not say that the next crate, or `cargo install`, will find the version.
set -euo pipefail

version=${VERSION#v}
index=${CRATES_INDEX:-https://index.crates.io}
tries=${INDEX_WAIT_TRIES:-60}      # times the index is read while waiting for a version
pause=${INDEX_WAIT_SECONDS:-10}    # seconds between two reads

# What is read from the index and what cargo prints are kept in one folder, removed when the script ends, however
# it ends. The folder is made here and not where a file is needed: `state` runs inside $(…), a shell of its own,
# and a file made there could not be remembered for removal here
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# The address of a crate's file in the index (names of four characters or more: ab/cd/abcdef)
index_url() {
  [ "${#1}" -ge 4 ] || { echo "The index address of a name shorter than four characters ($1) is not written here." >&2; return 1; }
  echo "$index/${1:0:2}/${1:2:2}/$1"
}

# Prints `listed`, `yanked` or `absent` for this version of a crate. A crate the index does not know (404) is
# `absent`. Anything else that is not an answer (the index cannot be reached, another status) is a failure, not `absent`.
state() {
  local url body code line
  url=$(index_url "$1") || return 1
  body=$tmp/index-$1
  if ! code=$(curl -s --retry 3 -o "$body" -w '%{http_code}' "$url"); then
    echo "Could not reach the crates.io index for $1." >&2; return 1
  fi
  case "$code" in
    200)
      line=$(grep -F "\"vers\":\"$version\"" "$body" || true)
      if [ -z "$line" ]; then echo absent
      elif grep -q -F '"yanked":false' <<< "$line"; then echo listed
      else echo yanked
      fi ;;
    404) echo absent ;;
    *) echo "The crates.io index answered $code for $1." >&2; return 1 ;;
  esac
}

wait_until_listed() {
  local i s
  for ((i = 1; i <= tries; i++)); do
    s=$(state "$1")
    case "$s" in
      listed) echo "$1 $version is listed on crates.io."; return 0 ;;
      yanked) echo "$1 $version is on crates.io and yanked: it cannot be installed. Release a new version." >&2; return 1 ;;
    esac
    [ "$i" -lt "$tries" ] && sleep "$pause"
  done
  echo "$1 $version was uploaded, and the crates.io index did not list it after $tries reads. Run this job again later: it passes over what is listed." >&2
  return 1
}

# publish <crate> <arguments of cargo publish that name it>
publish() {
  local crate=$1 s log rc
  shift
  s=$(state "$crate")
  case "$s" in
    listed) echo "$crate $version is already on crates.io: passed over."; return 0 ;;
    yanked) echo "$crate $version is on crates.io and yanked: it cannot be published again or installed. Release a new version." >&2; return 1 ;;
  esac
  log=$tmp/publish-$crate.log
  rc=0
  cargo publish --locked "$@" 2>&1 | tee "$log" || rc=$?
  if [ "$rc" -ne 0 ]; then
    if grep -q -E 'already exists|already uploaded' "$log"; then
      echo "$crate $version is already on crates.io (the index read before was behind): passed over."
    else
      return "$rc"
    fi
  fi
  wait_until_listed "$crate"
}

publish hermet-syntax -p hermet-syntax
publish hermet-config -p hermet-config
publish hermet-build -p hermet-build
# hermet-cli is a package of its own, with its own lock file
publish hermet-cli --manifest-path crates/hermet-cli/Cargo.toml
