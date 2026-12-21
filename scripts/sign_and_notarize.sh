#!/bin/zsh
# Signs dist/swper.app with a Developer ID and the hardened runtime, has Apple notarize it, and
# staples the ticket, so it opens with no warning on any Mac, even offline.
#   scripts/sign_and_notarize.sh [path/to/swper.app]
# Needs, once per Mac:
#   - a "Developer ID Application" certificate in the login keychain (Xcode > Settings > Accounts)
#   - notary credentials saved under a keychain profile (default swper-notary):
#       xcrun notarytool store-credentials swper-notary --apple-id YOU@EXAMPLE.COM --team-id TEAMID
#     (it asks for an app-specific password from account.apple.com)
# Environment: SWPER_SIGN_ID (default: the first Developer ID Application identity),
#              SWPER_NOTARY_PROFILE (default swper-notary), SWPER_SKIP_NOTARIZE=1 to sign only.
set -euo pipefail
cd "${0:A:h}/.."
APP=${1:-${SWPER_OUT:-dist/swper.app}}
[[ -d $APP ]] || { echo "no app at $APP (run scripts/build_app.sh)"; exit 1; }
ID=${SWPER_SIGN_ID:-$(security find-identity -v -p codesigning | awk -F'"' '/Developer ID Application/ {print $2; exit}')}
[[ -n $ID ]] || { echo "no Developer ID Application identity in the keychain"; exit 1; }
PROFILE=${SWPER_NOTARY_PROFILE:-swper-notary}
echo "== signing as $ID"

# Inside out: libraries and the model server first, then the app. Each gets the hardened
# runtime and a secure timestamp (notarization requires both).
xattr -cr "$APP"
for f in "$APP"/Contents/Resources/llama/*.dylib; do
  codesign --force --timestamp --options runtime -s "$ID" "$f"
done
codesign --force --timestamp --options runtime -s "$ID" "$APP/Contents/Resources/llama/llama-server"
codesign --force --timestamp --options runtime --entitlements app/swper.entitlements -s "$ID" "$APP"

echo "== checking the signature"
codesign --verify --deep --strict --verbose=2 "$APP"
codesign -dv "$APP" 2>&1 | grep -E "^(Authority=Developer ID|TeamIdentifier|Runtime Version|flags)"
TEAM=$(codesign -dv "$APP" 2>&1 | sed -n 's/^TeamIdentifier=//p')
# Every piece must carry the same team, or the app can't load its own libraries under the hardened runtime.
for f in "$APP"/Contents/Resources/llama/*; do
  t=$(codesign -dv "$f" 2>&1 | sed -n 's/^TeamIdentifier=//p')
  [[ $t == "$TEAM" ]] || { echo "!! ${f:t} is signed by team '$t', expected $TEAM"; exit 1; }
done

if [[ -n ${SWPER_SKIP_NOTARIZE:-} ]]; then echo "signed; notarizing skipped (SWPER_SKIP_NOTARIZE)"; exit 0; fi

echo "== notarizing (uploads the app, about 35 MB, to Apple; usually a few minutes)"
ZIP=$(mktemp -d)/swper-notarize.zip
ditto -c -k --keepParent "$APP" "$ZIP"
if ! xcrun notarytool submit "$ZIP" --keychain-profile "$PROFILE" --wait --timeout 30m | tee "${ZIP:h}/notary.txt"; then
  echo "notarytool failed. If it says the profile is missing, run:"
  echo "  xcrun notarytool store-credentials $PROFILE --apple-id YOU@EXAMPLE.COM --team-id $TEAM"
  exit 1
fi
if ! grep -q "status: Accepted" "${ZIP:h}/notary.txt"; then
  SUB=$(awk '/^  id:/ {print $2; exit}' "${ZIP:h}/notary.txt")
  echo "!! Apple didn't accept it. The log says why:"
  [[ -n $SUB ]] && xcrun notarytool log "$SUB" --keychain-profile "$PROFILE"
  exit 1
fi
xcrun stapler staple "$APP"
xcrun stapler validate "$APP"
echo "== Gatekeeper"
spctl --assess --type execute --verbose=2 "$APP"
echo "notarized and stapled: $APP"
