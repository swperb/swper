#!/bin/zsh
# A live test copy of swper from this checkout, for adding features. Run it from Terminal.
#
#   scripts/dev.sh
#
# - Edits to web/ (JS, CSS, HTML) show at once: the app watches the folder. A stylesheet change
#   swaps in place; any other change reloads the page and brings the chat, project and draft back.
# - Edits to app/main.swift rebuild the app (checks included) and restart it. If the build
#   fails, the copy that's running keeps going and the errors are shown here.
# - While swper is mid-reply or on an overnight job, reloads and restarts wait until it's done,
#   so swper can change its own code without cutting off the task that's changing it.
# - Ctrl-C quits the test copy.
#
# It runs from build/dev/swper.app with the Safari Web Inspector on (Develop menu → swper).
# It uses the models you already have, so it needs no download, but it starts its own model
# server: quit your usual swper first if the Mac is short on memory.
set -euo pipefail
cd "${0:A:h}/.."
[[ -t 0 ]] || { print -r -- "Run this from Terminal (it launches swper and keeps watching), not from swper." >&2; exit 1; }

ROOT=$PWD
RUN=build/dev/swper.app
LOG=build/dev/dev.log
BUSY=$ROOT/build/dev/busy   # the app keeps this file while swper is working
pid=""

say() { print -r -- "[dev $(date +%H:%M:%S)] $*"; }
stamp() { stat -f %m app/main.swift; }

build() {
  say "building…"
  if scripts/self_build.sh 2>&1 | grep -vE '^To try it' | sed 's/^/    /'; then return 0; fi
  return 1
}
stop() {
  [[ -n $pid ]] || return 0
  kill -TERM $pid 2>/dev/null || true
  for _ in {1..50}; do kill -0 $pid 2>/dev/null || break; sleep 0.2; done
  kill -0 $pid 2>/dev/null && kill -KILL $pid 2>/dev/null || true
  pid=""
}
start() {
  rm -rf "$RUN"; mkdir -p "${RUN:h}"; ditto build/self/swper.app "$RUN"
  rm -f "$BUSY"
  SWPER_WEB="$ROOT/web" SWPER_DEBUG=1 SWPER_DEV_BUSY_FILE="$BUSY" "$RUN/Contents/MacOS/swper" >> "$LOG" 2>&1 &
  pid=$!
  say "running (pid $pid). Edit web/ for instant reloads, app/main.swift for a rebuild. Ctrl-C quits. Log: $LOG"
}
trap 'print; say "quitting the test copy"; stop; exit 0' INT TERM

others=$( (pgrep -f '/Contents/Resources/llama/llama-server' || true) | wc -l | tr -d ' ')
(( others > 0 )) && say "note: $others other swper model server(s) running; each uses about 8 GB of memory."

build || { say "the first build failed; fix it and run scripts/dev.sh again"; exit 1; }
start
last=$(stamp)
while true; do
  sleep 1
  if [[ -n $pid ]] && ! kill -0 $pid 2>/dev/null; then say "the test copy quit, so dev mode ends here"; exit 0; fi
  now=$(stamp)
  [[ $now == $last ]] && continue
  last=$now
  say "app/main.swift changed"
  while true; do
    built_from=$(stamp)
    if ! build; then say "build failed; the running copy is unchanged"; break; fi
    if [[ -f $BUSY ]]; then
      say "swper is working; restarting when it's done"
      while [[ -f $BUSY ]] && kill -0 $pid 2>/dev/null; do sleep 1; done
    fi
    # The code changed again while building or waiting: build that instead.
    [[ $(stamp) == $built_from ]] && { stop; start; break; }
    say "app/main.swift changed again"
  done
  last=$(stamp)
done
