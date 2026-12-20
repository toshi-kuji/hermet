#!/usr/bin/env bash
# Tests publish-crates.sh without crates.io: the index is a folder served by a local web server, and `cargo` is a
# stand-in that records how it was called and behaves as the case says. Nothing is published. Needs bash, curl, python3.
# The steps are run as the job `crates` of the Release workflow runs them: for each crate in order, `verify` without
# the token, then `publish` with it, stopping at the first that fails. The last check reads that order from the workflow.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
mkdir -p "$work/index" "$work/bin"
# The stand-in index: the system picks a free port (port 0) and the server says which, so a port in use on the machine
# cannot make the cases fail. If it does not start, the test stops here and says so
python3 -c 'import http.server, os, sys
os.chdir(sys.argv[1])
server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), http.server.SimpleHTTPRequestHandler)
with open(sys.argv[2] + ".tmp", "w") as f: f.write(str(server.server_address[1]))
os.replace(sys.argv[2] + ".tmp", sys.argv[2])
server.serve_forever()' "$work/index" "$work/port" >/dev/null 2>&1 &
server=$!
trap 'kill $server 2>/dev/null; rm -rf "$work"' EXIT
for _ in $(seq 100); do [ -s "$work/port" ] && break; sleep 0.1; done
port=$(cat "$work/port" 2>/dev/null || true)
ready=0
if [ -n "$port" ]; then
  for _ in $(seq 50); do curl -s -o /dev/null "http://127.0.0.1:$port/" && { ready=1; break; }; sleep 0.1; done
fi
[ "$ready" = 1 ] || { echo "The stand-in index did not start (the python3 server above, on 127.0.0.1 and a port the system picks): no case was run." >&2; exit 1; }
# A stand-in for curl, for the cases where a read of the index fails: it fails the reads numbered from CURL_FAIL_FROM to
# CURL_FAIL_TO (counted over one run of the steps) as an index that cannot be reached, and is the real curl otherwise
real_curl=$(command -v curl)
cat > "$work/bin/curl" <<'STUB'
#!/usr/bin/env bash
n=$(( $(cat "$CURL_COUNT" 2>/dev/null || echo 0) + 1 )); echo "$n" > "$CURL_COUNT"
echo "$*" >> "$CURL_ARGS"
if [ -n "${CURL_FAIL_FROM:-}" ] && [ "$n" -ge "$CURL_FAIL_FROM" ] && [ "$n" -le "${CURL_FAIL_TO:-$CURL_FAIL_FROM}" ]; then exit 7; fi
exec "$REAL_CURL" "$@"
STUB
chmod +x "$work/bin/curl"

# The stand-in for cargo. `cargo package` (the build of verify) succeeds, except in the mode unbuildable, and fails
# if it is given the token. `cargo publish` follows CARGO_MODE: ok and unbuildable (lists the version at once), late
# (lists it after 2 seconds, as an index that is behind), never (uploads and never lists), exists (fails with cargo's
# "already exists" and lists it), refused (fails with another error)
cat > "$work/bin/cargo" <<'STUB'
#!/usr/bin/env bash
echo "cargo $*" >> "$CALLS"
if [ "$1" = package ]; then
  [ -z "${CARGO_REGISTRY_TOKEN:-}" ] || { echo "error: the build ran with the token" >&2; exit 99; }
  [ "$CARGO_MODE" != unbuildable ] || { echo "error: could not compile" >&2; exit 101; }
  exit 0
fi
[ -n "${CARGO_REGISTRY_TOKEN:-}" ] || { echo "error: no token" >&2; exit 98; }
name=""
while [ $# -gt 0 ]; do
  case "$1" in
    -p) name=$2; shift ;;
    --manifest-path) name=$(basename "$(dirname "$2")"); shift ;;
  esac
  shift
done
file="$INDEX_DIR/${name:0:2}/${name:2:2}/$name"
list() { mkdir -p "$(dirname "$file")"; echo "{\"name\":\"$name\",\"vers\":\"$V\",\"yanked\":false}" >> "$file"; }
case "$CARGO_MODE" in
  ok|unbuildable) list ;;
  late) (sleep 2; list) >/dev/null 2>&1 & ;;
  never) ;;
  exists) list; echo "error: crate $name@$V already exists on crates.io index" >&2; exit 101 ;;
  refused) echo "error: failed to publish to registry: status 403 Forbidden" >&2; exit 101 ;;
esac
STUB
chmod +x "$work/bin/cargo"

failed=0
# The steps of the job, in its order
steps() {
  local c
  for c in $all; do
    env -u CARGO_REGISTRY_TOKEN bash "$here/publish-crates.sh" verify "$c" || return $?
    CARGO_REGISTRY_TOKEN=stand-in bash "$here/publish-crates.sh" publish "$c" || return $?
  done
}
# run <name> <cargo mode> <expected exit> <expected number of cargo calls> [text the output must have]
run() {
  local name=$1 mode=$2 want_exit=$3 want_calls=$4 want_text=${5:-}
  : > "$work/calls"; : > "$work/curl-args"; rm -f "$work/curl-count"
  # The script's temporary files go under a folder of this test, which must be empty again when the steps have ended
  mkdir -p "$work/tmp"
  local out rc calls left
  out=$(export TMPDIR="$work/tmp" PATH="$work/bin:$PATH" CALLS="$work/calls" INDEX_DIR="$work/index" V=9.9.9 CARGO_MODE=$mode REAL_CURL="$real_curl" CURL_COUNT="$work/curl-count" CURL_ARGS="$work/curl-args" \
        VERSION=v9.9.9 CRATES_INDEX="${INDEX_URL:-http://127.0.0.1:$port}" INDEX_WAIT_TRIES="${WAIT_TRIES:-4}" INDEX_WAIT_SECONDS=1
        steps 2>&1)
  rc=$?
  calls=$(wc -l < "$work/calls" | tr -d ' ')
  left=$(ls -A "$work/tmp")
  if [ -n "$left" ]; then
    # One line for the case: not "ok" below as well when the rest is as expected
    echo "FAIL  $name: temporary files are left: $left"; rm -rf "$work/tmp"; failed=1
    return
  fi
  if [ "$rc" = "$want_exit" ] && [ "$calls" = "$want_calls" ] && { [ -z "$want_text" ] || grep -q -F "$want_text" <<< "$out"; }; then
    echo "ok    $name"
  else
    echo "FAIL  $name: exit $rc (want $want_exit), cargo calls $calls (want $want_calls)${want_text:+, text \"$want_text\"}"; echo "$out" | sed 's/^/        /'
    failed=1
  fi
}
reset() { rm -rf "$work/index"/*; }
line() { mkdir -p "$work/index/he/rm"; echo "{\"name\":\"$1\",\"vers\":\"$2\",\"yanked\":$3}" >> "$work/index/he/rm/$1"; }
all="hermet-syntax hermet-config hermet-build hermet-cli"

reset; for c in $all; do line "$c" 9.9.9 false; done
run "all four listed: nothing is built or published" ok 0 0 "hermet-cli 9.9.9 is already on crates.io: passed over."

reset
run "none known to the index (404): four are built and published, in order" ok 0 8 "hermet-cli 9.9.9 is listed"
order=$(sed 's/^cargo \([a-z]*\) .*\(hermet-[a-z]*\).*/\1:\2/' "$work/calls" | tr '\n' ' ')
want="package:hermet-syntax publish:hermet-syntax package:hermet-config publish:hermet-config package:hermet-build publish:hermet-build package:hermet-cli publish:hermet-cli "
[ "$order" = "$want" ] && echo "ok    each crate is built, then published, in the order of the four" || { echo "FAIL  order: $order"; failed=1; }
if [ "$(grep -c -F -- 'cargo publish --locked --no-verify ' "$work/calls")" -eq 4 ] && [ "$(grep -c -F -- 'cargo package --locked ' "$work/calls")" -eq 4 ]; then
  echo "ok    every upload passes --no-verify, and every build is cargo package --locked"
else
  echo "FAIL  expected 4 x cargo package --locked and 4 x cargo publish --locked --no-verify:"; sed 's/^/        /' "$work/calls"; failed=1
fi

reset; for c in $all; do line "$c" 0.0.1 false; done
run "another version listed only: four are published" ok 0 8

reset; line hermet-syntax 9.9.9 false; line hermet-config 9.9.9 false
run "stopped half way before: the two left are built and published" ok 0 4 "hermet-config 9.9.9 is already on crates.io: passed over."

# The three it needs are on crates.io from another commit, and it does not build against them: it is not uploaded
reset; line hermet-syntax 9.9.9 false; line hermet-config 9.9.9 false; line hermet-build 9.9.9 false
run "a crate that does not build against the published ones: stops, it is not uploaded" unbuildable 101 1
grep -q -F 'cargo publish' "$work/calls" && { echo "FAIL  an upload was made after a failed build:"; sed 's/^/        /' "$work/calls"; failed=1; } || echo "ok    no upload after the failed build"

reset
run "the index lists a version late: the script waits for it" late 0 8 "hermet-cli 9.9.9 is listed"

reset
run "uploaded and never listed: stops after the bounded wait, the next crate is not published" never 1 2 "did not list it after 4 reads"

reset
run "cargo says the version already exists: taken for published" exists 0 8 "the index read before was behind"

# One read of the index fails while a version is waited for (the third read of the run: the first after the first
# upload). It is not the end of the wait: the next read lists the version, and all four are published
reset
CURL_FAIL_FROM=3 run "a read of the index fails during the wait: the wait goes on" ok 0 8 "hermet-cli 9.9.9 is listed"
# Every read of the wait fails: stops after the bounded wait, and says the index could not be read
reset
CURL_FAIL_FROM=3 CURL_FAIL_TO=99 run "the index cannot be read during the whole wait: stops, the next crate is not published" ok 1 2 "did not show it listed in 4 reads, 4 of which failed"
# The index is read but does not list the version, and one of the reads fails (the fourth of the run, the second of the
# wait): the closing message counts the failed reads, whichever read came last
reset
CURL_FAIL_FROM=4 run "one read of the wait fails and the version is never listed: the message says how many reads failed" never 1 2 "did not show it listed in 4 reads, 1 of which failed"
# A wait of no reads at all (INDEX_WAIT_TRIES=0) ends with the script's own message
reset
WAIT_TRIES=0 run "a wait of no reads: the script's own message" ok 1 2 "did not list it after 0 reads"
# Every read of the index is bounded in time
reset
run "four published (for the reads of the index, looked at below)" ok 0 8
if [ -s "$work/curl-args" ] && ! grep -v -e '--connect-timeout 10 --max-time 20 ' "$work/curl-args" | grep -q .; then
  echo "ok    every read of the index has a connect timeout and a time limit"
else
  echo "FAIL  a read of the index without --connect-timeout and --max-time:"; sed 's/^/        /' "$work/curl-args"; failed=1
fi

reset
run "cargo is refused: stops, the next crate is not published" refused 101 2

reset; line hermet-syntax 9.9.9 true
run "a yanked version: stops, nothing is built or published" ok 1 0 "yanked"

reset; line hermet-syntax 9.9.10 false
run "9.9.10 is not taken for 9.9.9" ok 0 8

INDEX_URL="http://127.0.0.1:1" run "the index cannot be reached: stops, nothing is published" ok 1 0 "Could not reach the crates.io index"

# verify does not build while the token is in the environment, whatever the workflow gives it
reset; : > "$work/calls"
out=$(PATH="$work/bin:$PATH" REAL_CURL="$real_curl" CURL_COUNT="$work/curl-count" CURL_ARGS="$work/curl-args" CALLS="$work/calls" INDEX_DIR="$work/index" V=9.9.9 CARGO_MODE=ok VERSION=v9.9.9 CRATES_INDEX="http://127.0.0.1:$port" \
      CARGO_REGISTRY_TOKEN=stand-in bash "$here/publish-crates.sh" verify hermet-syntax 2>&1); rc=$?
if [ "$rc" = 1 ] && [ ! -s "$work/calls" ] && grep -q -F "does not run with CARGO_REGISTRY_TOKEN set" <<< "$out"; then
  echo "ok    verify refuses to build with the token set"
else
  echo "FAIL  verify with the token set: exit $rc"; echo "$out" | sed 's/^/        /'; failed=1
fi
out=$(VERSION=v9.9.9 bash "$here/publish-crates.sh" publish hermet 2>&1); rc=$?
[ "$rc" != 0 ] && grep -q -F "Not one of the four crates: hermet" <<< "$out" && echo "ok    a crate that is not one of the four is refused" || { echo "FAIL  another crate: exit $rc: $out"; failed=1; }

# The workflow runs these steps in this order, and gives the token to the publish steps only
workflow="$here/../workflows/release.yml"
got=$(sed -n 's/^ *run: bash \.github\/scripts\/publish-crates\.sh \(.*\)$/\1/p' "$workflow" | tr '\n' ';')
want="verify hermet-syntax;publish hermet-syntax;verify hermet-config;publish hermet-config;verify hermet-build;publish hermet-build;verify hermet-cli;publish hermet-cli;"
[ "$got" = "$want" ] && echo "ok    the Release workflow runs the eight steps in this order" || { echo "FAIL  steps in release.yml: $got"; failed=1; }
# In the job `crates`, each line that gives the token is followed by a publish step, and there are four
tokens=$(awk '/^  crates:/{on=1} /^  smoke:/{on=0} on && /CARGO_REGISTRY_TOKEN: \$\{\{ secrets/{getline next_line; print next_line}' "$workflow")
if [ "$(grep -c -F 'publish-crates.sh publish ' <<< "$tokens")" = 4 ] && [ "$(wc -l <<< "$tokens" | tr -d ' ')" = 4 ]; then
  echo "ok    the token is given to the four publish steps and to nothing else in the job"
else
  echo "FAIL  where the job crates gives the token:"; echo "$tokens" | sed 's/^/        /'; failed=1
fi

# Re-running a failed smoke check must leave publication alone and unblock the website only on success.
smoke=$(sed -n '/^  smoke:$/,/^  website:$/p' "$workflow")
if grep -qFx '    needs: [release, crates]' <<< "$smoke" &&
   grep -qFx '    permissions: {}' <<< "$smoke" &&
   ! grep -Eq 'secrets\.|actions/checkout|actions/cache|--hermet-path|publish-crates\.sh' <<< "$smoke" &&
   grep -qFx '    needs: smoke' < <(sed -n '/^  website:$/,$p' "$workflow"); then
  echo "ok    the published CLI is checked on a fresh runner before the website"
else
  echo "FAIL  check the smoke job isolation and the order crates -> smoke -> website"; failed=1
fi

exit $failed
