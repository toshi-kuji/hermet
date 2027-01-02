#!/bin/bash
# scripts/limit.sh on this machine's operating system (2026-12-18): a command that reaches its limit is ended with every
# process it started (one that ignores TERM too, and on Windows a native program), the exit status is 124, the log says
# what was stopped and after how long, and a process that is not the command's keeps running. A command that ends in
# time keeps its own exit status and output. And limit.sh, told to stop, ends its command the same way.
# Usage, from the repository's folder (node on PATH): bash scripts/check-limit.sh
# Prints one line per check (OK / NG) and exits 1 if any is NG. Each wait here is bounded.
set -u
ng=0
check() { if [ "$2" = ok ]; then echo "OK  $1${3:+  ($3)}"; else echo "NG  $1${3:+  ($3)}"; ng=$((ng + 1)); fi; }
case "$(uname -s)" in MINGW* | MSYS* | CYGWIN*) windows=1 ;; *) windows= ;; esac
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
. "$here/limit.sh"

# The ids of a process started from bash: "bash-id" and, on Windows, "bash-id/windows-id"
ids_of() { if [ -n "$windows" ]; then echo "$1/$(cat "/proc/$1/winpid" 2>/dev/null)"; else echo "$1"; fi; }
# Whether a process of ids_of still runs: by its bash id, and on Windows also by its Windows id. A zombie (ended, not
# yet reaped by its new parent) has ended
alive() {
  kill -0 "${1%%/*}" 2>/dev/null && { [ -n "$windows" ] || ! ps -o stat= -p "${1%%/*}" 2>/dev/null | grep -q "^Z"; } && return 0
  [ -n "$windows" ] && [ "$1" != "${1#*/}" ] && tasklist //FI "PID eq ${1#*/}" //NH 2>/dev/null | grep -qw "${1#*/}" && return 0
  return 1
}
# A command with processes under it: a sleep, a native program (node), a sleep under a subshell, and on Linux and macOS
# a sleep that ignores TERM. Each one writes its ids to $work/ids; the command itself writes its own first
tree_command() {
  # It reads dir (the folder for the ids) and windows from its environment
  cat <<'EOF'
ids() { if [ -n "$2" ]; then echo "$1/$(cat "/proc/$1/winpid" 2>/dev/null)"; else echo "$1"; fi; }
ids $$ "$windows" >"$dir/ids"
sleep 301 & ids $! "$windows" >>"$dir/ids"
node -e "setTimeout(() => {}, 302000)" & ids $! "$windows" >>"$dir/ids"
(sleep 303 & ids $! "$windows" >>"$dir/ids"; wait) &
[ -z "$windows" ] && { bash -c 'trap "" TERM; exec sleep 304' & ids $! "$windows" >>"$dir/ids"; }
echo "the command has started its processes"
wait
EOF
}
# Waits until the command has written the ids of all its processes (at most 20 s)
wait_ids() { local want=$((${1})); for i in $(seq 100); do [ "$(wc -l <"$work/ids" 2>/dev/null | tr -d ' ')" -ge "$want" ] && return 0; sleep 0.2; done; return 1; }
expected=$([ -n "$windows" ] && echo 4 || echo 5)
left() { local n=0 id; while read -r id; do alive "$id" && n=$((n + 1)); done <"$work/ids"; echo "$n"; }

# A process that is not the command's: started here, beside it. It must keep running
sleep 600 &
bystander=$(ids_of $!)
node -e "setTimeout(() => {}, 600000)" &
bystander_native=$(ids_of $!)
trap 'for id in "$bystander" "$bystander_native"; do kill "${id%%/*}" 2>/dev/null; done; rm -rf "$work"' EXIT

# 1. A command that reaches its limit (as the steps run it: bash scripts/limit.sh)
began=$SECONDS
dir=$work windows=$windows LIMIT_RECORD="$work/record" bash "$here/limit.sh" 3 "a command with processes under it" \
  bash -c "$(tree_command)" >"$work/out" 2>"$work/err"
status=$?
took=$((SECONDS - began))
wait_ids "$expected" || true
check "the command had started its processes" "$(is=$(wc -l <"$work/ids" | tr -d ' '); [ "$is" -eq "$expected" ] && echo ok || echo no)" "$(wc -l <"$work/ids" | tr -d ' ') of $expected"
check "the exit status is 124" "$([ $status -eq 124 ] && echo ok || echo no)" "$status"
check "it was stopped at its limit, not before" "$([ $took -ge 3 ] && [ $took -le 40 ] && echo ok || echo no)" "$took s for a limit of 3 s"
sleep 1
check "the command and every process under it have ended" "$(is=$(left); [ "$is" -eq 0 ] && echo ok || echo no)" "$(left) of $expected still running: $(tr '\n' ' ' <"$work/ids")"
check "the log names the command that was stopped" "$(grep -q '^TIMEOUT  a command with processes under it: still running after [0-9]* s (the limit is 3 s)' "$work/err" && grep -q '^  the command: bash -c ids()' "$work/err" && echo ok || echo no)"
check "the log lists its processes and its last output" "$(grep -q 'its processes still running' "$work/err" && grep -q '    the command has started its processes' "$work/err" && echo ok || echo no)"
if [ -n "${GITHUB_ACTIONS:-}" ]; then
  check "GitHub Actions gets an error annotation" "$(grep -q '^::error title=Timeout::a command with processes under it' "$work/err" && echo ok || echo no)"
fi
check "the limit reached is recorded (LIMIT_RECORD)" "$(grep -q 'a command with processes under it (3 s)' "$work/record" 2>/dev/null && echo ok || echo no)"
check "a process that is not the command's keeps running" "$(alive "$bystander" && echo ok || echo no)" "$bystander"
check "a native program that is not the command's keeps running" "$(alive "$bystander_native" && echo ok || echo no)" "$bystander_native"
echo "--- what limit.sh printed:"
sed 's/^/    /' "$work/err"

# 2. Commands that end in time keep their exit status and their output (both ways of using limit.sh)
out=$(limit 30 "exit 7" bash -c 'echo out; echo err >&2; exit 7')
status=$?
check "a command that ends in time keeps its exit status (limit)" "$([ $status -eq 7 ] && echo ok || echo no)" "$status"
check "and its output, stdout and stderr" "$([ "$out" = "$(printf 'out\nerr')" ] && echo ok || echo no)" "$(echo "$out" | tr '\n' ' ')"
out=$(bash "$here/limit.sh" 30 "exit 0" bash -c 'echo fine')
status=$?
check "a command that ends in time keeps its exit status (bash limit.sh)" "$([ $status -eq 0 ] && [ "$out" = fine ] && echo ok || echo no)" "$status: $out"
bash "$here/limit.sh" 30 "exit 3" bash -c 'exit 3' >/dev/null 2>&1
status=$?
check "a failure that ends in time is not a timeout" "$([ $status -eq 3 ] && echo ok || echo no)" "$status"

# 3. limit.sh told to stop (as when a step is cancelled): it ends its command the same way, and exits 143
: >"$work/ids"
dir=$work windows=$windows bash "$here/limit.sh" 60 "a command that is stopped from outside" bash -c "$(tree_command)" >/dev/null 2>"$work/err2" &
runner=$!
wait_ids "$expected" || true
kill -TERM "$runner"
for i in $(seq 150); do kill -0 "$runner" 2>/dev/null || break; sleep 0.2; done
wait "$runner"
status=$?
sleep 1
check "limit.sh told to stop exits 143" "$([ $status -eq 143 ] && echo ok || echo no)" "$status"
check "and has ended its command with every process under it" "$(is=$(left); [ "$is" -eq 0 ] && echo ok || echo no)" "$(left) of $expected still running"
check "a process that is not the command's still runs after that" "$(alive "$bystander" && alive "$bystander_native" && echo ok || echo no)"

echo "$ng NG"
[ "$ng" -eq 0 ]
