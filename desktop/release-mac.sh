#!/bin/zsh
# A Mac release of the desktop (Tauri) app, ready for anyone's Mac. Like scripts/release.sh for
# the Swift app, and reusing its checks:
#   desktop/release-mac.sh [LLAMA_DIR] [--notes "what changed"]
# 1. builds the .app with llama-server inside               (desktop/package.sh)
# 2. checks it for private data                               (scripts/privacy_scan.sh)
# 3. signs it with your Developer ID, notarizes and staples   (scripts/sign_and_notarize.sh)
# 4. zips it for updates and adds the signed desktop-macos-aarch64 entry to update.json
#    (scripts/update_key.swift add; an existing dist/desktop/VERSION/update.json is kept)
# 5. makes the disk image, signs, notarizes and staples it, and checks it as a downloaded copy
# Everything goes to dist/desktop/VERSION/; nothing is published.
# SWPER_SKIP_NOTARIZE=1 signs without notarizing (to try it out).
# SWPER_RELEASE_URL: where the zip will be served (default: this repository's GitHub release).
set -euo pipefail
here=${0:A:h}; root=${here:h}
cd $root
llama=""; notes=""
while (( $# )); do case $1 in
  --notes) notes=$2; shift 2;;
  *) llama=$1; shift;;
esac; done
version=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' desktop/tauri.conf.json)
out=dist/desktop/$version
platform=desktop-macos-aarch64
[[ $(uname -m) == arm64 ]] || { echo "build the Mac release on Apple Silicon"; exit 1; }
[[ -f ~/.swper/update-signing-key || -n ${SWPER_UPDATE_KEY:-} ]] || { echo "no update signing key (swift scripts/update_key.swift keygen)"; exit 1; }
mkdir -p $out
echo "== swper desktop $version"

if [[ -z ${SWPER_UPDATE_FEED:-} ]]; then
  [[ $(git remote get-url origin 2>/dev/null) =~ 'github\.com[:/]' ]] || { echo "set SWPER_UPDATE_FEED: a release needs an update feed"; exit 1; }
fi
SWPER_BUNDLES=app desktop/package.sh ${llama:+$llama} >/dev/null
app=$out/swper.app
rm -rf $app; ditto desktop/target/release/bundle/macos/swper.app $app
scripts/privacy_scan.sh $app "$(whoami)" ${=SWPER_PRIVATE_TERMS:-}
scripts/sign_and_notarize.sh $app

echo "== update zip and signed feed entry"
zip=$out/swper-desktop-$version-macos-aarch64.zip
rm -f $zip; ditto -c -k --keepParent $app $zip
if [[ -z ${SWPER_RELEASE_URL:-} ]]; then
  origin=$(git remote get-url origin); [[ $origin =~ 'github\.com[:/]([^/]+/[^/.]+)' ]] || { echo "origin isn't on GitHub; set SWPER_RELEASE_URL"; exit 1; }
  SWPER_RELEASE_URL=https://github.com/${match[1]}/releases/download/v$version
fi
swift scripts/update_key.swift add $out/update.json $platform $version $zip $SWPER_RELEASE_URL/${zip:t} 13.3
swift scripts/update_key.swift verify $out/update.json

echo "== disk image"
dmg=$out/swper-desktop-$version.dmg
stage=$(mktemp -d)
ditto $app $stage/swper.app
ln -s /Applications $stage/Applications
rm -f $dmg
hdiutil create -volname "swper $version" -srcfolder $stage -fs APFS -format ULFO $dmg >/dev/null
id=${SWPER_SIGN_ID:-$(security find-identity -v -p codesigning | awk -F'"' '/Developer ID Application/ {print $2; exit}')}
codesign --force --timestamp -s "$id" $dmg
if [[ -z ${SWPER_SKIP_NOTARIZE:-} ]]; then
  xcrun notarytool submit $dmg --keychain-profile "${SWPER_NOTARY_PROFILE:-swper-notary}" --wait --timeout 30m | tee $out/notary-dmg.txt
  grep -q "status: Accepted" $out/notary-dmg.txt || { echo "!! Apple didn't accept the disk image"; exit 1; }
  xcrun stapler staple $dmg
  echo "== checking as a downloaded copy would be checked"
  spctl --assess --type open --context context:primary-signature --verbose=2 $dmg
  mnt=$(mktemp -d); hdiutil attach -nobrowse -readonly -mountpoint $mnt $dmg >/dev/null
  spctl --assess --type execute --verbose=2 $mnt/swper.app; xcrun stapler validate $mnt/swper.app
  hdiutil detach $mnt >/dev/null
fi
( cd $out && shasum -a 256 ${dmg:t} ${zip:t} > SHA256SUMS )
ls -lh $out
echo "\nReady in $out. Nothing is published."
