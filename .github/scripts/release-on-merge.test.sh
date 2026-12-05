#!/usr/bin/env bash
# Tests release-on-merge.sh against a stand-in for gh: when it starts the Release workflow, with which version, and
# when it starts nothing. Needs bash only. Run: bash .github/scripts/release-on-merge.test.sh
set -u
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin" "$work/repo/crates/hermet-cli"

# The stand-in: answers the three calls the script makes from HEAD_SHA, TAGS and TAGS_FAIL, and records a dispatch
cat > "$work/bin/gh" <<'GH'
#!/usr/bin/env bash
case "$*" in
  *"/branches/main"*) echo "$HEAD_SHA" ;;
  *"/git/matching-refs/tags/"*) [ -n "${TAGS_FAIL:-}" ] && exit 1; printf '%s' "${TAGS:-}" ;;
  *"/dispatches"*) echo "$*" >> "$CALLS" ;;
  *) echo "unexpected: gh $*" >&2; exit 2 ;;
esac
GH
chmod +x "$work/bin/gh"

failed=0
# check <name> <version in Cargo.toml> <head of main> <tags> <tags fail> <want exit> <want dispatch: text or empty>
check() {
  printf '[package]\nname = "hermet-cli"\nversion = "%s"\n\n[dependencies]\nx = { version = "9.9.9" }\n' "$2" > "$work/repo/crates/hermet-cli/Cargo.toml"
  : > "$work/calls"
  out=$(cd "$work/repo" && PATH="$work/bin:$PATH" CALLS="$work/calls" REPO=o/r SHA=aaa HEAD_SHA="$3" TAGS="$4" TAGS_FAIL="$5" GH_TOKEN=x bash "$here/release-on-merge.sh" 2>&1); rc=$?
  got=$(cat "$work/calls")
  if [ "$rc" = "$6" ] && { [ -z "$7" ] && [ -z "$got" ] || { [ -n "$7" ] && [[ "$got" == *"$7"* ]]; }; }; then
    echo "ok    $1"
  else
    echo "FAIL  $1: exit $rc, dispatch \"$got\", output: $out"; failed=1
  fi
}

check "a version without a tag starts the release on main"       1.2.3 aaa ""                                     "" 0 "release.yml/dispatches -f ref=main -f inputs[version]=v1.2.3"
check "a released version starts nothing"                         1.2.3 aaa $'refs/tags/v1.2.3\n'                  "" 0 ""
check "a tag that only starts with the version is another tag"    1.2.3 aaa $'refs/tags/v1.2.30\nrefs/tags/v1.2.3-x\n' "" 0 "inputs[version]=v1.2.3"
check "a commit that is no longer the head of main starts nothing" 1.2.3 bbb ""                                    "" 0 ""
check "a failed look-up of the tag starts nothing and is an error" 1.2.3 aaa ""                                    1  1 ""
check "a version that is not X.Y.Z starts nothing and is an error" 1.2   aaa ""                                    "" 1 ""

exit $failed
