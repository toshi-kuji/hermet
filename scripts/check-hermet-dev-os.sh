#!/bin/bash
# hermet dev on this machine's operating system, end to end (for macOS and Windows runners; 2026-11-29): the pinned
# workerd is downloaded and unpacked, a sample with D1, KV and public files is served, the local D1 and KV are reached
# through the admin door, and stopping hermet dev leaves no workerd and no open port. On Linux and macOS the signal lets
# hermet dev remove its admin.json; on Windows, kill ends the process outright and the file may stay. On every system,
# hermet dev then starts again for the same mode, with an admin.json of its own, and the storage is reached through it.
# Usage, in a sample's folder after hermet build:  bash ../../scripts/check-hermet-dev-os.sh <port> <page path>
# Prints one line per check (OK / NG) and exits 1 if any is NG.
set -u
port=$1
page=$2
base="http://127.0.0.1:$port"
log="${RUNNER_TEMP:-/tmp}/hermet-dev-os.log"
ng=0
check() { if [ "$2" = ok ]; then echo "OK  $1${3:+  ($3)}"; else echo "NG  $1${3:+  ($3)}"; ng=$((ng + 1)); fi; }
is() { [ "$1" = "$2" ] && echo ok || echo no; }
case "$(uname -s)" in MINGW* | MSYS* | CYGWIN*) windows=1 ;; *) windows= ;; esac
admin=.hermet/dev/default/admin.json
# The token in admin.json: each run of hermet dev has its own
token() { grep -o '"token" *: *"[^"]*"' "$admin" 2>/dev/null | sed 's/.*"\([^"]*\)"$/\1/'; }
# The workerd processes on this machine (a Windows runner has no pgrep)
workerds() { if command -v tasklist >/dev/null 2>&1; then tasklist 2>/dev/null | grep -ci '^workerd' || true; else pgrep -f 'workerd serve' 2>/dev/null | wc -l | tr -d ' '; fi; }

# Counted against what was there before (a developer's machine may have other workerd processes)
before=$(workerds)
# Starts hermet dev (its arguments after the port) and waits until it says Ready. The log is emptied first: the
# redirection below empties it only once the background process has started, and the wait must not find the Ready of the
# run before
start() {
  : >"$log"
  hermet dev --no-build --port "$port" "$@" >"$log" 2>&1 &
  pid=$!
  for i in $(seq 240); do grep -q '^Ready' "$log" && break; kill -0 "$pid" 2>/dev/null || break; sleep 1; done
}
# Stops it as a script would: a signal to hermet dev (on Windows, kill ends the process outright). What must not be
# left on any system: the process, a workerd, the port. admin.json must be gone on Linux and macOS
stop() {
  kill -TERM "$pid" 2>/dev/null
  for i in $(seq 20); do kill -0 "$pid" 2>/dev/null || break; sleep 0.5; done
  sleep 2
  check "hermet dev has ended$1" "$(kill -0 "$pid" 2>/dev/null && echo no || echo ok)"
  check "no workerd is left$1" "$(is "$(workerds)" "$before")" "$(workerds) now, $before before"
  check "the port no longer answers$1" "$(curl -s -m 3 -o /dev/null "$base$page" && echo no || echo ok)"
  if [ -z "$windows" ]; then
    check "admin.json is gone$1" "$([ -f "$admin" ] && echo no || echo ok)"
  else
    echo "--  admin.json after kill$1: $([ -f "$admin" ] && echo "still there (allowed on Windows: the process was ended outright)" || echo gone)"
  fi
}

start --fresh
check "hermet dev says Ready (workerd downloaded, checked, unpacked and started)" "$(grep -q '^Ready' "$log" && echo ok || echo no)" "$(grep -c 'SHA-256 checked' "$log") download(s)"
if ! grep -q '^Ready' "$log"; then tail -n 40 "$log"; exit 1; fi

check "the page answers 200" "$(is "$(curl -s -o /dev/null -w '%{http_code}' "$base$page")" 200)"
asset=$(curl -s "$base$page" | grep -o '/assets/[^"]*\.js' | head -1)
check "a public file (the Client Island JS) answers 200 as JavaScript" "$(curl -s -o /dev/null -w '%{http_code} %{content_type}' "$base$asset" | grep -q '^200 text/javascript' && echo ok || echo no)" "$asset"
rows=$(hermet dev d1 DB "SELECT count(*) AS n FROM products" 2>&1)
check "hermet dev d1 reads the local database (the migrations were applied)" "$(echo "$rows" | grep -q '"n":6' && echo ok || echo no)" "$(echo "$rows" | cut -c1-80)"
hermet dev kv SESSIONS put os-check "a value" --ttl 600 >/dev/null 2>&1
check "hermet dev kv writes and reads the local KV" "$(is "$(hermet dev kv SESSIONS get os-check 2>&1)" "a value")"
check "admin.json is there while it runs" "$([ -f "$admin" ] && echo ok || echo no)"
first_token=$(token)
second=$(hermet dev --no-build --port $((port + 1)) 2>&1 | tail -n 1)
check "a second hermet dev for the same mode is refused" "$(echo "$second" | grep -q 'already running' && echo ok || echo no)" "$(echo "$second" | cut -c1-70)"
check "one workerd is running for it" "$(is "$(($(workerds) - before))" 1)" "$(workerds) now, $before before"

stop ""
# Whatever is left, nothing answers for the mode now: the storage commands say so instead of reaching another run
gone=$(hermet dev kv SESSIONS get os-check 2>&1)
check "hermet dev kv says no hermet dev is running" "$(echo "$gone" | grep -q 'no hermet dev is running' && echo ok || echo no)" "$(echo "$gone" | tail -n 1 | cut -c1-70)"

# It starts again for the same mode (the storage kept: no --fresh), with an admin.json of its own
start
check "hermet dev starts again for the same mode" "$(grep -q '^Ready' "$log" && echo ok || echo no)"
if ! grep -q '^Ready' "$log"; then tail -n 40 "$log"; exit 1; fi
check "the page answers 200 again" "$(is "$(curl -s -o /dev/null -w '%{http_code}' "$base$page")" 200)"
second_token=$(token)
check "admin.json is the new run's" "$([ -n "$second_token" ] && [ "$second_token" != "$first_token" ] && echo ok || echo no)"
check "hermet dev kv reaches the new run (the value from before is kept)" "$(is "$(hermet dev kv SESSIONS get os-check 2>&1)" "a value")"
second=$(hermet dev --no-build --port $((port + 1)) 2>&1 | tail -n 1)
check "a second hermet dev for the same mode is still refused" "$(echo "$second" | grep -q 'already running' && echo ok || echo no)" "$(echo "$second" | cut -c1-70)"
stop " (after the new run)"
# On a runner, whatever is left must not outlive this script
if [ -n "${CI:-}" ]; then if command -v taskkill >/dev/null 2>&1; then taskkill //F //IM workerd.exe >/dev/null 2>&1; else pkill -f 'workerd serve' 2>/dev/null; fi; fi
echo "$ng NG"
[ "$ng" -eq 0 ] || { echo "--- the end of hermet dev's output:"; tail -n 30 "$log"; exit 1; }
