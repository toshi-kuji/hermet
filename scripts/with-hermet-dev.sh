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
"${HERMET:-hermet}" dev --no-build --fresh --mode "$mode" --port "$port" >"$log" 2>&1 &
pid=$!
# workerd stops with hermet dev (on Linux it is told to when its parent ends).
# Give hermet dev up to 10 seconds after SIGTERM (it waits up to 5 seconds before SIGKILLing workerd), then SIGKILL.
stop() {
  if kill -TERM "$pid" 2>/dev/null; then
    waited=0
    while kill -0 "$pid" 2>/dev/null; do
      if [ "$waited" -ge 10 ]; then
        kill -KILL "$pid" 2>/dev/null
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
