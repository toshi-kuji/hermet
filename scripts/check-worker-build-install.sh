#!/bin/bash
# hermet installs the worker-build it is verified with when none is on PATH (2026-11-29): the first command that builds
# installs it under the cache folder, runs it from there, and the next build installs nothing.
# Usage, in a site folder (hermet on PATH): bash ../../scripts/check-worker-build-install.sh
# The worker-build on PATH, if there is one, is moved aside for the run and put back at the end.
# Each hermet command has a time limit (scripts/limit.sh): one that reaches it is stopped, reported, and fails the run.
set -u
ng=0
check() { if [ "$2" = ok ]; then echo "OK  $1${3:+  ($3)}"; else echo "NG  $1${3:+  ($3)}"; ng=$((ng + 1)); fi; }
. "$(dirname "$0")/limit.sh"
LIMIT_RECORD=$(mktemp)
found=$(command -v worker-build || true)
[ -n "$found" ] && mv "$found" "$found.aside"
trap '[ -n "$found" ] && mv "$found.aside" "$found"; rm -f "$LIMIT_RECORD"' EXIT
trap 'exit 143' TERM INT HUP
check "no worker-build is on PATH for this run" "$(command -v worker-build >/dev/null 2>&1 && echo no || echo ok)"
cache="${XDG_CACHE_HOME:-${LOCALAPPDATA:-$HOME/.cache}}"
find_own() {
  local cand
  for cand in "$cache"/hermet/worker-build/*/bin/worker-build*; do
    if [ -e "$cand" ]; then echo "$cand"; return 0; fi
  done
}
own=$(find_own)
check "hermet's own worker-build is not there yet" "$([ -z "$own" ] && echo ok || echo no)" "$own"

first=$(limit 300 "hermet check --deploy" hermet check --deploy)
check "hermet check --deploy installs nothing and says the build will" "$(echo "$first" | grep -q 'tool.worker_build_pending' && echo ok || echo no)" "$(echo "$first" | tail -1 | cut -c1-120)"

log=$(mktemp)
# Installing worker-build compiles it: minutes
limit 1500 "hermet build (installs worker-build)" hermet build >"$log"
status=$?
check "hermet build says it installs worker-build" "$(grep -q '^worker-build: installing' "$log" && echo ok || echo no)"
check "hermet build ends with the site built" "$([ $status -eq 0 ] && grep -q '^Built mode default' "$log" && echo ok || echo no)" "exit $status: $(grep -E '^(Failed|Problems|Built|error)' "$log" | tail -1 | cut -c1-200)"
own=$(find_own)
check "it is under the cache folder now" "$([ -n "$own" ] && echo ok || echo no)" "$own"

again=$(limit 600 "hermet build (again)" hermet build)
check "the next hermet build installs nothing and builds" "$(echo "$again" | grep -q '^Built mode default' && ! echo "$again" | grep -q 'worker-build: installing' && echo ok || echo no)" "$(echo "$again" | grep -E '^(Failed|Problems|Built)' | tail -1 | cut -c1-160)"
after=$(limit 300 "hermet check --deploy (after)" hermet check --deploy)
check "hermet check --deploy has no warning about worker-build now" "$(echo "$after" | grep -q 'worker_build' && echo no || echo ok)" "$(echo "$after" | grep 'worker_build' | head -1 | cut -c1-200)"
# A command stopped at its limit is a failure, whatever its check said
while read -r stopped; do check "no command reached its time limit" no "$stopped"; done <"$LIMIT_RECORD"
[ $ng -eq 0 ] || tail -n 30 "$log"
echo "$ng NG"
[ $ng -eq 0 ]
