#!/bin/bash
# hermet dev's D1 stand-in (src/dev/d1.js) against what Wrangler 4.177.0's local D1 gave for the same calls
# (worker.js: exec, all, run, first, raw, batch; the value types; the errors; what a failed batch leaves), and then the
# SQL files of hermet dev d1 --file and of the migrations, which Wrangler has no answer for (files.mjs, by Node.js).
#   bash run.sh            runs worker.js by workerd alone on d1.js and compares with expected.txt, then files.mjs; exit 1 on
#                          a difference or a failed test
#   bash run.sh record     writes expected.txt from wrangler dev (WRANGLER names its executable); only for a new Wrangler
# workerd is the one hermet dev downloaded (the newest under the cache folder), or HERMET_WORKERD_BIN.
set -u
cd "$(dirname "$0")" || exit 1
work=$(mktemp -d)
# On Windows (Git Bash) the programs started below are not MSYS programs: give them a path they can open
command -v cygpath >/dev/null 2>&1 && work=$(cygpath -m "$work")
pid=
trap '[ -n "$pid" ] && { kill $pid 2>/dev/null; wait $pid 2>/dev/null; }; rm -rf "$work"' EXIT
if [ "${1:-}" = record ]; then
  cp worker.js wrangler.json "$work/"
  (cd "$work" && exec "${WRANGLER:-wrangler}" dev --config wrangler.json --port 8793 --ip 127.0.0.1 >"$work/log" 2>&1) &
  pid=$!
  for _ in $(seq 60); do curl -s -m 60 -o "$work/out" -f "http://127.0.0.1:8793/run" && break; sleep 1; done
  [ -s "$work/out" ] || { echo "wrangler dev gave nothing"; tail -5 "$work/log"; exit 1; }
  cp "$work/out" expected.txt
  echo "recorded $(wc -l < expected.txt) answers"
  exit 0
fi
bin=${HERMET_WORKERD_BIN:-}
if [ -z "$bin" ]; then
  for cand in "${XDG_CACHE_HOME:-$HOME/.cache}"/hermet/workerd/*/workerd*; do
    [ -x "$cand" ] && { [ -z "$bin" ] || [ "$cand" -nt "$bin" ]; } && bin=$cand
  done
fi
[ -x "$bin" ] || { echo "no workerd: run hermet dev once, or set HERMET_WORKERD_BIN"; exit 1; }
mkdir "$work/state" && cp worker.js config.capnp "$work/" && cp ../../src/dev/d1.js "$work/d1.js" || exit 1
(cd "$work" && exec "$bin" serve config.capnp >"$work/log" 2>&1) &
pid=$!
for _ in $(seq 30); do curl -s -m 60 -o "$work/got.txt" -f "http://127.0.0.1:8792/run" && break; sleep 0.5; done
if diff expected.txt "$work/got.txt" > "$work/diff"; then echo "d1.js: $(wc -l < expected.txt) answers, all as Wrangler 4.177.0's local D1 gave them"; else echo "d1.js differs from the recorded answers (< recorded, > d1.js):"; head -60 "$work/diff" | cut -c1-400; tail -5 "$work/log"; exit 1; fi
node files.mjs || { tail -5 "$work/log"; exit 1; }
