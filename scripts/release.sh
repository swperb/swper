#!/bin/zsh
# Makes a release of the version in VERSION, ready for anyone's Mac:
#   scripts/release.sh path/to/model.gguf path/to/llama-bin-dir [--notes "what changed"] [--publish]
# 1. builds dist/swper.app                    (scripts/build_app.sh)
# 2. checks it for private data               (scripts/privacy_scan.sh, with your username)
# 3. signs it with your Developer ID, notarizes and staples it   (scripts/sign_and_notarize.sh)
# 4. zips the app for updates and writes the signed feed, update.json   (scripts/update_key.swift)
# 5. makes the disk image (the app alone: on first launch it downloads the 4B, answers with it,
#    and gets the model that fits the Mac behind it, each checked by SHA-256), signs,
#    notarizes and staples it too
# 6. checks everything again, as a user's Mac would
# 7. with --publish only: creates the GitHub release vVERSION with the disk image, zip and feed.
#    Existing copies of swper see it within 6 hours (the feed is releases/latest/download/update.json).
# Without --publish, everything is left in dist/release/VERSION/ to look at first.
set -euo pipefail
cd "${0:A:h}/.."
MODEL=${1:?model .gguf}; LLAMA=${2:?llama.cpp bin folder}; shift 2
NOTES=""; PUBLISH=""
while (( $# )); do case $1 in
  --notes) NOTES=$2; shift 2;;
  --publish) PUBLISH=1; shift;;
  *) echo "unknown option $1"; exit 1;;
esac; done
VERSION=$(cat VERSION)
OUT=dist/release/$VERSION
origin=$(git remote get-url origin); [[ $origin =~ 'github\.com[:/]([^/]+/[^/.]+)' ]] || { echo "origin isn't on GitHub"; exit 1; }
REPO=${match[1]}

echo "== swper $VERSION ($REPO)"
# Rigid: a clean tree, a version newer than the last release, and no tag already there.
[[ -z $(git status --porcelain) ]] || { echo "commit your changes first: a release must match a commit"; exit 1; }
LAST=$(gh release view --repo "$REPO" --json tagName -q .tagName 2>/dev/null | sed 's/^v//' || true)
newer() { [[ $(printf '%s\n%s\n' "$1" "$2" | sort -t. -k1,1n -k2,2n -k3,3n | tail -1) == "$1" && "$1" != "$2" ]]; }
if [[ -n $LAST ]] && ! newer "$VERSION" "$LAST"; then echo "VERSION ($VERSION) must be newer than the last release ($LAST)"; exit 1; fi
git rev-parse -q --verify "refs/tags/v$VERSION" >/dev/null && { echo "tag v$VERSION already exists"; exit 1; }
[[ -f ~/.swper/update-signing-key || -n ${SWPER_UPDATE_KEY:-} ]] || { echo "no update signing key (swift scripts/update_key.swift keygen)"; exit 1; }

rm -rf "$OUT"; mkdir -p "$OUT"
scripts/build_app.sh "$MODEL" "$LLAMA"
scripts/privacy_scan.sh dist/swper.app "$(whoami)" ${=SWPER_PRIVATE_TERMS:-}
scripts/sign_and_notarize.sh dist/swper.app

echo "== update zip and signed feed"
ZIP=$OUT/swper-$VERSION.zip
ditto -c -k --keepParent dist/swper.app "$ZIP"
URL=https://github.com/$REPO/releases/download/v$VERSION/swper-$VERSION.zip
swift scripts/update_key.swift feed "$VERSION" "$ZIP" "$URL" "$NOTES" > "$OUT/update.json"
swift scripts/update_key.swift verify "$OUT/update.json" "$ZIP"

echo "== disk image (app only)"
SWPER_DMG_APP_ONLY=1 scripts/make_dmg.sh
DMG=$OUT/swper-$VERSION.dmg
mv dist/swper-$VERSION.dmg "$DMG"
ID=${SWPER_SIGN_ID:-$(security find-identity -v -p codesigning | awk -F'"' '/Developer ID Application/ {print $2; exit}')}
codesign --force --timestamp -s "$ID" "$DMG"
xcrun notarytool submit "$DMG" --keychain-profile "${SWPER_NOTARY_PROFILE:-swper-notary}" --wait --timeout 30m | tee "$OUT/notary-dmg.txt"
grep -q "status: Accepted" "$OUT/notary-dmg.txt" || { echo "!! Apple didn't accept the disk image"; exit 1; }
xcrun stapler staple "$DMG"

echo "== checking as a downloaded copy would be checked"
spctl --assess --type open --context context:primary-signature --verbose=2 "$DMG"
xcrun stapler validate "$DMG"
MNT=$(mktemp -d); hdiutil attach -nobrowse -readonly -mountpoint "$MNT" "$DMG" >/dev/null
spctl --assess --type execute --verbose=2 "$MNT/swper.app"; xcrun stapler validate "$MNT/swper.app"
hdiutil detach "$MNT" >/dev/null
( cd "$OUT" && shasum -a 256 swper-$VERSION.dmg swper-$VERSION.zip > SHA256SUMS )
ls -lh "$OUT"

if [[ -z $PUBLISH ]]; then
  echo "\nReady in $OUT. Look it over, then run again with --publish (or: gh release create v$VERSION $OUT/* --repo $REPO)."
  exit 0
fi
VIS=$(gh repo view "$REPO" --json visibility -q .visibility)
[[ $VIS == PUBLIC || -n ${SWPER_ALLOW_PRIVATE:-} ]] || { echo "$REPO is $VIS: other Macs can't download from it. Make it public first."; exit 1; }
git tag -a "v$VERSION" -m "swper $VERSION"
git push origin "v$VERSION"
gh release create "v$VERSION" --repo "$REPO" --title "swper $VERSION" --notes "${NOTES:-swper $VERSION}" --verify-tag \
  "$DMG" "$ZIP" "$OUT/update.json" "$OUT/SHA256SUMS"
echo "published: https://github.com/$REPO/releases/tag/v$VERSION"
