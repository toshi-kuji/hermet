#!/bin/bash
# hermet dev on this machine's operating system, end to end (for macOS and Windows runners; 2026-11-29): the pinned
# workerd is downloaded and unpacked, a sample with D1, KV and public files is served, the local D1 and KV are reached
# through the admin door, and stopping hermet dev leaves no workerd, no open port and no admin.json.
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
# The workerd processes on this machine (a Windows runner has no pgrep)
workerds() { if command -v tasklist >/dev/null 2>&1; then tasklist 2>/dev/null | grep -ci '^workerd' || true; else pgrep -f 'workerd serve' 2>/dev/null | wc -l | tr -d ' '; fi; }

# Counted against what was there before (a developer's machine may have other workerd processes)
before=$(workerds)
hermet dev --no-build --fresh --port "$port" >"$log" 2>&1 &
pid=$!
for i in $(seq 240); do grep -q '^Ready' "$log" && break; kill -0 "$pid" 2>/dev/null || break; sleep 1; done
check "hermet dev says Ready (workerd downloaded, checked, unpacked and started)" "$(grep -q '^Ready' "$log" && echo ok || echo no)" "$(grep -c 'SHA-256 checked' "$log") download(s)"
if ! grep -q '^Ready' "$log"; then tail -n 40 "$log"; exit 1; fi

check "the page answers 200" "$(is "$(curl -s -o /dev/null -w '%{http_code}' "$base$page")" 200)"
asset=$(curl -s "$base$page" | grep -o '/assets/[^"]*\.js' | head -1)
check "a public file (the Client Island JS) answers 200 as JavaScript" "$(curl -s -o /dev/null -w '%{http_code} %{content_type}' "$base$asset" | grep -q '^200 text/javascript' && echo ok || echo no)" "$asset"
rows=$(hermet dev d1 DB "SELECT count(*) AS n FROM products" 2>&1)
check "hermet dev d1 reads the local database (the migrations were applied)" "$(echo "$rows" | grep -q '"n":6' && echo ok || echo no)" "$(echo "$rows" | cut -c1-80)"
hermet dev kv SESSIONS put os-check "a value" --ttl 600 >/dev/null 2>&1
check "hermet dev kv writes and reads the local KV" "$(is "$(hermet dev kv SESSIONS get os-check 2>&1)" "a value")"
check "admin.json is there while it runs" "$([ -f .hermet/dev/default/admin.json ] && echo ok || echo no)"
second=$(hermet dev --no-build --port $((port + 1)) 2>&1 | tail -n 1)
check "a second hermet dev for the same mode is refused" "$(echo "$second" | grep -q 'already running' && echo ok || echo no)" "$(echo "$second" | cut -c1-70)"
check "one workerd is running for it" "$(is "$(($(workerds) - before))" 1)" "$(workerds) now, $before before"

# Stop it as a script would: a signal to hermet dev (on Windows, kill ends the process outright)
kill -TERM "$pid" 2>/dev/null
for i in $(seq 20); do kill -0 "$pid" 2>/dev/null || break; sleep 0.5; done
sleep 2
check "hermet dev has ended" "$(kill -0 "$pid" 2>/dev/null && echo no || echo ok)"
check "no workerd is left" "$(is "$(workerds)" "$before")" "$(workerds) now, $before before"
check "the port no longer answers" "$(curl -s -m 3 -o /dev/null "$base$page" && echo no || echo ok)"
check "admin.json is gone" "$([ -f .hermet/dev/default/admin.json ] && echo no || echo ok)"
# On a runner, whatever is left must not outlive this script
if [ -n "${CI:-}" ]; then if command -v taskkill >/dev/null 2>&1; then taskkill //F //IM workerd.exe >/dev/null 2>&1; else pkill -f 'workerd serve' 2>/dev/null; fi; fi
echo "$ng NG"
[ "$ng" -eq 0 ] || { echo "--- the end of hermet dev's output:"; tail -n 30 "$log"; exit 1; }
