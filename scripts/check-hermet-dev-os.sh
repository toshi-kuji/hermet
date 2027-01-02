#!/bin/bash
# hermet dev on this machine's operating system, end to end (for macOS and Windows runners; 2026-11-29): the pinned
# workerd is downloaded and unpacked, a sample with D1, KV and public files is served, the local D1 and KV are reached
# through the admin door, and stopping hermet dev leaves no workerd and no open port. On Linux and macOS the signal lets
# hermet dev remove its admin.json; on Windows, kill ends the process outright and the file may stay. On every system,
# hermet dev then starts again for the same mode, with an admin.json of its own, and the storage is reached through it.
# Usage, in a sample's folder after hermet build:  bash ../../scripts/check-hermet-dev-os.sh <port> <page path>
# Prints one line per check (OK / NG) and exits 1 if any is NG. Each command that waits on hermet dev has a time limit
# (scripts/limit.sh): one that reaches it is stopped, reported with the end of hermet dev's log, and fails the run.
set -u
port=$1
page=$2
base="http://127.0.0.1:$port"
log="${RUNNER_TEMP:-/tmp}/hermet-dev-os.log"
ng=0
. "$(dirname "$0")/limit.sh"
LIMIT_LOG=$log
LIMIT_RECORD=$(mktemp)
check() { if [ "$2" = ok ]; then echo "OK  $1${3:+  ($3)}"; else echo "NG  $1${3:+  ($3)}"; ng=$((ng + 1)); fi; }
is() { [ "$1" = "$2" ] && echo ok || echo no; }
case "$(uname -s)" in MINGW* | MSYS* | CYGWIN*) windows=1 ;; *) windows= ;; esac
admin=.hermet/dev/default/admin.json
# The token in admin.json: each run of hermet dev has its own
token() { grep -o '"token" *: *"[^"]*"' "$admin" 2>/dev/null | sed 's/.*"\([^"]*\)"$/\1/'; }
certificate() { grep -o '"certificate" *: *"-----BEGIN CERTIFICATE-----[^"]*"' "$admin" 2>/dev/null; }
# The workerd processes on this machine (a Windows runner has no pgrep)
workerds() { if command -v tasklist >/dev/null 2>&1; then tasklist 2>/dev/null | grep -ci '^workerd' || true; else pgrep -f 'workerd serve' 2>/dev/null | wc -l | tr -d ' '; fi; }

# Counted against what was there before (a developer's machine may have other workerd processes)
before=$(workerds)
pid=
# However the script ends (a failed start ends it early): hermet dev and the processes it started are ended. On a
# runner, no workerd is left either
trap '[ -n "$pid" ] && limit_end "$pid"; if [ -n "${CI:-}" ]; then if command -v taskkill >/dev/null 2>&1; then taskkill //F //IM workerd.exe >/dev/null 2>&1; else pkill -f "workerd serve" 2>/dev/null; fi; fi; rm -f "$LIMIT_RECORD"' EXIT
trap 'exit 143' TERM INT HUP
# Starts hermet dev (its arguments after the port) and waits until it says Ready. The log is emptied first: the
# redirection below empties it only once the background process has started, and the wait must not find the Ready of the
# run before
start() {
  : >"$log"
  hermet dev --no-build --port "$port" "$@" >"$log" 2>&1 &
  pid=$!
  local began=$SECONDS
  for _ in $(seq 240); do grep -q '^Ready' "$log" && break; kill -0 "$pid" 2>/dev/null || break; sleep 1; done
  waited="$((SECONDS - began)) s, $(kill -0 "$pid" 2>/dev/null && echo "still running" || echo "it has ended")"
}
# The answer of the site for a path: the status (and the type with a second argument). The format is chosen outside
# ${2:+...}: the bash of macOS (3.2) keeps the backslash a } inside it needs
answer() {
  local format='%{http_code}'
  [ -n "${2:-}" ] && format='%{http_code} %{content_type}'
  limit 30 "curl $1" curl -s -o /dev/null -w "$format" "$base$1"
}
# Stops it as a script would: a signal to hermet dev (on Windows, kill ends the process outright). What must not be
# left on any system: the process, a workerd, the port. admin.json must be gone on Linux and macOS
stop() {
  kill -TERM "$pid" 2>/dev/null
  for _ in $(seq 20); do kill -0 "$pid" 2>/dev/null || break; sleep 0.5; done
  sleep 2
  check "hermet dev has ended$1" "$(kill -0 "$pid" 2>/dev/null && echo no || echo ok)"
  check "no workerd is left$1" "$(is "$(workerds)" "$before")" "$(workerds) now, $before before"
  check "the port no longer answers$1" "$(curl -s -m 3 -o /dev/null "$base$page" && echo no || echo ok)"
  # One that has not ended is ended now, with what it started, so that the next start does not meet it
  kill -0 "$pid" 2>/dev/null && limit_end "$pid"
  pid=
  if [ -z "$windows" ]; then
    check "admin.json is gone$1" "$([ -f "$admin" ] && echo no || echo ok)"
  else
    echo "--  admin.json after kill$1: $([ -f "$admin" ] && echo "still there (allowed on Windows: the process was ended outright)" || echo gone)"
  fi
}

start --fresh
check "hermet dev says Ready (workerd downloaded, checked, unpacked and started)" "$(grep -q '^Ready' "$log" && echo ok || echo no)" "$(grep -c 'SHA-256 checked' "$log") download(s), $waited"
if ! grep -q '^Ready' "$log"; then tail -n 40 "$log"; exit 1; fi

check "the page answers 200" "$(is "$(answer "$page")" 200)"
asset=$(limit 30 "curl $page" curl -s "$base$page" | grep -o '/assets/[^"]*\.js' | head -1)
check "a public file (the Client Island JS) answers 200 as JavaScript" "$(answer "$asset" type | grep -q '^200 text/javascript' && echo ok || echo no)" "$asset"
rows=$(limit 60 "hermet dev d1" hermet dev d1 DB "SELECT count(*) AS n FROM products")
check "hermet dev d1 reads the local database (the migrations were applied)" "$(echo "$rows" | grep -q '"n":6' && echo ok || echo no)" "$(echo "$rows" | cut -c1-80)"
limit 60 "hermet dev kv put" hermet dev kv SESSIONS put os-check "a value" --ttl 600 >/dev/null
check "hermet dev kv writes and reads the local KV" "$(is "$(limit 60 "hermet dev kv get" hermet dev kv SESSIONS get os-check)" "a value")"
check "admin.json is there while it runs" "$([ -f "$admin" ] && echo ok || echo no)"
first_token=$(token)
first_certificate=$(certificate)
check "the run has a certificate, and its startup key is gone" "$([ -n "$first_certificate" ] && [ ! -e "${admin%/*}/admin-key.pem" ] && echo ok || echo no)"
# Refused at once; one that is not would keep running, and the limit ends it with the workerd it started
second=$(limit 60 "a second hermet dev" hermet dev --no-build --port $((port + 1)) | tail -n 1)
check "a second hermet dev for the same mode is refused" "$(echo "$second" | grep -q 'already running' && echo ok || echo no)" "$(echo "$second" | cut -c1-70)"
check "one workerd is running for it" "$(is "$(($(workerds) - before))" 1)" "$(workerds) now, $before before"

stop ""
# Whatever is left, nothing answers for the mode now: the storage commands say so instead of reaching another run
gone=$(limit 60 "hermet dev kv get (none running)" hermet dev kv SESSIONS get os-check)
check "hermet dev kv says no hermet dev is running" "$(echo "$gone" | grep -q 'no hermet dev is running' && echo ok || echo no)" "$(echo "$gone" | tail -n 1 | cut -c1-70)"

# It starts again for the same mode (the storage kept: no --fresh), with an admin.json of its own
start
check "hermet dev starts again for the same mode" "$(grep -q '^Ready' "$log" && echo ok || echo no)" "$waited"
if ! grep -q '^Ready' "$log"; then tail -n 40 "$log"; exit 1; fi
check "the page answers 200 again" "$(is "$(answer "$page")" 200)"
second_token=$(token)
second_certificate=$(certificate)
check "the new run has its own certificate" "$([ -n "$second_certificate" ] && [ "$second_certificate" != "$first_certificate" ] && echo ok || echo no)"
check "admin.json is the new run's" "$([ -n "$second_token" ] && [ "$second_token" != "$first_token" ] && echo ok || echo no)"
check "hermet dev kv reaches the new run (the value from before is kept)" "$(is "$(limit 60 "hermet dev kv get (new run)" hermet dev kv SESSIONS get os-check)" "a value")"
second=$(limit 60 "a second hermet dev (new run)" hermet dev --no-build --port $((port + 1)) | tail -n 1)
check "a second hermet dev for the same mode is still refused" "$(echo "$second" | grep -q 'already running' && echo ok || echo no)" "$(echo "$second" | cut -c1-70)"
stop " (after the new run)"
# A command stopped at its limit is a failure, whatever its check said
while read -r stopped; do check "no command reached its time limit" no "$stopped"; done <"$LIMIT_RECORD"
echo "$ng NG"
[ "$ng" -eq 0 ] || { echo "--- the end of hermet dev's output:"; tail -n 30 "$log"; exit 1; }
