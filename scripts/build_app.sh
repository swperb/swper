#!/bin/zsh
# Builds dist/swper.app (Swift shell + web UI + llama-server) and puts the model file
# next to it in dist/.model/, where make_dmg.sh picks it up. The model stays out of the
# app bundle: macOS scans the whole bundle before the first launch, and with 8 GB inside,
# that was 35-40 s with no window. The app copies the model on first launch, checking
# the SHA-256 recorded here.
#   scripts/build_app.sh path/to/model.gguf path/to/llama-bin-dir [path/to/quick-model.gguf]
# The optional quick model (Qwen3.5-4B) answers on the first launch while the full model copies.
set -euo pipefail
cd "${0:A:h}/.."
MODEL=${1:?model .gguf path}
LLAMA=${2:?folder with llama-server and its dylibs}
QUICK=${3:-${SWPER_QUICK_MODEL:-}}
VERSION=$(cat VERSION)
APP=${SWPER_OUT:-dist/swper.app}
C=$APP/Contents

MODELDIR=${APP:h}/.model
rm -rf "$APP" "$MODELDIR"; mkdir -p "$C/MacOS" "$C/Resources/llama" "$C/Resources/licenses" "$MODELDIR"

echo "== compiling shell"
# Universal shell, so an Intel Mac opens a window that explains, instead of "can't be opened".
# The model server itself is Apple Silicon only.
# SWPER_ARCHS=arm64 builds one slice only (faster; scripts/self_build.sh uses it for test builds).
TMPB=$(mktemp -d)
slices=()
for arch in ${=${SWPER_ARCHS:-arm64 x86_64}}; do
  swiftc -O -target $arch-apple-macos13.3 app/main.swift -o "$TMPB/swper-$arch"
  slices+=("$TMPB/swper-$arch")
done
lipo -create $slices -output "$C/MacOS/swper"
rm -rf "$TMPB"

echo "== web UI"
cp -R web "$C/Resources/web"

echo "== llama-server and the libraries it needs"
cp "$LLAMA/llama-server" "$C/Resources/llama/"
# copy the @rpath dylib closure (follow symlinks, keep the names the loader asks for)
typeset -A seen
queue=("$LLAMA/llama-server")
while (( ${#queue} )); do
  f=${queue[1]}; queue=(${queue[2,-1]})
  for lib in $(otool -L "$f" | awk 'NR>1 && $1 ~ /^@rpath\// {sub("@rpath/","",$1); print $1}'); do
    [[ -n ${seen[$lib]:-} ]] && continue
    seen[$lib]=1
    cp -L "$LLAMA/$lib" "$C/Resources/llama/$lib"
    queue+=("$LLAMA/$lib")
  done
done
# Metal shader source, if the build ships it next to the binary
for extra in default.metallib ggml-metal.metal ggml-common.h; do [[ -f "$LLAMA/$extra" ]] && cp "$LLAMA/$extra" "$C/Resources/llama/"; done

echo "== model (next to the app, not inside it)"
# SWPER_SKIP_MODEL_COPY=1 leaves .model empty, for test builds that use the model already
# installed in ~/Library/Application Support/swper/models. SWPER_MODEL_SHA256 skips hashing 8 GB
# when the caller already knows the hash.
[[ -n ${SWPER_SKIP_MODEL_COPY:-} ]] || cp -c "$MODEL" "$MODELDIR/" 2>/dev/null || cp "$MODEL" "$MODELDIR/"
MODEL_FILE=${MODEL:t}
MODEL_BYTES=$(stat -f %z "$MODEL")
MODEL_SHA=${SWPER_MODEL_SHA256:-$(openssl dgst -sha256 -r "$MODEL" | cut -d' ' -f1)}
echo "$MODEL_FILE  $MODEL_BYTES bytes  sha256 $MODEL_SHA"
QUICK_PLIST=""
if [[ -n $QUICK ]]; then
  [[ -n ${SWPER_SKIP_MODEL_COPY:-} ]] || cp -c "$QUICK" "$MODELDIR/" 2>/dev/null || cp "$QUICK" "$MODELDIR/"
  QUICK_SHA=$(openssl dgst -sha256 -r "$QUICK" | cut -d' ' -f1)
  echo "quick: ${QUICK:t}  $(stat -f %z "$QUICK") bytes  sha256 $QUICK_SHA"
  QUICK_PLIST="  <key>SwperQuickModelFile</key><string>${QUICK:t}</string>
  <key>SwperQuickModelBytes</key><string>$(stat -f %z "$QUICK")</string>
  <key>SwperQuickModelSHA256</key><string>$QUICK_SHA</string>"
fi

# Optional extras, from the environment:
#   SWPER_GOOGLE_CLIENT_ID / SWPER_GOOGLE_CLIENT_SECRET  a Google OAuth "Desktop app" client, for Connect Gmail
#   SWPER_ISSUES_URL  where Report a problem opens a new issue; default: this repository's GitHub issues page
#   SWPER_UPDATE_FEED where updates are announced (signed update.json); default: this repository's latest GitHub release
#   SWPER_MODEL_URL   where a first launch without the model on its disk image downloads it (https, pinned);
#                     default: the Hugging Face file at a fixed commit, for the standard 9B model
xml() { print -r -- "${1//&/&amp;}" | sed -e 's/</\&lt;/g' -e 's/>/\&gt;/g'; }
EXTRA_PLIST=""
if [[ -n ${SWPER_GOOGLE_CLIENT_ID:-} ]]; then
  EXTRA_PLIST+="  <key>SwperGoogleClientID</key><string>$(xml "$SWPER_GOOGLE_CLIENT_ID")</string>
  <key>SwperGoogleClientSecret</key><string>$(xml "${SWPER_GOOGLE_CLIENT_SECRET:-}")</string>
"
  echo "gmail: Google sign-in included"
else
  echo "gmail: no SWPER_GOOGLE_CLIENT_ID, so Connect Gmail will say this build has no Google sign-in"
fi
ISSUES=${SWPER_ISSUES_URL:-}
if [[ -z $ISSUES ]]; then
  origin=$(git remote get-url origin 2>/dev/null || true)
  if [[ $origin =~ 'github\.com[:/]([^/]+/[^/.]+)' ]]; then ISSUES="https://github.com/${match[1]}/issues/new"; fi
fi
origin=$(git remote get-url origin 2>/dev/null || true)
REPO_SLUG=""; [[ $origin =~ 'github\.com[:/]([^/]+/[^/.]+)' ]] && REPO_SLUG=${match[1]}
FEED=${SWPER_UPDATE_FEED:-${REPO_SLUG:+https://github.com/$REPO_SLUG/releases/latest/download/update.json}}
if [[ -n $FEED && -f app/update-key.pub ]]; then
  EXTRA_PLIST+="  <key>SwperUpdateFeed</key><string>$(xml "$FEED")</string>
  <key>SwperUpdatePublicKey</key><string>$(tr -d '[:space:]' < app/update-key.pub)</string>
"
  echo "updates: $FEED"
else
  echo "updates: off (no feed or no app/update-key.pub)"
fi
MODEL_URL=${SWPER_MODEL_URL:-}
if [[ -z $MODEL_URL && ${MODEL:t} == Qwen_Qwen3.5-9B-Q6_K.gguf ]]; then
  MODEL_URL="https://huggingface.co/bartowski/Qwen_Qwen3.5-9B-GGUF/resolve/182be2fd6c7bc44887d88a91cb03ff009cc9f549/Qwen_Qwen3.5-9B-Q6_K.gguf"
fi
if [[ -n $MODEL_URL ]]; then
  EXTRA_PLIST+="  <key>SwperModelURL</key><string>$(xml "$MODEL_URL")</string>
"
  echo "model download: $MODEL_URL"
fi
if [[ -n $ISSUES ]]; then
  EXTRA_PLIST+="  <key>SwperIssuesURL</key><string>$(xml "$ISSUES")</string>
"
  echo "reports: $ISSUES"
fi

echo "== licenses"
cp licenses/* "$C/Resources/licenses/"
cp "$LLAMA/LICENSE" "$C/Resources/licenses/llama.cpp-LICENSE.txt"

cat > "$C/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>swper</string>
  <key>CFBundleDisplayName</key><string>swper</string>
  <key>CFBundleExecutable</key><string>swper</string>
  <key>CFBundleIdentifier</key><string>org.swper.app</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleIconFile</key><string>swper</string>
  <key>LSMinimumSystemVersion</key><string>13.3</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>SwperModelFile</key><string>$MODEL_FILE</string>
  <key>SwperModelBytes</key><string>$MODEL_BYTES</string>
  <key>SwperModelSHA256</key><string>$MODEL_SHA</string>
$QUICK_PLIST
$EXTRA_PLIST  <key>NSCalendarsUsageDescription</key><string>swper reads your calendar to answer questions about your schedule. It never changes events, and nothing leaves this Mac.</string>
  <key>NSCalendarsFullAccessUsageDescription</key><string>swper reads your calendar to answer questions about your schedule. It never changes events, and nothing leaves this Mac.</string>
  <key>NSAppleEventsUsageDescription</key><string>swper searches and reads Apple Mail to answer questions about your email. It never sends, deletes or changes mail, and nothing leaves this Mac.</string>
  <key>NSHumanReadableCopyright</key><string>Free software. Models: Qwen3.5-9B and Qwen3.5-4B (Apache-2.0). Runtime: llama.cpp (MIT).</string>
</dict></plist>
EOF
[[ -f assets/swper.icns ]] && cp assets/swper.icns "$C/Resources/swper.icns"

echo "== signing (ad-hoc, for development; scripts/sign_and_notarize.sh signs releases with a Developer ID)"
xattr -cr "$APP"
for f in "$C"/Resources/llama/*.dylib "$C/Resources/llama/llama-server"; do codesign --force -s - "$f"; done
codesign --force -s - "$APP"
codesign --verify --deep "$APP" && echo "signature ok"
du -sh "$APP" "$MODELDIR"
