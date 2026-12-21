#!/bin/zsh
# Builds dist/swper.app (Swift shell + web UI + llama-server) and puts the model file
# next to it in dist/.model/, where make_dmg.sh picks it up. The model stays out of the
# app bundle: macOS scans the whole bundle before the first launch, and with 8 GB inside,
# that was 35-40 s with no window. The app copies the model on first launch, checking
# the SHA-256 recorded here.
#   scripts/build_app.sh path/to/model.gguf path/to/llama-bin-dir [path/to/quick-model.gguf]
# The optional quick model (Qwen3.5-4B) goes on the disk image, so the first launch needs no download.
# Without it, swper downloads the 4B first (pinned below), answers with it, and gets the 9B behind it.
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
# The smaller models, pinned by size and SHA-256 (bartowski's quantizations at fixed commits):
#   the 4B answers first on a new install while the 9B arrives, and is the model on 8-15 GB Macs;
#   the 2B is the model on Macs with less than 8 GB. A disk image may carry the 4B (QUICK); the
#   release download carries neither and fetches the one it needs, checked, on first launch.
QUICK_FILE=Qwen_Qwen3.5-4B-IQ4_XS.gguf QUICK_BYTES=2671339488
QUICK_SHA=628124c61a806897d3f28dcd416be6daff94f62f731eb900d4381875eac9e412
QUICK_URL=https://huggingface.co/bartowski/Qwen_Qwen3.5-4B-GGUF/resolve/4168f45a16a1290d65a4ec0fa312ae917a4c15d6/Qwen_Qwen3.5-4B-IQ4_XS.gguf
TINY_FILE=Qwen_Qwen3.5-2B-Q4_K_M.gguf TINY_BYTES=1396198496
TINY_SHA=57a1085840f497d764a7fc5d346922dbde961efb54cc792ea81d694fd846a1d8
TINY_URL=https://huggingface.co/bartowski/Qwen_Qwen3.5-2B-GGUF/resolve/7d26695454df6de5fbcce2e58681e62dae06ce43/Qwen_Qwen3.5-2B-Q4_K_M.gguf
# The big model, for Macs with 64 GB or more (HardwareProfile.fit): never on the disk image (it is
# 38 GB), always downloaded behind the 9B, which answers meanwhile. Same file as desktop/models.json.
BIG_FILE=Qwen_Qwen3.5-35B-A3B-Q8_0.gguf BIG_BYTES=37812647744
BIG_SHA=aab4d944b2d2cf26bfad662f3ee0a0a55511dfc2eb6d7454c4a172662a9213c8
BIG_URL=https://huggingface.co/bartowski/Qwen_Qwen3.5-35B-A3B-GGUF/resolve/3d2a22d4eb631b9c8fd2be94599dc2fd84b4a595/Qwen_Qwen3.5-35B-A3B-Q8_0.gguf
if [[ -n $QUICK ]]; then
  [[ -n ${SWPER_SKIP_MODEL_COPY:-} ]] || cp -c "$QUICK" "$MODELDIR/" 2>/dev/null || cp "$QUICK" "$MODELDIR/"
  QUICK_FILE=${QUICK:t}; QUICK_BYTES=$(stat -f %z "$QUICK")
  QUICK_SHA=$(openssl dgst -sha256 -r "$QUICK" | cut -d' ' -f1)
  [[ $QUICK_SHA == 628124c61a806897d3f28dcd416be6daff94f62f731eb900d4381875eac9e412 ]] || QUICK_URL=""   # another file: no download address
fi
echo "quick: $QUICK_FILE  $QUICK_BYTES bytes  sha256 $QUICK_SHA${QUICK:+ (on the disk image)}"
QUICK_PLIST="  <key>SwperQuickModelFile</key><string>$QUICK_FILE</string>
  <key>SwperQuickModelBytes</key><string>$QUICK_BYTES</string>
  <key>SwperQuickModelSHA256</key><string>$QUICK_SHA</string>
${QUICK_URL:+  <key>SwperQuickModelURL</key><string>$QUICK_URL</string>}
  <key>SwperTinyModelFile</key><string>$TINY_FILE</string>
  <key>SwperTinyModelBytes</key><string>$TINY_BYTES</string>
  <key>SwperTinyModelSHA256</key><string>$TINY_SHA</string>
  <key>SwperTinyModelURL</key><string>$TINY_URL</string>
  <key>SwperBigModelFile</key><string>$BIG_FILE</string>
  <key>SwperBigModelBytes</key><string>$BIG_BYTES</string>
  <key>SwperBigModelSHA256</key><string>$BIG_SHA</string>
  <key>SwperBigModelURL</key><string>$BIG_URL</string>"

# Optional extras, from the environment:
#   SWPER_GOOGLE_CLIENT_ID / SWPER_GOOGLE_CLIENT_SECRET  a Google OAuth "Desktop app" client, for Connect Gmail
#   SWPER_ISSUES_URL  where Report a problem opens a new issue; default: this repository's GitHub issues page
#   SWPER_UPDATE_FEED where updates are announced (signed update.json); default: this repository's latest GitHub release
#   SWPER_MODEL_URL   where a first launch without the model on its disk image downloads it (https, pinned);
#                     default: the Hugging Face file at a fixed commit, for the standard 9B model
xml() { print -r -- "${1//&/&amp;}" | sed -e 's/</\&lt;/g' -e 's/>/\&gt;/g'; }
EXTRA_PLIST=""
# SWPER_EDITION=dev: a dev edition that may change itself (scripts/self_build.sh sets it). Releases leave it out.
if [[ ${SWPER_EDITION:-} == dev ]]; then
  EXTRA_PLIST+="  <key>SwperEdition</key><string>dev</string>
"
fi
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
  <key>NSHumanReadableCopyright</key><string>Free software. Models: Qwen3.5-35B-A3B, Qwen3.5-9B, Qwen3.5-4B and Qwen3.5-2B (Apache-2.0). Runtime: llama.cpp (MIT).</string>
</dict></plist>
EOF
[[ -f assets/swper.icns ]] && cp assets/swper.icns "$C/Resources/swper.icns"

echo "== signing (ad-hoc, for development; scripts/sign_and_notarize.sh signs releases with a Developer ID)"
xattr -cr "$APP"
for f in "$C"/Resources/llama/*.dylib "$C/Resources/llama/llama-server"; do codesign --force -s - "$f"; done
codesign --force -s - "$APP"
codesign --verify --deep "$APP" && echo "signature ok"
du -sh "$APP" "$MODELDIR"
