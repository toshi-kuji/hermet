#!/bin/sh
# Runs a command against a sample served by hermet dev (workerd alone: no Node.js, no Wrangler), then stops it (2026-11-29).
# Usage, in the sample's folder after hermet build for the mode:
#   sh ../../scripts/with-hermet-dev.sh <port> <path that answers 200 once it is up> <mode> <command> [args…]
# hermet dev is started with --no-build (the build in place, checked against its record) and --fresh (empty local
# storage, then the files of db/migrations/<BINDING>). The command's exit status is this script's. If the site does not
# answer within 3 minutes, or hermet dev exits, the script fails and prints the end of its log.
# HERMET names the hermet executable (default: hermet on PATH).
set -u
port=$1
probe=$2
mode=$3
shift 3
log="${RUNNER_TEMP:-/tmp}/hermet-dev-$port.log"
# Isolate hermet dev (and its workerd child) in its own process group so the final SIGKILL fallback terminates both
# without affecting this wrapper or the test command.
isolated=1
if command -v setsid >/dev/null 2>&1; then
  setsid "${HERMET:-hermet}" dev --no-build --fresh --mode "$mode" --port "$port" >"$log" 2>&1 &
elif command -v perl >/dev/null 2>&1; then
  perl -e 'setpgrp(0, 0); exec @ARGV or die $!' -- "${HERMET:-hermet}" dev --no-build --fresh --mode "$mode" --port "$port" >"$log" 2>&1 &
elif command -v python3 >/dev/null 2>&1; then
  python3 -c 'import os, sys; os.setpgrp(); os.execvp(sys.argv[1], sys.argv[1:])' "${HERMET:-hermet}" dev --no-build --fresh --mode "$mode" --port "$port" >"$log" 2>&1 &
else
  isolated=0
  "${HERMET:-hermet}" dev --no-build --fresh --mode "$mode" --port "$port" >"$log" 2>&1 &
fi
pid=$!
# workerd stops with hermet dev (on Linux it is told to when its parent ends).
# Give hermet dev up to 10 seconds after SIGTERM (it waits up to 5 seconds before SIGKILLing workerd), then SIGKILL
# the server's process group if isolated (or its PID otherwise).
stop() {
  if kill -TERM "$pid" 2>/dev/null; then
    waited=0
    while kill -0 "$pid" 2>/dev/null; do
      if [ "$waited" -ge 10 ]; then
        if [ "$isolated" -eq 1 ]; then
          kill -KILL -"$pid" 2>/dev/null
        else
          kill -KILL "$pid" 2>/dev/null
        fi
        break
      fi
      sleep 1
      waited=$((waited + 1))
    done
  fi
  wait "$pid" 2>/dev/null
}
tries=0
# Ready first: hermet dev answers 503 until its migrations are applied, and the probe is not sent before it says so
until grep -q '^Ready' "$log" && [ "$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$port$probe")" = "200" ]; do
  tries=$((tries + 1))
  if [ "$tries" -gt 180 ] || ! kill -0 "$pid" 2>/dev/null; then
    echo "hermet dev did not answer 200 on $probe (port $port). End of its log:"
    tail -n 60 "$log"
    stop
    exit 1
  fi
  sleep 1
done
"$@"
status=$?
stop
if [ "$status" -ne 0 ]; then
  echo "exit status $status. End of the hermet dev log:"
  tail -n 40 "$log"
fi
exit "$status"
