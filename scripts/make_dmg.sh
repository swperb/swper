#!/bin/zsh
# Wraps dist/swper.app and its model (dist/.model) in a drag-to-Applications disk image.
set -euo pipefail
cd "${0:A:h}/.."
VERSION=$(cat VERSION)
APP=${SWPER_OUT:-dist/swper.app}
STAGE=$(mktemp -d)
cp -cR "$APP" "$STAGE/swper.app" 2>/dev/null || cp -R "$APP" "$STAGE/swper.app"
ln -s /Applications "$STAGE/Applications"
# The model rides next to the app in a hidden folder; swper copies it on first launch.
# SWPER_DMG_APP_ONLY=1 leaves it out (about 35 MB instead of 8 GB, small enough for a GitHub
# release): swper then downloads the model on first launch and checks its SHA-256.
if [[ -z ${SWPER_DMG_APP_ONLY:-} ]]; then
  [[ -d ${APP:h}/.model ]] || { echo "missing ${APP:h}/.model (run build_app.sh)"; exit 1; }
  cp -cR "${APP:h}/.model" "$STAGE/.model" 2>/dev/null || cp -R "${APP:h}/.model" "$STAGE/.model"
fi
cp README-FIRST.txt "$STAGE/Read Me First.txt"
OUT=${APP:h}/swper-$VERSION.dmg   # next to the app: dist/ by default, the staging folder with SWPER_OUT
rm -f "$OUT"
hdiutil create -volname "swper $VERSION" -srcfolder "$STAGE" -fs APFS -format ULFO "$OUT" >/dev/null
rm -rf "$STAGE"
ls -lh "$OUT"
