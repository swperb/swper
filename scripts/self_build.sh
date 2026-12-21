#!/bin/zsh
# Builds swper from this checkout, so swper can build and check itself.
# Safe for swper to run, overnight jobs included: it writes only inside this checkout
# (build/) and a temp folder, uses no network, and never launches or installs anything.
#
#   scripts/self_build.sh          checks, then a test app at build/self/swper.app
#   scripts/self_build.sh check    checks only: JS syntax, the agent's safety tests, the app compiles
#
# The test app is the desktop (Tauri) app, the same one that ships, as a dev edition: Developer
# Mode and Improve swper on, no update checks (an update would replace it with the release). It
# shares the model with a swper that's already running (desktop/src/server.rs), so trying it
# doesn't load the model twice.
#   scripts/self_build.sh setup <llama-bin-dir> [model.gguf] [quick-model.gguf]
#                                  once per Mac, from Terminal: records where the build inputs are
#
# To try a test app or make it the swper you use, a person runs scripts/self_promote.sh.
set -euo pipefail
cd "${0:A:h}/.."
CONF=${SWPER_BUILD_CONF:-$HOME/.swper/build.env}
MODELS="$HOME/Library/Application Support/swper/models"
OUT=build/self/swper.app

say()  { print -r -- "== $*"; }
fail() { print -r -- "FAILED: $*" >&2; exit 1; }

if [[ ${1:-} == setup ]]; then
  llama=${2:?usage: scripts/self_build.sh setup <llama-bin-dir> [model.gguf] [quick-model.gguf]}
  model=${3:-$MODELS/Qwen_Qwen3.5-9B-Q6_K.gguf}   # kept for the older Mac app (scripts/build_app.sh)
  quick=${4:-}
  [[ -x $llama/llama-server ]] || fail "no llama-server in $llama"
  [[ -f $model ]] || fail "no model at $model"
  [[ -z $quick || -f $quick ]] || fail "no quick model at $quick"
  mkdir -p "${CONF:h}"
  { print -r -- "SWPER_LLAMA_DIR=${(q)llama:A}"
    print -r -- "SWPER_BUILD_MODEL=${(q)model:A}"
    [[ -n $quick ]] && print -r -- "SWPER_BUILD_QUICK=${(q)quick:A}" } > "$CONF"
  say "saved $CONF"; cat "$CONF"; exit 0
fi

mode=${1:-app}
[[ $mode == app || $mode == check ]] || fail "unknown option '$mode' (use: check, or nothing for a full test build)"

started=$SECONDS
TMPC=$(mktemp -d)
trap 'rm -rf "$TMPC"' EXIT
say "checks"
command -v node >/dev/null || fail "node isn't installed (it runs the agent's safety tests)"
for f in web/*.js; do node --check "$f" || fail "syntax error in $f"; done
node tests/agent_unit.cjs > "$TMPC/unit.log" 2>&1 || { tail -30 "$TMPC/unit.log"; fail "tests/agent_unit.cjs"; }
tail -1 "$TMPC/unit.log"
command -v cargo >/dev/null || fail "cargo isn't installed (it builds the app): https://rustup.rs"
(cd desktop && cargo check -q 2> "$TMPC/cargo.log") || { grep -E '^error' -A5 "$TMPC/cargo.log" | head -30; fail "the app (desktop/) doesn't compile"; }
grep -c '^warning' "$TMPC/cargo.log" | read -r warn || true
print -r -- "app: compiles (${warn:-0} warnings)"
[[ $mode == check ]] && { say "checks passed in $((SECONDS - started)) s"; exit 0; }

say "test app (a few minutes the first time)"
[[ -f $CONF ]] && source "$CONF"
LLAMA=${SWPER_LLAMA_DIR:-}
[[ -n $LLAMA && -x $LLAMA/llama-server ]] || fail "don't know where llama-server is. In Terminal, run once: scripts/self_build.sh setup <llama-bin-dir>"
command -v cargo-tauri >/dev/null || fail "the Tauri bundler isn't installed. In Terminal, run once: cargo install tauri-cli --version '^2'"
# The shipping build, as a dev edition with no update checks; only the .app (no disk image).
SWPER_EDITION=dev SWPER_NO_UPDATES=1 SWPER_BUNDLES=app desktop/package.sh "$LLAMA" > "$TMPC/build.log" 2>&1 \
  || { grep -v '^\s*Compiling' "$TMPC/build.log" | tail -30; fail "desktop/package.sh"; }
built=desktop/target/release/bundle/macos/swper.app
[[ -d $built ]] || fail "the build made no app at $built"
rm -rf "$OUT"; mkdir -p "${OUT:h}"
ditto "$built" "$OUT"

say "checking the test app"
codesign --verify --deep "$OUT" || fail "signature"
plist=$OUT/Contents/Info.plist
want=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' desktop/tauri.conf.json)
[[ $(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$plist") == $want ]] || fail "the app's version isn't $want (desktop/tauri.conf.json)"
[[ -x $OUT/Contents/MacOS/swper && -x $OUT/Contents/Resources/llama/llama-server ]] || fail "app is missing its programs"
rev=$(git rev-parse --short HEAD 2>/dev/null || print -r -- unknown)
dirty=""; [[ -n $(git status --porcelain -- desktop web scripts 2>/dev/null) ]] && dirty=" + uncommitted changes"
print -r -- "built from $rev$dirty" > "${OUT:h}/BUILT_FROM"
say "ok: $OUT (version $(cat VERSION), from $rev$dirty) in $((SECONDS - started)) s"
print -r -- "To try it or switch to it, a person runs: scripts/self_promote.sh try   (or: install)"
