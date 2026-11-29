#!/usr/bin/env bash
# Runs a command, such as the tests, and fails if at any moment while it runs loopback connections
# waiting out their close hold more than so many local ports:
#
#   .github/scripts/time-wait.sh 3000 cargo test --locked
#
# The side of a connection that closes first waits in TIME_WAIT for a minute or so afterwards,
# holding its local port. When a test's clients close first, each connection holds a port of its
# own from the system's range of them, and a run making many short connections, beside others,
# runs out: "Can't assign requested address". When the server closes first, its connections all
# wait on the one port it listens on. So what's counted is distinct ports, not connections, and a
# count near the range's size means some test's clients close first again. The command's own
# failure comes first; with that, the peak is said, and at a peak over the limit, the ports most
# connections were waiting on then, each with the programs that listened on it while the command
# ran, and the program that started each: a test's server, or a program a test ran. The ports alone
# name nothing, since each run's servers take whatever port they're given, and a server is gone
# long before its connections stop waiting, so who listens is noted as the command runs. Windows,
# where `netstat` says it differently, runs the command alone.
set -u
limit=$1
shift
every=2

# The local and foreign address of each loopback connection in TIME_WAIT, one a line, or a failure.
# Through a pipe, an `ss` or `netstat` that failed was lost: it counted no port, and the check
# passed having seen nothing.
waiting() {
  local table
  if command -v ss > /dev/null 2>&1; then
    # Linux: with a state asked for, the local and peer addresses are the third and fourth columns.
    table=$(ss -Htan state time-wait 2> "$work/said") || return 1
    awk '$3 ~ /^(127\.|\[::1\])/ {print $3, $4}' <<< "$table"
  else
    # macOS: the fourth and fifth columns, each with its port after the last dot.
    table=$(netstat -an -p tcp 2> "$work/said") || return 1
    awk '$6 == "TIME_WAIT" && $4 ~ /^127\./ {print $4, $5}' <<< "$table"
  fi
}

# Each loopback port listened on now, with the program listening, as `PORT PID`, one a line.
listening() {
  if command -v ss > /dev/null 2>&1; then
    # Linux: `users:(("name",pid=N,fd=M))` after the addresses, for a program the runner's own.
    ss -Hltnp 2> /dev/null | awk '$4 ~ /^(127\.|\[::1\])/ && match($0, /pid=[0-9]+/) {
      n = split($4, at, /[.:]/); print at[n], substr($0, RSTART + 4, RLENGTH - 4)
    }'
  elif command -v lsof > /dev/null 2>&1; then
    # macOS: `p` and `n` fields, the name `127.0.0.1:PORT`.
    lsof -nP -iTCP -sTCP:LISTEN -Fpn 2> /dev/null | awk '/^p/ {pid = substr($0, 2)} /^n127\./ {
      n = split($0, at, ":"); print at[n], pid
    }'
  fi
}

# A program by its pid: its file's name, and the name of the one that started it.
who() {
  local args parent
  args=$(ps -o args= -p "$1" 2> /dev/null | awk '{print $1}')
  parent=$(ps -o ppid= -p "$1" 2> /dev/null | tr -d ' ')
  [ -n "$args" ] || return 0
  parent=$(ps -o args= -p "${parent:-0}" 2> /dev/null | awk '{print $1}')
  echo "${args##*/}, started by ${parent##*/}"
}

# How many distinct local ports those hold, or a failure.
held() {
  local ports
  ports=$(waiting) || return 1
  awk 'NF { n = split($1, at, /[.:]/); if (!(at[n] in seen)) { seen[at[n]] = 1; count++ } } END { print count + 0 }' <<< "$ports"
}

case "$(uname -s)" in
  MINGW* | MSYS* | CYGWIN*) exec "$@" ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
echo 0 > "$work/peak"
: > "$work/listeners"
(
  peak=0
  while :; do
    # Each port and program not seen listening before, named while it's still there to ask.
    listening | while read -r port pid; do
      grep -q "^$port $pid " "$work/listeners" || echo "$port $pid $(who "$pid")" >> "$work/listeners"
    done
    # One look that can't be had ends the looking, and the run then fails, saying so.
    if ! now=$(held); then
      echo "the connections waiting out their close couldn't be read: $(cat "$work/said")" > "$work/blind"
      exit 1
    fi
    if [ "$now" -gt "$peak" ]; then
      peak=$now
      echo "$peak" > "$work/peak"
      waiting > "$work/at-peak"
    fi
    sleep "$every"
  done
) &
sampler=$!
"$@"
status=$?
kill "$sampler" 2> /dev/null
wait "$sampler" 2> /dev/null
peak=$(cat "$work/peak")
if [ "$status" -ne 0 ]; then
  exit "$status"
fi
if [ -f "$work/blind" ]; then
  echo "::error::time-wait: $(cat "$work/blind"), so how many ports were held isn't known" >&2
  exit 1
fi
if [ "$peak" -gt "$limit" ]; then
  echo "::error::at one point $peak local ports were held by loopback connections waiting out their close, more than $limit: some test's clients close first, each holding a port of its own. The ports most were waiting on then, with how many, and what listened on each:" >&2
  awk '{n = split($2, at, /[.:]/); print at[n]}' "$work/at-peak" | sort | uniq -c | sort -rn | head -5 |
    while read -r count port; do
      listeners=$(awk -v port="$port" '$1 == port {$1 = ""; $2 = ""; sub(/^ +/, ""); print}' "$work/listeners" | sort -u | head -3 | paste -s -d ';' -)
      echo "  $count on port $port: ${listeners:-no listener seen}" >&2
    done
  exit 1
fi
echo "at most $peak local ports were held by loopback connections waiting out their close, within $limit"
