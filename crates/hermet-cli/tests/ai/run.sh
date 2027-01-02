#!/bin/bash
# hermet dev's Workers AI stand-in (src/dev/ai.js): worker.js runs by workerd alone, with workerd's own binding wired to
# ai.js as hermet dev wires it, and its answers are compared with expected.txt; exit 1 on a difference.
# expected.txt is what the stand-in is meant to answer. No model is called, here or anywhere in Hermet's tests.
# workerd is the one hermet dev downloaded (the newest under the cache folder), or HERMET_WORKERD_BIN.
set -u
cd "$(dirname "$0")" || exit 1
work=$(mktemp -d)
# On Windows (Git Bash) the programs started below are not MSYS programs: give them a path they can open
command -v cygpath >/dev/null 2>&1 && work=$(cygpath -m "$work")
pid=
trap '[ -n "$pid" ] && { kill $pid 2>/dev/null; wait $pid 2>/dev/null; }; rm -rf "$work"' EXIT
bin=${HERMET_WORKERD_BIN:-}
if [ -z "$bin" ]; then
  for cand in "${XDG_CACHE_HOME:-$HOME/.cache}"/hermet/workerd/*/workerd*; do
    [ -x "$cand" ] && { [ -z "$bin" ] || [ "$cand" -nt "$bin" ]; } && bin=$cand
  done
fi
[ -x "$bin" ] || { echo "no workerd: run hermet dev once, or set HERMET_WORKERD_BIN"; exit 1; }
cp worker.js config.capnp ai.json cat.bin "$work/" && cp ../../src/dev/ai.js "$work/ai.js" || exit 1
(cd "$work" && exec "$bin" serve config.capnp >"$work/log" 2>&1) &
pid=$!
for _ in $(seq 30); do curl -s --noproxy '*' -m 60 -o "$work/got.txt" -f "http://127.0.0.1:8786/run" && break; sleep 0.5; done
if diff expected.txt "$work/got.txt" > "$work/diff"; then echo "ai.js: $(wc -l < expected.txt) answers, all as expected"; else echo "ai.js differs from the expected answers (< expected, > ai.js):"; head -60 "$work/diff" | cut -c1-400; tail -5 "$work/log"; exit 1; fi
