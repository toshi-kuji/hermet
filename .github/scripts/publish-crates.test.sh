#!/usr/bin/env bash
# Tests publish-crates.sh without crates.io: the index is a folder served by a local web server, and `cargo` is a
# stand-in that records how it was called and behaves as the case says. Nothing is published. Needs bash, curl, python3.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
port=$((20000 + RANDOM % 20000))
mkdir -p "$work/index" "$work/bin"
(cd "$work/index" && exec python3 -m http.server "$port" --bind 127.0.0.1 >/dev/null 2>&1) &
server=$!
trap 'kill $server 2>/dev/null; rm -rf "$work"' EXIT
for _ in $(seq 50); do curl -s -o /dev/null "http://127.0.0.1:$port/" && break; sleep 0.1; done

# The stand-in for cargo. CARGO_MODE: ok (lists the version at once), late (lists it after 2 seconds, as an index
# that is behind), never (uploads and never lists), exists (fails with cargo's "already exists" and lists it),
# refused (fails with another error)
cat > "$work/bin/cargo" <<'STUB'
#!/usr/bin/env bash
echo "cargo $*" >> "$CALLS"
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
  ok) list ;;
  late) (sleep 2; list) >/dev/null 2>&1 & ;;
  never) ;;
  exists) list; echo "error: crate $name@$V already exists on crates.io index" >&2; exit 101 ;;
  refused) echo "error: failed to publish to registry: status 403 Forbidden" >&2; exit 101 ;;
esac
STUB
chmod +x "$work/bin/cargo"

failed=0
# run <name> <cargo mode> <expected exit> <expected number of cargo calls> [text the output must have]
run() {
  local name=$1 mode=$2 want_exit=$3 want_calls=$4 want_text=${5:-}
  : > "$work/calls"
  # The script's temporary files go under a folder of this test, which must be empty again when the script has ended
  mkdir -p "$work/tmp"
  local out rc calls left
  out=$(TMPDIR="$work/tmp" PATH="$work/bin:$PATH" CALLS="$work/calls" INDEX_DIR="$work/index" V=9.9.9 CARGO_MODE=$mode \
        VERSION=v9.9.9 CRATES_INDEX="${INDEX_URL:-http://127.0.0.1:$port}" INDEX_WAIT_TRIES=4 INDEX_WAIT_SECONDS=1 \
        bash "$here/publish-crates.sh" 2>&1)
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
run "all four listed: nothing is published" ok 0 0 "hermet-cli 9.9.9 is already on crates.io: passed over."

reset
run "none known to the index (404): four are published, in order" ok 0 4 "hermet-cli 9.9.9 is listed"
order=$(sed 's/.*\(hermet-[a-z]*\).*/\1/' "$work/calls" | tr '\n' ' ')
[ "$order" = "hermet-syntax hermet-config hermet-build hermet-cli " ] && echo "ok    the order of the four" || { echo "FAIL  order: $order"; failed=1; }

reset; for c in $all; do line "$c" 0.0.1 false; done
run "another version listed only: four are published" ok 0 4

reset; line hermet-syntax 9.9.9 false; line hermet-config 9.9.9 false
run "stopped half way before: the two left are published" ok 0 2 "hermet-config 9.9.9 is already on crates.io: passed over."

reset
run "the index lists a version late: the script waits for it" late 0 4 "hermet-cli 9.9.9 is listed"

reset
run "uploaded and never listed: stops after the bounded wait, the next crate is not published" never 1 1 "did not list it after 4 reads"

reset
run "cargo says the version already exists: taken for published" exists 0 4 "the index read before was behind"

reset
run "cargo is refused: stops, the next crate is not published" refused 101 1

reset; line hermet-syntax 9.9.9 true
run "a yanked version: stops, nothing is published" ok 1 0 "yanked"

reset; line hermet-syntax 9.9.10 false
run "9.9.10 is not taken for 9.9.9" ok 0 4

INDEX_URL="http://127.0.0.1:1" run "the index cannot be reached: stops, nothing is published" ok 1 0 "Could not reach the crates.io index"

exit $failed
