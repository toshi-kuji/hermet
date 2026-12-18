#!/bin/bash
# The front of hermet dev (src/dev/front.js: _redirects, the file for a URL, _headers) against the answers Wrangler
# 4.172.1 gave for the same public files (pub/), URL by URL (urls.txt) and for GET, HEAD and POST (2026-12-09).
#   bash run.sh            compares front.js, run by workerd alone, with expected.txt; exit 1 on any difference
#   bash run.sh record     writes expected.txt from wrangler dev (WRANGLER names its executable); only for a new Wrangler
# workerd is the one hermet dev downloaded (the newest under the cache folder), or HERMET_WORKERD_BIN.
# answers.cjs asks (Node, so that each path goes out byte for byte: curl changes some on some machines). urls.txt has
# no URL with raw non-ASCII characters or spaces (the percent-encoded forms are there). A request that fails stops the run.
# gen.cjs writes the workerd configuration with FILES and HEADERS as hermet dev's Rust code writes them.
set -u
cd "$(dirname "$0")"
work=$(mktemp -d)
# On Windows (Git Bash) the programs started below are not MSYS programs: give them a path they can open
command -v cygpath >/dev/null 2>&1 && work=$(cygpath -m "$work")
pid=
trap '[ -n "$pid" ] && { kill $pid 2>/dev/null; wait $pid 2>/dev/null; }; rm -rf "$work"' EXIT
answers() { node answers.cjs "$1"; } # <port>: one line per URL and method
if [ "${1:-}" = record ]; then
  port=8797
  "${WRANGLER:-wrangler}" dev --config wrangler.json --port $port --ip 127.0.0.1 >"$work/log" 2>&1 &
  pid=$!
  for i in $(seq 60); do curl -s -m 30 -o /dev/null "http://127.0.0.1:$port/a.txt" && break; sleep 1; done
  answers $port > expected.txt || exit 1
  echo "recorded $(wc -l < expected.txt) answers"
  exit 0
fi
bin=${HERMET_WORKERD_BIN:-$(ls -t "${XDG_CACHE_HOME:-$HOME/.cache}"/hermet/workerd/*/workerd* 2>/dev/null | head -1)}
[ -x "$bin" ] || { echo "no workerd: run hermet dev once, or set HERMET_WORKERD_BIN"; exit 1; }
port=8796
cp -r pub worker.js "$work/" && cp ../../src/dev/front.js "$work/front.js" && node gen.cjs "$work" $port || exit 1
"$bin" serve "$work/config.capnp" >"$work/log" 2>&1 &
pid=$!
for i in $(seq 30); do curl -s -m 30 -o /dev/null -X POST -H "x-hermet-dev-token: t" "http://127.0.0.1:$port/__hermet_dev/ready" && break; sleep 0.5; done
# Which host names are answered (not Wrangler's: hermet dev's own rule). gen.cjs gives HOSTS one name, as --allow-host
# does. The URL's host is the Host header; curl still connects to 127.0.0.1
host() { curl -s -m 30 -o /dev/null -w "%{http_code}" -H "Host: $1" "http://127.0.0.1:$port/docs/b.txt"; }
hosts="$(host "localhost:$port") $(host "127.0.0.1:$port") $(host "[::1]:$port") $(host LOCALHOST) $(host "dev.example.test:$port") $(host other.example.test) $(host "127.0.0.1.other.example.test:$port") $(host "localhost.") $(curl -s -m 30 -o /dev/null -w "%{http_code}" -X POST -H "Host: other.example.test" "http://127.0.0.1:$port/form")"
[ "$hosts" = "200 200 200 200 200 403 403 403 403" ] || { echo "front.js: host names: got $hosts, expected 200 200 200 200 200 403 403 403 403"; exit 1; }
curl -s -m 30 -H "Host: other.example.test" "http://127.0.0.1:$port/docs/b.txt" | grep -q -- "--allow-host other.example.test" || { echo "front.js: the 403 does not say how to allow the host"; exit 1; }
echo "front.js: a request for another host name gets 403; this machine's names and the one allowed are answered"
answers $port > "$work/got.txt" || exit 1
if diff expected.txt "$work/got.txt" > "$work/diff"; then echo "front.js: $(wc -l < expected.txt) answers, all as Wrangler 4.172.1 gave them"; else echo "front.js differs from the recorded answers (< recorded, > front.js):"; head -40 "$work/diff"; tail -5 "$work/log"; exit 1; fi
