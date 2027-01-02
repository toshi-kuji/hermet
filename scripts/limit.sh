#!/bin/bash
# Runs a command with a time limit, the same way on Linux, macOS and Windows (Git Bash): macOS has no timeout command,
# and on Windows a program started from bash keeps running when that bash is ended (2026-12-18).
#   bash scripts/limit.sh <seconds> <what> <command> [arguments...]
#   . scripts/limit.sh   then in the script:   limit <seconds> <what> <command> [arguments...]
# The command's output (stdout and stderr together) is printed as it comes, and its exit status is returned. When the
# limit is reached, this prints on stderr what was stopped (<what>, the command, the processes of it still running), after
# how long, and the command's last output; it ends the command and every process it started, and returns 124: a failure.
# A step of GitHub Actions also gets an error annotation. Optional:
#   LIMIT_LOG=<file>      the end of that file is printed too (the log of a server the command talks to)
#   LIMIT_RECORD=<file>   one line is added to it per limit reached, so that a script can fail for it at its end
# When this file is run (not sourced) and is itself told to stop (TERM, INT, HUP), it ends the command the same way.

case "$(uname -s)" in MINGW* | MSYS* | CYGWIN*) limit_windows=1 ;; *) limit_windows= ;; esac

# "pid parent-pid name" for every process of this machine. On Windows these are Windows' ids, and a process may have two
# lines: its parent in Windows, and its parent in bash. Bash's is kept across exec: a program that a forked bash execs
# (`sleep 300 &`) has, in Windows, a parent that has already ended. Windows' is the only one for the processes a native
# program starts (workerd under hermet)
limit_table() {
  if [ -n "$limit_windows" ]; then
    # PowerShell variables must not expand in bash.
    # shellcheck disable=SC2016
    powershell.exe -NoProfile -NonInteractive -Command 'Get-CimInstance Win32_Process | ForEach-Object { "$($_.ProcessId) $($_.ParentProcessId) $($_.Name)" }' 2>/dev/null | tr -d '\r'
    local d w pp pw name
    for d in /proc/[0-9]*; do
      # These files may end without a newline: read then fails but has read the value
      w=''; pp=''; pw=''; name=''
      read -r w 2>/dev/null <"$d/winpid"; read -r pp 2>/dev/null <"$d/ppid"
      if [ -z "$w" ] || [ -z "$pp" ]; then continue; fi
      read -r pw 2>/dev/null <"/proc/$pp/winpid"; [ -n "$pw" ] || continue
      read -r name 2>/dev/null <"$d/exename"
      echo "$w $pw ${name##*/}"
    done
  else
    ps -A -o pid= -o ppid= -o comm=
  fi
}
# The lines of limit_table for a process and all the processes under it (its id as limit_table gives it), one per process
limit_tree() {
  limit_table | awk -v root="$1" '
    { from[NR] = $2; to[NR] = $1; if (!($1 in line)) { line[$1] = $0; order[++n] = $1 } }
    END {
      keep[root] = 1
      for (changed = 1; changed;) { changed = 0; for (i = 1; i <= NR; i++) if ((from[i] in keep) && !(to[i] in keep)) { keep[to[i]] = 1; changed = 1 } }
      for (i = 1; i <= n; i++) if (order[i] in keep) print line[order[i]]
    }'
}
# The id limit_table uses for a process bash started ($!): on Windows, the Windows id. Empty once it has ended
limit_id() {
  if [ -n "$limit_windows" ]; then cat "/proc/$1/winpid" 2>/dev/null; else kill -0 "$1" 2>/dev/null && echo "$1"; fi
}
# Ends a process bash started ($!) and every process under it: TERM first on Linux and macOS (5 seconds to end), then KILL;
# on Windows, taskkill /F. Twice, for a process started meanwhile
limit_end() {
  local id p
  local -a pids
  id=$(limit_id "$1")
  [ -n "$id" ] || return 0
  for _ in 1 2; do
    pids=()
    while read -r p; do [ -n "$p" ] && pids+=("$p"); done < <(limit_tree "$id" | awk '{ print $1 }')
    [ "${#pids[@]}" -gt 0 ] || break
    if [ -n "$limit_windows" ]; then
      for p in "${pids[@]}"; do taskkill //F //PID "$p" >/dev/null 2>&1; done
    else
      kill -TERM "${pids[@]}" 2>/dev/null
      for _ in $(seq 25); do kill -0 "${pids[@]}" 2>/dev/null || break; sleep 0.2; done
      kill -KILL "${pids[@]}" 2>/dev/null
    fi
  done
  wait "$1" 2>/dev/null
  return 0
}

limit() {
  local seconds=$1 what=$2 out start cmd status shown=0 size id still
  shift 2
  out=$(mktemp)
  start=$SECONDS
  "$@" >"$out" 2>&1 &
  cmd=$!
  limit_cmd=$cmd
  limit_what=$what
  # Prints what the command has written since the last time
  limit_show() { size=$(wc -c <"$out" | tr -d ' '); if [ "$size" -gt "$shown" ]; then tail -c +$((shown + 1)) "$out" | head -c $((size - shown)); shown=$size; fi; }
  while kill -0 "$cmd" 2>/dev/null; do
    limit_show
    if [ $((SECONDS - start)) -ge "$seconds" ]; then
      {
        echo "TIMEOUT  $what: still running after $((SECONDS - start)) s (the limit is $seconds s); it is stopped, with every process it started"
        echo "  the command: $*"
        id=$(limit_id "$cmd")
        still=$([ -n "$id" ] && limit_tree "$id")
        echo "  its processes still running (id, parent id, name):"
        printf '%s\n' "${still:-    (none found)}" | sed 's/^ */    /'
        echo "  its last output:"
        tail -n 20 "$out" | sed 's/^/    /'
        if [ -n "${LIMIT_LOG:-}" ] && [ -f "$LIMIT_LOG" ]; then echo "  the end of $LIMIT_LOG:"; tail -n 30 "$LIMIT_LOG" | sed 's/^/    /'; fi
      } >&2
      [ -n "${GITHUB_ACTIONS:-}" ] && echo "::error title=Timeout::$what: still running after $((SECONDS - start)) s, stopped" >&2
      [ -n "${LIMIT_RECORD:-}" ] && echo "$what ($seconds s)" >>"$LIMIT_RECORD"
      limit_end "$cmd" >&2
      limit_show
      limit_cmd=
      rm -f "$out"
      return 124
    fi
    sleep 0.2
  done
  wait "$cmd"
  status=$?
  limit_show
  limit_cmd=
  rm -f "$out"
  return $status
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  [ $# -ge 3 ] || { echo "usage: bash scripts/limit.sh <seconds> <what> <command> [arguments...]" >&2; exit 2; }
  limit_cmd=
  trap '[ -n "$limit_cmd" ] && { echo "limit.sh was told to stop: ending $limit_what and every process it started" >&2; limit_end "$limit_cmd" >&2; }; exit 143' TERM INT HUP
  limit "$@"
  exit $?
fi
