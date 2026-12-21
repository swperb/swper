#!/bin/zsh
# Builds the Tauri host and runs it as a small .app on this Mac (build/tauri/swper.app), so it
# has its own name and icon in the Dock. Uses the model server from the Mac dev build unless
# SWPER_LLAMA_SERVER is set. Packaging for real (.dmg, .msi, .AppImage) comes in phase 3.
#   --dev   live editing: the page comes from web/ and reloads when it changes, held while
#           swper is working (build/tauri/busy exists while it is).
#   --build-only   make the .app and stop (SWPER_APP: where; default build/tauri/swper.app)
# Updates can be tried with a local feed: SWPER_UPDATE_FEED=file://…, SWPER_UPDATE_PUBLIC_KEY,
# SWPER_UPDATE_TEST=1 and SWPER_UPDATE_SKIP_GATEKEEPER=1 are passed through (never in a release).
set -e
dev=0; build_only=0
for a in "$@"; do case $a in --dev) dev=1;; --build-only) build_only=1;; esac; done
here=${0:A:h}
root=${here:h}
cd $here
cargo build ${=SWPER_CARGO_FLAGS}
app=${SWPER_APP:-$root/build/tauri/swper.app}
version=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' tauri.conf.json)
rm -rf $app
mkdir -p $app/Contents/MacOS $app/Contents/Resources
cp target/debug/swper-desktop $app/Contents/MacOS/swper
cp $root/assets/swper.icns $app/Contents/Resources/swper.icns
cat > $app/Contents/Info.plist <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>org.swper.desktop</string>
  <key>CFBundleName</key><string>swper</string>
  <key>CFBundleExecutable</key><string>swper</string>
  <key>CFBundleIconFile</key><string>swper.icns</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
$(sed -n '/<dict>/,/<\/dict>/p' Info.plist | sed '1d;$d')
</dict></plist>
EOF
# Sign with a stable identity when there is one (an Apple Development certificate, or
# SWPER_SIGN_IDENTITY): macOS then remembers what the person allowed (such as reading files in
# Documents) across rebuilds. An ad-hoc signature is new on every build, so macOS asks again.
ident=${SWPER_SIGN_IDENTITY:-$(security find-identity -v -p codesigning 2>/dev/null | grep -m1 '"Apple Development' | awk '{print $2}')}
codesign -s ${ident:--} --force $app >/dev/null 2>&1 || codesign -s - --force $app >/dev/null 2>&1 || true
(( build_only )) && { echo "built $app ($version)"; exit 0; }
export SWPER_LLAMA_SERVER=${SWPER_LLAMA_SERVER:-$root/build/dev/swper.app/Contents/Resources/llama/llama-server}
# open (not exec) so macOS sees it as an app; -W waits, so Ctrl-C here quits it.
trap 'osascript -e "quit app id \"org.swper.desktop\"" >/dev/null 2>&1' INT TERM
envs=(--env SWPER_LLAMA_SERVER=$SWPER_LLAMA_SERVER)
[[ -n ${SWPER_MODEL:-} ]] && envs+=(--env SWPER_MODEL=$SWPER_MODEL)
[[ -n ${SWPER_MODELS_DIR:-} ]] && envs+=(--env SWPER_MODELS_DIR=$SWPER_MODELS_DIR)
for v in SWPER_UPDATE_FEED SWPER_UPDATE_PUBLIC_KEY SWPER_UPDATE_TEST SWPER_UPDATE_SKIP_GATEKEEPER SWPER_GOOGLE_CLIENT_ID SWPER_GOOGLE_CLIENT_SECRET SWPER_MODEL_URL SWPER_TEST_DOWNLOAD; do
  [[ -n ${(P)v:-} ]] && envs+=(--env $v=${(P)v})
done
(( dev )) && envs+=(--env SWPER_WEB=$root/web --env SWPER_DEV_BUSY_FILE=$root/build/tauri/busy)
open -W -n $envs $app
