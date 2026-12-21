#!/bin/zsh
# Builds swper from this checkout, so swper can build and check itself.
# Safe for swper to run, overnight jobs included: it writes only inside this checkout
# (build/) and a temp folder, uses no network, and never launches or installs anything.
#
#   scripts/self_build.sh          checks, then a test app at build/self/swper.app
#   scripts/self_build.sh check    checks only: JS syntax, the agent's safety tests, Swift typecheck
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
  model=${3:-$MODELS/Qwen_Qwen3.5-9B-Q6_K.gguf}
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
swiftc -typecheck -target arm64-apple-macos13.3 app/main.swift 2> "$TMPC/swift.log" || { grep -E 'error:' "$TMPC/swift.log" | head -20; fail "app/main.swift doesn't compile"; }
grep -c 'warning:' "$TMPC/swift.log" | read -r warn || true
print -r -- "swift: compiles (${warn:-0} warnings)"
[[ $mode == check ]] && { say "checks passed in $((SECONDS - started)) s"; exit 0; }

say "test app"
[[ -f $CONF ]] && source "$CONF"
LLAMA=${SWPER_LLAMA_DIR:-}
MODEL=${SWPER_BUILD_MODEL:-$MODELS/Qwen_Qwen3.5-9B-Q6_K.gguf}
[[ -n $LLAMA && -x $LLAMA/llama-server ]] || fail "don't know where llama-server is. In Terminal, run once: scripts/self_build.sh setup <llama-bin-dir>"
[[ -f $MODEL ]] || fail "no model at $MODEL (set it with scripts/self_build.sh setup)"
# The app saves a checked hash next to the model it installed; reuse it instead of hashing 8 GB.
sha=""
[[ -f $MODEL.sha256 ]] && sha=$(tr -d '[:space:]' < "$MODEL.sha256")
[[ $sha =~ '^[0-9a-f]{64}$' ]] || sha=""

SWPER_EDITION=dev SWPER_OUT=$OUT SWPER_ARCHS=arm64 SWPER_SKIP_MODEL_COPY=1 SWPER_MODEL_SHA256=$sha \
  scripts/build_app.sh "$MODEL" "$LLAMA" ${SWPER_BUILD_QUICK:-} > "$TMPC/build.log" 2>&1 \
  || { grep -v 'replacing existing signature' "$TMPC/build.log" | tail -30; fail "scripts/build_app.sh"; }
rmdir "${OUT:h}/.model" 2>/dev/null || true

say "checking the test app"
codesign --verify --deep "$OUT" || fail "signature"
plist=$OUT/Contents/Info.plist
[[ $(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$plist") == $(cat VERSION) ]] || fail "Info.plist version doesn't match VERSION"
[[ -x $OUT/Contents/MacOS/swper && -x $OUT/Contents/Resources/llama/llama-server ]] || fail "app is missing its programs"
diff -rq web "$OUT/Contents/Resources/web" >/dev/null || fail "web UI in the app doesn't match web/"
rev=$(git rev-parse --short HEAD 2>/dev/null || print -r -- unknown)
dirty=""; [[ -n $(git status --porcelain -- app web scripts 2>/dev/null) ]] && dirty=" + uncommitted changes"
print -r -- "built from $rev$dirty" > "${OUT:h}/BUILT_FROM"
say "ok: $OUT (version $(cat VERSION), from $rev$dirty) in $((SECONDS - started)) s"
print -r -- "To try it or switch to it, a person runs: scripts/self_promote.sh try   (or: install)"
