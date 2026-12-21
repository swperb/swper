#!/bin/zsh
# The person's half of building swper with swper: run from Terminal, never by swper.
#
#   scripts/self_promote.sh try       open the test app from build/self (built by self_build.sh)
#   scripts/self_promote.sh install   make it the swper you use (/Applications/swper.app, or ~/Applications)
#   scripts/self_promote.sh rollback  put the swper you used before back
#
# install keeps the previous copy at ~/Applications/.swper-previous.app.
set -euo pipefail
cd "${0:A:h}/.."
APP=build/self/swper.app
# Where the swper you use is: /Applications when it's there (where the download goes), else ~/Applications.
if [[ -n ${SWPER_INSTALL_DIR:-} ]]; then DEST=$SWPER_INSTALL_DIR/swper.app
elif [[ -d /Applications/swper.app && -w /Applications ]]; then DEST=/Applications/swper.app
else DEST=$HOME/Applications/swper.app; fi
PREV=${DEST:h}/.swper-previous.app

fail() { print -r -- "FAILED: $*" >&2; exit 1; }
[[ -t 0 ]] || fail "run this from Terminal (it opens and installs apps, so swper doesn't run it)"
running() { pgrep -f "^${1}/Contents/MacOS/swper" >/dev/null 2>&1; }
need_quit() { running "$1" && fail "swper is running from $1. Quit it (⌘Q), then run this again."; return 0; }
need_built() {
  [[ -d $APP ]] || fail "no test app yet. Build one first: scripts/self_build.sh"
  codesign --verify --deep "$APP" || fail "the test app's signature doesn't check out; build it again"
}

case ${1:-} in
  try)
    need_built
    print -r -- "Opening the test app ($(cat build/self/BUILT_FROM 2>/dev/null || print -r -- 'unknown build'))."
    print -r -- "It uses the model your usual swper already has running, so it doesn't load it twice."
    open -n "$APP" ;;
  install)
    need_built
    need_quit "$DEST"
    mkdir -p "${DEST:h}"
    rm -rf "$DEST.new"
    ditto "$APP" "$DEST.new"
    codesign --verify --deep "$DEST.new" || fail "copy didn't verify"
    if [[ -d $DEST ]]; then rm -rf "$PREV"; mv "$DEST" "$PREV"; fi
    mv "$DEST.new" "$DEST"
    print -r -- "Installed $DEST ($(cat build/self/BUILT_FROM 2>/dev/null || print -r -- 'unknown build'))."
    [[ -d $PREV ]] && print -r -- "The previous one is kept; scripts/self_promote.sh rollback puts it back."
    open "$DEST" ;;
  rollback)
    [[ -d $PREV ]] || fail "no previous swper at $PREV"
    need_quit "$DEST"
    rm -rf "$DEST.bad"; [[ -d $DEST ]] && mv "$DEST" "$DEST.bad"
    mv "$PREV" "$DEST"; rm -rf "$DEST.bad"
    print -r -- "Put the previous swper back at $DEST."
    open "$DEST" ;;
  *) fail "use: try, install or rollback" ;;
esac
